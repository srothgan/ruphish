import test from 'node:test';
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { administrator, prepare } from '../local.mjs';
import { startApplication } from '../seed/application.mjs';

async function freePort() {
  const listener = createServer().listen(0, '127.0.0.1');
  await once(listener, 'listening');
  const { port } = listener.address();
  listener.close();
  await once(listener, 'close');
  return port;
}

/** Sign in like the interface; returns the answer and the session's cookies. */
async function signIn(base, username, password) {
  const cookies = new Map();
  const request = async (path, form) => {
    const response = await fetch(base + path, {
      method: form ? 'POST' : 'GET',
      headers: {
        Accept: 'application/json',
        Origin: base,
        Cookie: [...cookies].map(([name, value]) => `${name}=${value}`).join('; '),
      },
      ...(form ? { body: new URLSearchParams(form) } : {}),
    });
    for (const cookie of response.headers.getSetCookie()) {
      const [name, ...value] = cookie.split(';')[0].split('=');
      cookies.set(name, value.join('='));
    }
    return response;
  };
  const { csrf_token } = await (await request('/auth/session')).json();
  const login = await request('/auth/login', { username, password, csrf_token });
  return { status: login.status, session: await (await request('/auth/session')).json() };
}

test('a prepared installation is a normal application with current sample data that a reset restores', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'ruphish-local-'));
  const elsewhere = join(directory, 'elsewhere.db');
  const previous = process.env.DB_PATH;
  // A developer's own settings must not redirect the command to another database.
  process.env.DB_PATH = elsewhere;
  let application;
  try {
    const port = await freePort();
    const participantPort = await freePort();
    const database = join(directory, 'ruphish.db');
    const config = join(directory, 'config.json');
    const settings = {
      admin_server: { listen_url: `127.0.0.1:${port}`, use_tls: false },
      phish_server: { listen_url: `127.0.0.1:${participantPort}`, use_tls: false },
      db_name: 'sqlite3',
      db_path: database,
      logging: { filename: '', level: 'warn' },
    };
    await writeFile(config, JSON.stringify(settings));
    const base = `http://127.0.0.1:${port}`;
    const now = Math.floor(Date.now() / 1000);

    const first = await prepare(directory);
    assert.deepEqual(
      JSON.parse(await readFile(config, 'utf8')),
      settings,
      'an edited file is kept',
    );
    assert.deepEqual((await readdir(directory)).sort(), ['config.json', 'password', 'ruphish.db']);
    const read = (query) => {
      const db = new DatabaseSync(database, { readOnly: true });
      try {
        return query(db);
      } finally {
        db.close();
      }
    };
    const keyOf = (username) =>
      read((db) => db.prepare('SELECT api_key FROM users WHERE username=?').get(username).api_key);
    const key = keyOf(administrator);
    const api = async (path, options = {}) => {
      const response = await fetch(base + path, {
        method: options.body ? 'POST' : 'GET',
        headers: {
          Authorization: `Bearer ${options.key ?? key}`,
          'Content-Type': 'application/json',
          'Idempotency-Key': 'local-installation-test',
        },
        ...(options.body ? { body: JSON.stringify(options.body) } : {}),
      });
      const text = await response.text();
      return { status: response.status, text, value: JSON.parse(text) };
    };
    application = await startApplication(config, 'unused-after-setup');

    // Its own login, without a forced password change; the public demo credentials do not work.
    const developer = await signIn(base, administrator, first.password);
    assert.equal(developer.status, 200);
    assert.equal(developer.session.user.username, administrator);
    assert.equal(developer.session.user.password_change_required, false);
    assert.notEqual((await signIn(base, 'demo', 'demodemo')).status, 200);
    assert.notEqual((await signIn(base, administrator, 'demodemo')).status, 200);
    assert.equal((await signIn(base, 'Casey Brooks', first.password)).status, 200);

    // Dates follow the day of preparation.
    const { recent, attention } = (await api('/api/overview')).value;
    assert.equal(recent.length, 5);
    assert.ok(Date.parse(attention.next_launch.launch) / 1000 > now);
    const active = (await api('/api/campaigns/3/results')).value;
    assert.ok(active.first_observed.accepted > now - 7 * 86400);
    assert.ok(active.last_observed.accepted <= now);

    // Pseudonymous campaigns show participants only, in Results and in Sending.
    for (const [id, accepted] of [
      [5, 240],
      [6, 160],
    ]) {
      const { value, text } = await api(`/api/campaigns/${id}/results?limit=200`);
      assert.equal(value.reporting_mode, 'pseudonymous');
      assert.equal(value.unique.accepted, accepted);
      assert.equal(value.participants[0].participant.label, 'participant-1@pseudonymous.invalid');
      const sending = await api(`/api/campaigns/${id}/delivery?limit=200`);
      assert.equal(sending.value.items.length, value.participants.length);
      for (const shown of [text, JSON.stringify(sending.value.items)]) {
        assert.doesNotMatch(shown, /example\.test|Rivera/);
      }
    }

    // Changes are really stored, permissions apply, and a campaign can be launched.
    const group = { name: 'My local group', targets: [{ email: 'mine@example.test' }] };
    assert.equal((await api('/api/groups/', { body: group })).status, 201);
    const viewer = keyOf('Casey Brooks');
    assert.equal((await api('/api/groups/', { key: viewer })).status, 200);
    assert.equal((await api('/api/groups/', { key: viewer, body: group })).status, 403);
    const draft = (await api('/api/campaign-drafts/1')).value.configuration;
    assert.equal(draft.url, `http://127.0.0.1:${participantPort}`);
    const launched = await api('/api/campaigns/', {
      body: { name: 'My local campaign', url: draft.url, selection: draft.selection },
    });
    assert.equal(launched.status, 201, launched.text);

    // A running server blocks a reset. Once it has stopped, its changes are still there.
    await assert.rejects(prepare(directory), /already running/);
    await application.stop();
    application = undefined;
    const stored = (table, name) =>
      read((db) => db.prepare(`SELECT count(*) AS n FROM ${table} WHERE name=?`).get(name).n);
    assert.equal(stored('groups', 'My local group'), 1);
    assert.equal(stored('campaigns', 'My local campaign'), 1);

    // A reset restores the sample data and keeps the login.
    const second = await prepare(directory);
    assert.equal(second.password, first.password);
    assert.equal(stored('groups', 'My local group'), 0);
    assert.equal(stored('campaigns', 'My local campaign'), 0);
    assert.equal(stored('campaigns', 'Payroll update notice'), 1);
    assert.ok(!(await readdir(directory)).includes('elsewhere.db'));

    // Nothing in the sample data may contact another system by itself.
    const count = (sql) => read((db) => db.prepare(`SELECT count(*) AS n FROM ${sql}`).get().n);
    assert.equal(count('webhooks WHERE is_active<>0'), 0);
    assert.equal(count('ruphish_mailboxes WHERE enabled<>0'), 0);
    assert.equal(count("smtp WHERE host NOT LIKE '%.example.test:%'"), 0);
  } finally {
    await application?.stop();
    if (previous === undefined) {
      delete process.env.DB_PATH;
    } else {
      process.env.DB_PATH = previous;
    }
    // This directory comes directly from mkdtemp, never from user-controlled path input.
    await rm(directory, { recursive: true, force: true });
  }
});
