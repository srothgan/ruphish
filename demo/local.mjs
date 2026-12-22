// Runs the application locally with the shared sample data: node demo/local.mjs [--reset]
import { spawnSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { access, mkdir, readFile, rename, rm, writeFile } from 'node:fs/promises';
import { connect } from 'node:net';
import { join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { pathToFileURL } from 'node:url';
import { dataset } from './dataset/dataset.mjs';
import { initializeDatabase, serveApplication } from './seed/application.mjs';
import { seed } from './seed/sqlite.mjs';

export const administrator = 'dev';
const root = resolve(import.meta.dirname, '..');

const exists = (path) =>
  access(path).then(
    () => true,
    () => false,
  );

/** The file's content, created on first use and kept afterwards. */
async function keep(path, create) {
  try {
    await writeFile(path, create(), { flag: 'wx', mode: 0o600 });
  } catch (error) {
    if (error.code !== 'EEXIST') {
      throw error;
    }
  }
  return readFile(path, 'utf8');
}

function listening(address) {
  const { hostname, port } = new URL(`http://${address}`);
  return new Promise((done) => {
    const socket = connect({ host: hostname, port: Number(port) || 80 });
    const finish = (result) => {
      socket.destroy();
      done(result);
    };
    socket.once('connect', () => finish(true));
    socket.once('error', () => finish(false));
  });
}

async function removeDatabase(path) {
  for (const suffix of ['', '-journal', '-wal', '-shm', '.ruphish-startup.lock']) {
    await rm(path + suffix, { force: true });
  }
}

/** The installation's configuration and password, created once and kept afterwards. */
async function installation(directory) {
  await mkdir(directory, { recursive: true });
  const config = join(directory, 'config.json');
  const database = join(directory, 'ruphish.db');
  const settings = JSON.parse(
    await keep(config, () =>
      JSON.stringify(
        {
          admin_server: { listen_url: '127.0.0.1:3333', use_tls: false },
          phish_server: { listen_url: '127.0.0.1:8081', use_tls: false },
          db_name: 'sqlite3',
          db_path: database,
          logging: { filename: '', level: 'info' },
        },
        null,
        2,
      ),
    ),
  );
  const password = await keep(join(directory, 'password'), () => randomBytes(12).toString('hex'));
  const admin = settings.admin_server.listen_url;
  // A running server would keep writing to a replaced database, and a second one could not start.
  if (await listening(admin)) {
    throw new Error(`Something is already running on ${admin}. Stop it first, then try again.`);
  }
  return { config, database, settings, password, address: `http://${admin}` };
}

/**
 * Prepare the installation in `directory`, replacing its database with sample data as of `now`.
 *
 * The previous database stays in place until the new one is complete.
 */
export async function prepare(directory, now = Math.floor(Date.now() / 1000)) {
  const { config, database, settings, password, address } = await installation(directory);
  const next = join(directory, 'next.db');
  const initial = join(directory, 'next.json');
  await removeDatabase(next);
  try {
    await writeFile(
      initial,
      JSON.stringify({
        phish_server: { listen_url: '127.0.0.1:0', use_tls: false },
        db_name: 'sqlite3',
        db_path: next,
        logging: { filename: '', level: 'warn' },
      }),
    );
    await initializeDatabase(initial, password);
    const db = new DatabaseSync(next);
    try {
      seed(db, dataset(now, { pseudonymous: true }), {
        administrator,
        participantOrigin: `http://${settings.phish_server.listen_url}`,
      });
    } finally {
      db.close();
    }
    await removeDatabase(database);
    await rename(next, database);
  } finally {
    await removeDatabase(next);
    await rm(initial, { force: true });
  }
  return { config, password, address };
}

function build() {
  const { status, error } = spawnSync('cargo', ['build', '-p', 'ruphish', '--locked'], {
    cwd: root,
    stdio: 'inherit',
  });
  if (error || status !== 0) {
    throw new Error(`The server could not be built.${error ? ` ${error.message}` : ''}`);
  }
}

async function run(options) {
  if (options.some((option) => option !== '--reset')) {
    throw new Error('Usage: node demo/local.mjs [--reset]');
  }
  // The public demo builds into the same directory, and its interface never calls the server.
  const page = await readFile(join(root, 'dist', 'admin', 'index.html'), 'utf8').catch(() => '');
  if (!page || page.includes('<title>Ruphish Demo</title>')) {
    throw new Error('Build the normal interface first: trunk build --locked');
  }
  const directory = join(root, 'data', 'demo');
  const { config, database, password, address } = await installation(directory);
  build();
  if (options.includes('--reset') || !(await exists(database))) {
    await prepare(directory);
    console.log('Created the sample data with dates relative to today.');
  }
  console.log('Starting the server. This can take up to a minute.');
  // Ctrl+C reaches the server too; keep running until it has stopped.
  process.on('SIGINT', () => {});
  const application = await serveApplication(config, password);
  process.once('SIGTERM', application.stop);
  console.log(`
Ruphish is running with sample data. Your changes are kept.

  Open      ${address}
  Username  ${administrator}
  Password  ${password}

Stop it with Ctrl+C. To restore the sample data with current dates: node demo/local.mjs --reset
`);
  process.exitCode = (await application.closed) ?? 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    await run(process.argv.slice(2));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
