// Creates or resets the local development installation with the shared sample data.
import { randomBytes } from 'node:crypto';
import { access, mkdir, readFile, rename, rm, writeFile } from 'node:fs/promises';
import { connect } from 'node:net';
import { join, relative, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { pathToFileURL } from 'node:url';
import { dataset } from './dataset/dataset.mjs';
import { executable, initializeDatabase } from './seed/application.mjs';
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

/**
 * Prepare the installation in `directory`, replacing its database with sample data as of `now`.
 *
 * The configuration and password are created once and kept. The previous database stays in place
 * until the new one is complete.
 */
export async function prepare(directory, now = Math.floor(Date.now() / 1000)) {
  if (!(await exists(executable))) {
    throw new Error('Build the server first: cargo build -p ruphish --locked');
  }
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
  // A server that still uses the database would keep writing to the replaced file.
  if (await listening(admin)) {
    throw new Error(`Stop the server on ${admin} first, then run this command again.`);
  }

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
  return { config, password, address: `http://${admin}` };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const { config, password, address } = await prepare(join(root, 'data', 'demo'));
    const path = relative(root, config).replaceAll('\\', '/');
    console.log(`Created a local installation with sample data as of today.

Start it from the repository root:
  cargo run -p ruphish --locked -- --config ${path} --disable-mailer

Then open ${address} and sign in:
  Username: ${administrator}
  Password: ${password}

To connect your own mail server, see docs/contributing/development-setup/index.md.
Run this command again to discard your changes and restore the sample data.`);
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
