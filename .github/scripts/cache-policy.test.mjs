import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { runInNewContext } from 'node:vm';

const read = (path) =>
  readFileSync(new URL(path, import.meta.url), 'utf8').replaceAll('\r\n', '\n');
const workflows = Object.fromEntries(
  readdirSync(new URL('../workflows/', import.meta.url))
    .filter((name) => name.endsWith('.yml'))
    .map((name) => [name, read(`../workflows/${name}`)]),
);
const jobs = (workflow) =>
  Object.fromEntries(
    [...workflow.matchAll(/^ {2}([\w-]+):\n([\s\S]*?)(?=^ {2}[\w-]+:|$(?![\s\S]))/gm)]
      .filter(([, , body]) => /^ {4}(uses|runs-on):/m.test(body))
      .map(([, name, body]) => [name, body]),
  );
const mode = (text) => text.match(/^\s*cache-mode: (\S+)$/m)?.[1];
const rootMode = (workflow) => mode(workflow.split('\njobs:')[0]);
const script = (text) => text.match(/node --input-type=module <<'NODE'\n([\s\S]*?)\n\s*NODE/)[1];

function selected(workflow, job, github) {
  let guard = job.match(/^ {4}if: (.+)$/m)?.[1] ?? 'true';
  if (guard.startsWith('*')) {
    const anchor = guard.slice(1);
    guard = workflow.match(new RegExp(`if: &${anchor} (.+)`))[1];
  }
  guard = guard.replace(/^&[\w-]+ /, '').replace(/^\$\{\{ (.*) \}\}$/, '$1');
  return runInNewContext(guard, { github });
}

test('only main push, dispatch and nightly builds can populate shared caches', () => {
  const scenarios = [
    ['pr.yml', 'pull_request', 'refs/pull/43/merge', 'read'],
    ['pr.yml', 'push', 'refs/heads/main', 'write'],
    ['pr.yml', 'workflow_dispatch', 'refs/heads/main', 'write'],
    ['pr.yml', 'workflow_dispatch', 'refs/heads/feature', 'read'],
    ['pr.yml', 'workflow_dispatch', 'refs/tags/v0.1.0-dev.1', 'read'],
    ['nightly.yml', 'schedule', 'refs/heads/main', 'write'],
    ['nightly.yml', 'workflow_dispatch', 'refs/heads/main', 'write'],
    ['nightly.yml', 'workflow_dispatch', 'refs/heads/feature', 'read'],
  ];
  for (const [name, event_name, ref, expected] of scenarios) {
    const workflow = workflows[name];
    // The optional macOS job follows the selected suite and inherits the workflow's cache mode.
    const { macos, ...suiteJobs } = jobs(workflow);
    assert.equal(mode(macos ?? ''), undefined);
    const calls = Object.values(suiteJobs).filter((job) => /^ {4}uses:/m.test(job));
    const active = calls.filter((job) => selected(workflow, job, { event_name, ref }));
    const suites = active.map((job) => job.match(/^ {4}uses: (.+)$/m)[1]);
    assert.equal(active.length, name === 'pr.yml' ? 2 : 1, `${event_name}: selected suites`);
    assert.equal(new Set(suites).size, suites.length, 'No duplicate suite executions');
    for (const job of active) {
      assert.equal(mode(job) ?? rootMode(workflow), expected, `${name}: ${ref}`);
    }
  }
});

test('cache access remains disabled throughout release and privileged publication jobs', () => {
  function check(workflow, inherited) {
    const effective = rootMode(workflow) ?? inherited;
    assert.equal(effective, 'none');
    for (const job of Object.values(jobs(workflow))) {
      const access = mode(job) ?? effective;
      assert.equal(access, 'none');
      const called = job.match(/^ {4}uses: \.\/\.github\/workflows\/(.+)$/m)?.[1];
      if (called) {
        check(workflows[called], access);
      }
    }
  }
  check(workflows['release.yml']);
  for (const job of Object.values(jobs(workflows['pr.yml']))) {
    if (/^ {6}(pull-requests|packages|id-token): write$/m.test(job)) {
      assert.equal(mode(job), 'none');
    }
  }
});

test('cache modes use supported literals at workflow or job scope', () => {
  for (const workflow of Object.values(workflows)) {
    for (const [, indent, value] of workflow.matchAll(/^( *)cache-mode: (.+)$/gm)) {
      assert.ok([0, 4].includes(indent.length));
      assert.ok(['read', 'write', 'none'].includes(value), value);
    }
  }
  // Reusable suites inherit the caller's token restriction, including release's none.
  for (const name of ['validation.yml', 'platform.yml', 'demo.yml']) {
    assert.equal(rootMode(workflows[name]), undefined);
  }
});

