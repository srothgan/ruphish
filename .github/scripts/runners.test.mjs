import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { parse } from 'yaml';

// One pinned runner per platform. Update the table in the CI workflows guide with this list.
const runners = ['ubuntu-24.04', 'ubuntu-24.04-arm', 'windows-2025', 'windows-11-arm', 'macos-26'];

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
const files = [
  ...readdirSync(new URL('../workflows/', import.meta.url)).map((name) => `../workflows/${name}`),
  ...readdirSync(new URL('../actions/', import.meta.url)).map(
    (name) => `../actions/${name}/action.yml`,
  ),
].map((path) => ({ path, text: read(path) }));

test('workflows use only the pinned runner of each platform', () => {
  const used = new Set();
  for (const { path, text } of files) {
    // Labels also appear in matrices, reusable workflow inputs and expressions.
    for (const [label] of text.matchAll(
      /\b(?:ubuntu|windows|macos|xcode)-(?:latest|slim|\d)[\w.-]*/g,
    )) {
      assert.ok(runners.includes(label), `${path} uses ${label}`);
      used.add(label);
    }
    for (const [name, job] of Object.entries(parse(text, { merge: true }).jobs ?? {})) {
      const runner = job['runs-on'];
      if (runner === undefined) {
        continue;
      }
      assert.ok(
        runners.includes(runner) ||
          ['${{ matrix.runner }}', '${{ inputs.runner }}'].includes(runner),
        `${path} job ${name} runs on ${JSON.stringify(runner)}`,
      );
    }
  }
  assert.deepEqual([...used].sort(), [...runners].sort());
});

test('every job installs the Node version of the shared toolchain', () => {
  const [, version] = read('../actions/toolchain/action.yml').match(/node-version: '([\d.]+)'/);
  for (const { path, text } of files) {
    const document = parse(text, { merge: true });
    const steps = [
      ...Object.values(document.jobs ?? {}).flatMap((job) => job.steps ?? []),
      ...(document.runs?.steps ?? []),
    ];
    for (const step of steps.filter(({ uses }) => uses?.startsWith('actions/setup-node@'))) {
      assert.equal(step.with?.['node-version'], version, path);
    }
  }
});
