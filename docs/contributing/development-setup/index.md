---
title: Build and run locally
description: Prepare the pinned tools and run the server and administration interface from a development checkout.
sidebar:
  order: 100
---

Build Ruphish from source and run it locally with sample data. To edit only documentation, use [the website workflow](../development-guides/documentation-and-website.md#preview-your-changes).

## Prepare your tools

Install:

- Git and [rustup](https://rustup.rs/). `rust-toolchain.toml` selects the Rust version and components.
- Node.js **26**. CI uses 26.8.1. Only the website needs 24.x.
- A platform linker: on Windows, Visual Studio Build Tools with **Desktop development with C++** and the Windows SDK; on macOS, the Xcode command-line tools; on Linux, your distribution's C/C++ build tools.

Docker with Linux containers and Compose v2 is needed only for the [acceptance fixture](../testing/local-acceptance-fixture.md) and server-database tests. [Fuzzing](../testing/fuzzing.md#prepare-fuzzing-tools) has its own optional tools.

## Run with sample data

From a fresh clone of the repository or your fork:

```sh
git clone https://github.com/srothgan/ruphish.git
cd ruphish
cargo install trunk --version 0.21.14 --locked
npm ci --prefix crates/ruphish-ui/web
trunk build --locked
node demo/local.mjs
```

Trunk builds the interface into `dist/admin/`. `Trunk.toml` requires this exact version, which is also the one CI uses. After compiling, Trunk packages the interface without further output; wait until the command returns.

`node demo/local.mjs` builds the server, creates the sample data on its first run, starts the server, and prints the address and login. It keeps running; stop it with **Ctrl+C**.

| To | Run |
| --- | --- |
| Start again, or use changed server code | `node demo/local.mjs` |
| Use changed interface code | `trunk build --locked`, then `node demo/local.mjs` |
| Discard your changes and get sample data with current dates | `node demo/local.mjs --reset` |

This is the normal application, not the demo mode: changes are stored, permissions apply, and campaigns are sent. The data matches the [public demo](../development-guides/public-demo.md), plus two pseudonymous campaigns. The interface does not show their results yet; use the API or the exports.

- **Login:** `dev` with the printed password. The other sample accounts use the same password, for example `Casey Brooks` with the `Viewer` role.
- **Files:** the SQLite database, configuration, and password are in `data/demo/`, which Git ignores.
- **Ports:** 3333 for administration and 8081 for participant pages. Change them in `data/demo/config.json`. After changing the participant port, reset the sample data.

### Send campaigns

The sample sending profiles and recipients do not exist, so sending with them fails. To send real messages, add a [sending profile](../../user-guide/resources/sending-profiles.md) for your mail server and a group with recipients you control, then launch a campaign with both. Do not edit the sample profiles: the scheduled sample campaign uses one of them.

## Run an empty installation

To test the first start or use other settings, build the interface as above and save the following as `data/development.json`. Git ignores the `data` directory. Use a different filename and database path to preserve existing development data.

```json
{
  "admin_server": {
    "listen_url": "127.0.0.1:3333",
    "use_tls": false
  },
  "phish_server": {
    "listen_url": "127.0.0.1:8081",
    "use_tls": false
  },
  "db_name": "sqlite3",
  "db_path": "data/development.db",
  "logging": {
    "filename": "",
    "level": "info"
  }
}
```

This configuration uses HTTP on loopback for local development. With an explicit `--config` path, relative file paths resolve from the process working directory, not from the configuration file. Keep running from the repository root. Environment overrides still apply; check for previously configured overrides such as `DB_PATH` or `ADMIN_SERVER_LISTEN_URL` if the effective settings differ. See [configuration](../../administration/hosting-and-maintenance/configuration-reference.md) for the complete contract.

Then start the server:

```sh
cargo run -p ruphish --locked -- --config data/development.json
```

On the first successful initialization, the terminal displays the `admin` account's temporary password. Open **http://127.0.0.1:3333**, sign in, and set a new password when prompted. Restarting with the same database retains the account and does not print a new password. The participant listener is **http://127.0.0.1:8081**; it serves campaign pages after the necessary resources and campaign exist.

From a second terminal, check readiness:

```sh
curl --fail http://127.0.0.1:3333/health/ready
```

Use `curl.exe` in Windows PowerShell if `curl` resolves to a PowerShell alias. Expect HTTP `200` when the application is ready. Startup errors and application logs appear in the first terminal.

Use synthetic recipients and the [controlled acceptance fixture](../testing/local-acceptance-fixture.md) when exercising delivery, domain verification, or participant interactions. An empty development database has no sending account; starting the server does not configure a mail service.

## Make a change and restart

Stop the server with **Ctrl+C**. For Rust server changes, rerun the start command. For UI, JavaScript, CSS, or browser dependency changes, rebuild with `trunk build --locked` before starting the server again. Refresh the browser after restart.

The ordinary development server loads `dist/admin/` from the checkout. `trunk serve` alone does not provide the server's authentication or API. The separate [public demo](../development-guides/public-demo.md) uses simulated responses. Release binaries embed the UI through the `embedded-assets` feature; see [releases](../maintenance/releases.md).

Stopping preserves `data/development.db`. To start a separate clean installation, use a new database filename in a separate configuration; do not delete data from an installation you still need. Never commit the data directory, credentials, or generated assets.

## Install tools for your change

Install only the additional tools required by your work:

| Work | Tool |
| --- | --- |
| Rust code | rustfmt and Clippy from the pinned Rust toolchain |
| Leptos markup | `leptosfmt` |
| WASM tests | `wasm-bindgen-cli`, which includes `wasm-bindgen-test-runner` |
| Maintained JavaScript | Root npm dependencies for Prettier and ESLint |
| Dependency policy | `cargo-deny` |

```sh
cargo install leptosfmt --version 0.1.33 --locked --profile dev
cargo install wasm-bindgen-cli --version 0.2.129 --locked --profile dev
npm ci --ignore-scripts
cargo install cargo-deny --version 0.19.9 --locked --profile dev
```

Tool versions come from workspace metadata, `Trunk.toml`, the lockfiles, and the checked-in CI toolchain action. `rust-analyzer.toml` integrates `leptosfmt`; put the installed formatter on your editor's PATH. Use Cargo/npm commands for dependency changes so manifests and lockfiles remain consistent.

Next, locate your change in [architecture](../development-guides/architecture.md) and choose [validation commands](../testing/validation-commands.md). If setup fails, use [development troubleshooting](troubleshoot-development-setup.md).