test('toolchain reads cache permissions in a Node action and fails closed without them', () => {
  const step = read('../actions/toolchain/action.yml').match(
    /^ {4}- name: Read enforced cache access\n([\s\S]*?)(?=^ {4}- name:)/m,
  )[1];
  // Runner v2.338.2 supplies this runtime variable to Node actions, not run steps.
  // Keep this boundary check alongside the actual script's output assertions.
  assert.match(step, /uses: actions\/github-script@[a-f0-9]{40}/);
  assert.doesNotMatch(step, /^ {6}(run|shell):/m);
  const source = step.match(/^ {8}script: \|\n([\s\S]*)/m)[1];
  for (const [access, expected] of [
    ['read', { restore: true, save: false }],
    ['write', { restore: true, save: true }],
    ['none', { restore: false, save: false }],
  ]) {
    const outputs = {};
    runInNewContext(source, {
      process: { env: { ACTIONS_CACHE_MODE: access } },
      core: { setOutput: (name, value) => (outputs[name] = value) },
    });
    assert.deepEqual(outputs, expected);
  }
  for (const access of [undefined, '', 'write-only', 'invalid']) {
    assert.throws(
      () =>
        runInNewContext(source, {
          process: { env: { ACTIONS_CACHE_MODE: access } },
          core: { setOutput: () => assert.fail('Unexpected permission must not enable caching') },
        }),
      /Unexpected cache mode/,
    );
  }
});

test('development assets restore and save only when allowed, rebuilding without an exact hit', () => {
  const toolchain = read('../actions/toolchain/action.yml');
  for (const [output, permission] of [
    ['cache-restore', 'restore'],
    ['cache-save', 'save'],
  ]) {
    assert.match(
      toolchain,
      new RegExp(
        `^ {2}${output}:\\n {4}description: .+\\n {4}value: \\$\\{\\{ steps\\.cache\\.outputs\\.${permission} \\}\\}`,
        'm',
      ),
    );
  }
  const assets = jobs(workflows['validation.yml']).assets;
  const steps = assets.split(/^ {6}- /m).slice(1);
  const restore = steps.find((step) => step.includes('uses: actions/cache/restore@'));
  const save = steps.find((step) => step.includes('uses: actions/cache/save@'));
  const build = steps.find((step) => step.startsWith('name: Build development distribution\n'));
  assert.doesNotMatch(assets, /uses: actions\/cache@/);
  assert.match(assets, /uses: \.\/\.github\/actions\/toolchain\n {8}id: toolchain\n/);
  assert.match(restore, /id: distribution\n/);
  assert.match(restore, /key: admin-assets-v2-\$\{\{ hashFiles\(/);
  assert.match(save, /key: \$\{\{ steps\.distribution\.outputs\.cache-primary-key \}\}/);
  assert.match(build, /run: trunk build --locked\n/);
  for (const step of [restore, save]) {
    assert.match(step, /path: dist\/admin\n/);
  }
  for (const [access, canRestore, canSave] of [
    ['none', false, false],
    ['read', true, false],
    ['write', true, true],
  ]) {
    for (const hit of [undefined, 'false', 'true']) {
      const context = {
        steps: {
          toolchain: {
            outputs: { 'cache-restore': String(canRestore), 'cache-save': String(canSave) },
          },
          distribution: { outputs: { 'cache-hit': canRestore ? hit : undefined } },
        },
      };
      const enabled = (step) => {
        const guard = step.match(/^ {8}if: (.+)$/m)[1];
        return runInNewContext(guard.replace(/\.([\w-]+)/g, "['$1']"), context);
      };
      const exactHit = canRestore && hit === 'true';
      assert.equal(enabled(restore), canRestore, `${access}: restore`);
      assert.equal(enabled(build), !exactHit, `${access}: build`);
      assert.equal(enabled(save), canSave && !exactHit, `${access}: save`);
    }
  }
});

test('CI gates reject failed, cancelled, missing or duplicate suite executions', () => {
  const ci = jobs(workflows['pr.yml']);
  for (const first of ['success', 'skipped', 'failure', 'cancelled', undefined]) {
    for (const second of ['success', 'skipped', 'failure', 'cancelled', undefined]) {
      const valid =
        (first === 'success' && second === 'skipped') ||
        (first === 'skipped' && second === 'success');
      const demo = () =>
        runInNewContext(script(ci.demo), {
          process: {
            env: { RESULTS: JSON.stringify({ read: { result: first }, main: { result: second } }) },
          },
        });
      if (valid) {
        demo();
      } else {
        assert.throws(demo);
      }
      for (const result of ['success', 'skipped', 'failure', 'cancelled', undefined]) {
        const gate = () =>
          runInNewContext(script(ci.gate), {
            process: { env: { RESULT: first, MAIN_RESULT: second, DEMO_RESULT: result } },
          });
        if (valid && result === 'success') {
          gate();
        } else {
          assert.throws(gate);
        }
      }
    }
  }
});
