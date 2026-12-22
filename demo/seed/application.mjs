// Runs the built server for a sample installation.
import { spawn } from 'node:child_process';
import { resolve } from 'node:path';

const root = resolve(import.meta.dirname, '../..');

/** The development executable of this checkout. */
export const executable = resolve(
  root,
  process.env.CARGO_TARGET_DIR ?? 'target',
  'debug',
  process.platform === 'win32' ? 'ruphish.exe' : 'ruphish',
);

// Settings from the environment take precedence over the configuration file. Inheriting them could
// open another installation's database instead of the sample one.
const overrides =
  /^(ADMIN_SERVER_|PHISH_SERVER_|DB_|MYSQL_|POSTGRES_|LOGGING_|DOMAIN_VERIFICATION_|CONTACT_ADDRESS$|GOPHISH_INITIAL_ADMIN_)/i;
const inherited = () =>
  Object.fromEntries(Object.entries(process.env).filter(([name]) => !overrides.test(name)));

/** Create the database `config` names, with its schema and first administrator. */
export async function initializeDatabase(config, password) {
  // Serving participants needs no interface build, whose development assets take long to load.
  const application = await start(config, password, 'phish');
  await application.stop();
}

/** Start the administration server and wait until it is ready. */
export function startApplication(config, password) {
  return start(config, password, 'admin');
}

/** Start the complete server, writing its log to this terminal, and wait until it is ready. */
export function serveApplication(config, password) {
  return start(config, password, 'all', process.stderr);
}

// The output can hold credentials, so only the last lines before a failed start are reported.
async function start(config, password, mode, log) {
  const child = spawn(executable, ['--config', config, '--mode', mode], {
    cwd: root,
    stdio: ['ignore', 'ignore', 'pipe'],
    env: { ...inherited(), GOPHISH_INITIAL_ADMIN_PASSWORD: password },
  });
  /** Settles with the exit code once the server has stopped. */
  const closed = new Promise((done) => child.once('close', done));
  const stop = async () => {
    child.kill();
    await closed;
  };
  child.stderr.setEncoding('utf8');
  let output = '';
  const ready = new Promise((done, fail) => {
    child.stderr.on('data', (chunk) => {
      log?.write(chunk);
      output = (output + chunk).slice(-4096);
      if (/RUPHISH_READY \{[^\n]*\}/.test(output)) {
        done();
      }
    });
    child.once('error', fail);
    child.once('close', () => {
      const detail = output.replaceAll(password, '[password]').trim();
      fail(new Error(`The server stopped before it was ready.\n${detail}`));
    });
  });
  try {
    await ready;
  } catch (error) {
    if (child.pid !== undefined) {
      await stop();
    }
    throw error;
  }
  return { stop, closed };
}
