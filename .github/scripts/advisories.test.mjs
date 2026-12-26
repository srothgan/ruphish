import { test } from 'node:test';
import assert from 'node:assert/strict';
import { issueBody, npmFindings, report, rustFindings } from './advisories.mjs';

const finding = {
  area: 'Rust',
  package: 'ammonia 4.2.5',
  severity: 'vulnerability',
  title: 'XSS',
  url: 'https://rustsec.org/advisories/RUSTSEC-2026-0716',
};
const other = { ...finding, package: 'other 1.0.0', url: 'https://example.test/other' };

const diagnostic = JSON.stringify({
  type: 'diagnostic',
  fields: {
    advisory: { id: 'RUSTSEC-2026-0716' },
    code: 'vulnerability',
    graphs: [{ Krate: { name: 'ammonia', version: '4.2.5' } }],
    message: 'XSS',
    severity: 'error',
  },
});
const summary = JSON.stringify({ type: 'summary', fields: {} });

function tracker(issues = []) {
  const writes = [];
  const request = async (path, { method = 'GET', body } = {}) => {
    if (method === 'GET') {
      return issues;
    }
    writes.push({ method, path, body });
    return {};
  };
  return { request, writes };
}

test('cargo deny findings are read and incomplete runs are rejected', () => {
  assert.deepEqual(rustFindings({ status: 1, stderr: `${diagnostic}\n${summary}\n` }), [finding]);
  assert.deepEqual(rustFindings({ status: 0, stderr: `${summary}\n` }), []);
  assert.throws(() => rustFindings({ status: 1, stderr: 'network unavailable' }));
  assert.throws(() => rustFindings({ status: 1, stderr: `${summary}\n` }));
});

test('npm findings list each advisory once and registry errors are rejected', () => {
  const advisory = {
    name: 'domutils',
    range: '<=4.0.2',
    severity: 'high',
    title: 'Slow parsing',
    url: 'https://github.com/advisories/GHSA-test',
  };
  const stdout = JSON.stringify({
    vulnerabilities: {
      astro: { via: ['svgo'] },
      domutils: { via: [advisory] },
      svgo: { via: ['domutils'] },
    },
  });
  assert.deepEqual(npmFindings({ stdout, stderr: '' }, 'Website'), [
    {
      area: 'Website',
      package: 'domutils <=4.0.2',
      severity: 'high',
      title: 'Slow parsing',
      url: 'https://github.com/advisories/GHSA-test',
    },
  ]);
  assert.throws(() => npmFindings({ stdout: '{"error":{"code":"E503"}}', stderr: '' }, 'Website'));
  assert.throws(() => npmFindings({ stdout: '', stderr: 'offline' }, 'Website'));
});

test('findings open one issue and an unchanged list writes nothing', async () => {
  const first = tracker();
  await report(first.request, [finding]);
  assert.equal(first.writes.length, 1);
  assert.equal(first.writes[0].path, '/issues');
  assert.deepEqual(first.writes[0].body.labels, ['type: dependencies']);

  const second = tracker([{ number: 7, state: 'open', body: first.writes[0].body.body }]);
  await report(second.request, [finding]);
  assert.deepEqual(second.writes, []);
});

test('a new advisory comments on the open issue and a fixed one only edits it', async () => {
  const added = tracker([{ number: 7, state: 'open', body: issueBody([finding]) }]);
  await report(added.request, [finding, other]);
  assert.deepEqual(
    added.writes.map(({ path }) => path),
    ['/issues/7/comments', '/issues/7'],
  );
  assert.match(added.writes[0].body.body, /other 1\.0\.0/);
  assert.doesNotMatch(added.writes[0].body.body, /ammonia/);

  const fixed = tracker([{ number: 7, state: 'open', body: issueBody([finding, other]) }]);
  await report(fixed.request, [finding]);
  assert.deepEqual(
    fixed.writes.map(({ path }) => path),
    ['/issues/7'],
  );
});

test('a clean check closes only its own issue', async () => {
  const own = tracker([
    { number: 8, state: 'open', body: 'Unrelated' },
    { number: 7, state: 'open', body: issueBody([finding]) },
  ]);
  await report(own.request, []);
  assert.deepEqual(own.writes, [
    {
      method: 'PATCH',
      path: '/issues/7',
      body: { state: 'closed', state_reason: 'completed' },
    },
  ]);

  const none = tracker([{ number: 8, state: 'open', body: 'Unrelated' }]);
  await report(none.request, []);
  assert.deepEqual(none.writes, []);
});

test('an accepted list stays closed until it changes', async () => {
  const accepted = {
    number: 7,
    state: 'closed',
    state_reason: 'not_planned',
    body: issueBody([finding]),
  };
  const same = tracker([accepted]);
  await report(same.request, [finding]);
  assert.deepEqual(same.writes, []);

  const changed = tracker([accepted]);
  await report(changed.request, [finding, other]);
  assert.equal(changed.writes[0].path, '/issues');
});
