---
title: Database development
description: Change provider operations, add migrations, and preserve atomicity and recovery.
sidebar:
  order: 230
---

SQLite, MySQL, and PostgreSQL implement application-owned persistence interfaces. Concrete pools and SQL stay in `ruphish-adapters`; application code describes the operation and its outcomes. For installation configuration, use [database administration](../../administration/hosting-and-maintenance/databases/index.md).

## Change a provider operation

1. Find the existing application interface and its [shared repository](#share-statements-between-providers) or provider implementations. Change the shared contract first if the operation's meaning changes.
2. Keep authorization, revision comparison, parent/child replacement, attribution, and related event/outbox writes in one atomic operation. An HTTP handler must not assemble a transaction from several independent writes. For campaigns, also follow [participants, delivery, and events](#participants-delivery-and-events).
3. Return the confirmed record and any display identities through the existing `attribution::Saved<T>` boundary. A required identity lookup failure must roll back the write rather than fail response construction after commit.
4. Implement equivalent guarantees for every provider. SQL syntax and locking differ, but caller-visible outcomes must agree.
5. Extend shared provider scenarios and add provider-specific failure cases where the implementation differs. Test through the facade or real executable; use independent SQL for setup, observation, and fault injection.

Read an authorized bounded snapshot before rendering, export generation, or external network work. Release the database transaction before those expensive operations. Persist work ownership and outcome transitions through the provider's atomic contracts.

## Share statements between providers

Most repositories run the same statements on every database. They live once in `crates/ruphish-adapters/src/database/shared/`. A module there defines a `repository!` macro, and each provider module invokes it after `use crate::database::<provider> as provider;`, so the code compiles against that provider's own driver types.

- Write shared statements with `?` and `TRUE`/`FALSE`, and pass them through `dialect::sql`, which numbers the parameters for PostgreSQL. PostgreSQL rejects an integer where a column is a boolean.
- Keep what differs under one name in every provider module. `dialect.rs` owns types, commit errors, generated IDs, dates, and casts. `locks.rs` owns how a transaction starts and which rows it locks.
- Keep a statement in the provider modules when its plan or syntax belongs to one database, such as the claim queries, the dashboard outcomes, and index hints. Do not branch on the provider inside a shared repository.
- Run the affected provider contracts on all three databases after changing a shared statement.

## Participants, delivery, and events

A campaign stores its recipients in `results` and gives each one a participant with a random reference. Reports, exports, webhooks, and the API refer to people by participant.

### Show who a participant is

A [pseudonymous campaign](../../api/results-and-exports.md#reporting-mode) must never return a name, address, or other direct identity after it is created.

- Take the reference, label, name, and position from `database::participants::shown`. It is the only place that decides what a campaign reveals, and it does not read `results` for a pseudonymous campaign. Use it for every page, API, export, or webhook that shows a person.
- Return `ParticipantView` in both modes. Do not add a second type or a separate query for pseudonymous campaigns.
- Read an event's participant through `participants::ShownParticipants`, and select a delivery attempt's Message-ID with `participants::message_id`.
- In a query over all events of a campaign, select only the stored participant and load the people of the resulting page with `participants::ShownParticipants`. Joining `shown` to every event compares it with every participant when the database expects a small campaign, which is how it plans until its statistics catch up with a launch. Extend `crates/ruphish-adapters/tests/support/report_scale.rs` when you change such a query.
- Return an error when the stored mode or reference is invalid. Never fall back to identified data.
- Do not return rows from `results` or the `event_history` view, because both contain addresses. Sending, page rendering, and mailbox matching may use them internally. The overview may count them.
- When you add a field or endpoint that shows a participant, extend `crates/ruphish-adapters/tests/support/pseudonymous_campaigns.rs`, which searches the output for the recipients' identities.

### Write participants and events

- Launch stores its recipients, deliveries, and participants through `participants::launch`, in the launch transaction and several rows per statement. Match assigned IDs to rows by their generated `r_id` or reference, never by row order. An event stores that participant, never the address or `results` row.
- Resolve a recipient to its participant once, through `participants::resolve` or `participants::subject`, and pass the typed `Participant` to every write. Wrap stored keys in `CampaignId`, `RecipientId`, or `ParticipantId` where you read them, and call `get` only to bind them.
- Persist events only through the provider's `events::record`, which also writes the webhook outbox. Build the `NewEvent` with one of its constructors, which decide the event's kind, metadata, and source.
- Record a participant's own request only through `participants::observe`. It handles repeated requests and the event limit; the caller must hold the participant's lock.

### Derive progress

- Events are the only record of engagement, and the recipient's `ruphish_delivery` row is the only record of delivery. Nothing writes to `results` after launch.
- Derive the status and modification date with `recipient_status` and `recipient_modified` from `ruphish_domain::campaign`. Do not store them.

### Change the view or seed tests

- MySQL and PostgreSQL compare the `event_history` view with `history_view.sql` at startup. When the view changes, regenerate that file from a fresh server.
- Tests that insert `results` rows with raw SQL must then run the provider's statement in `crates/ruphish-adapters/tests/support/seeded_audience.rs` or `Inspector::attribute_audience`. Insert recipient events afterwards, with their `participant_id`.

## Preserve shared-resource semantics

Historical `user_id` and `owner_id` columns on shared resources store creator attribution, not private access scope. Accounts, sessions, caller-scoped launch idempotency, and worker leases retain their distinct ownership rules. Deleting an account must not delete shared work.

Imported duplicate names are retained. New shared names are checked under the management write lock, and ambiguous name lookups are rejected. Do not introduce a global unique constraint or rename every ownership column without addressing these different meanings and imported data.

## Failure and uncertainty

A transaction can commit even when its acknowledgement is lost. Preserve typed uncertain outcomes and reconcile through durable operation identity. Do not turn every transport failure into a definite rollback or automatically resend a possibly accepted SMTP message.

Test the relevant cancellation, lock-timeout, pool-recovery, competing-writer, stale-generation, and process-restart cases. SQLite acquires its write transaction before reading the current revision. Server providers serialize short management writes and lock relevant rows before comparing and replacing state. Worker leases remain separate from configuration revisions.

## Add a migration

Released migrations are immutable. The initial schemas are `crates/ruphish-adapters/migrations/{sqlite,mysql,postgres}/1_baseline.sql`. Append forward migrations when changing a released schema; do not edit a released file or its recorded checksum.

The current providers construct their SQLx migration lists explicitly in `src/database/sqlite/startup/migrations.rs`, `src/database/mysql/startup/migrations.rs`, and `src/database/postgres/startup/migrations.rs`. Adding a SQL file to a directory alone does not register it.

For a schema change:

1. Add the forward SQL for every affected provider and register it in that provider's migrator with an ordered version.
2. Trace fresh initialization, upgrade from each supported Ruphish schema, and startup with an already-current database.
3. Update the schema verification expectations and any code that assumes the baseline is the complete current schema. Include indexes, views, constraints, defaults, and provider metadata.
4. Preserve Gophish conversion into a valid Ruphish schema and its subsequent application migrations. Check recovery of interrupted MySQL publication and SQLite rollback/reopen.
5. Verify fresh and upgraded schemas agree, data is preserved or deliberately transformed, and modified/unknown migration histories are rejected.

MySQL commits each DDL statement implicitly, so a forward migration that stops part way cannot roll back. MySQL forward migrations therefore run through the resumable runner in `src/database/mysql/startup/migrations.rs`, not through SQLx's `apply`, which would leave a dirty history row that startup rejects. Declare a MySQL forward migration in `src/database/mysql/startup/forward.rs` as explicit steps: schema steps, each one DDL statement with the objects it creates (`Effect::Create`) or a view it replaces (`Effect::Replace`); the data, kept in `migrations/mysql/<version>_<name>.sql`; and removal steps, each one DDL statement with the objects it removes (`Effect::Remove`). The runner never infers objects from SQL text. Before the first schema step it creates the `_ruphish_migration_progress` marker in its `schema` phase, after refusing to start if any object the migration creates already exists. It commits the data, the history row and the move to the `removal` phase in one transaction, and drops the marker after the last removal step. A start that finds the marker resumes in its phase: it skips schema steps whose objects exist and removal steps whose objects are gone, and rejects a step whose objects are found only partly, because MySQL applies each statement as a whole. A recorded migration without a marker is complete and is never evaluated again, so a removed object that reappears is schema drift that startup validation rejects, never removes. The recorded checksum covers every step and the data. Do not use temporary tables in migrations: the documented MySQL grants exclude `CREATE TEMPORARY TABLES`.

In PostgreSQL check constraints, compare `VARCHAR` columns with a list as `column::text IN ('a', 'b')`. PostgreSQL prints `column IN ('a', 'b')` differently after a dump and restore, so startup would reject the restored database. `postgres_restored_databases_upgrade_and_reopen` fails for such a constraint.

SQL files are pinned to LF through Git attributes so checksums remain stable across platforms. Never initialize populated unrecognized storage as an empty installation.

Use lowercase `snake_case` identifiers, uppercase SQL keywords and types, two-space indentation, and one column or table constraint per line. Leave identifiers unquoted unless the provider requires quoting; MySQL uses backticks for reserved names such as `groups` and `key`, while PostgreSQL's `COLLATE "C"` retains its double quotes. Give seed inserts explicit column lists. Preserve the MySQL baseline's `-- Views` boundary and `CREATE TABLE` line prefixes: conversion uses them to separate and rename staging objects. Formatting changes still change migration checksums, so the released-migration rule applies to them too.

## Update schema verification

| Provider | Verification owner |
| --- | --- |
| SQLite | `src/database/sqlite/startup/schema.rs` compares schema objects with an independent in-memory database built from the registered migrations |
| MySQL | `src/database/mysql/startup/schema_inventory.sql`, `src/database/mysql/startup/schema.json`, and validation in `src/database/mysql/startup/migrations.rs` |
| PostgreSQL | The `INVENTORY` query and verification in `src/database/postgres/startup/migrations.rs`, `schema.json`, and checked view definitions |

All paths in this table are relative to `crates/ruphish-adapters/`. Generate changed server inventories from a fresh disposable schema after applying the intended migrations, using the same inventory query and normalization as the verifier. Exclude database names and data-dependent counters. For MySQL, use `SET NAMES utf8mb4 COLLATE utf8mb4_0900_bin`, matching application connections.

The inventories verify the schema independently of the migration journal. Do not hand-adjust expected metadata simply to silence a startup error. Check valid schemas on both supported server versions and deliberately alter schema objects to verify rejection.

## Maintain Gophish conversion

SQLite's `legacy.rs` recognizes historical schemas and converts their data; `startup.rs` owns locking, verified backups, and connection lifetime. MySQL's `preflight.rs` recognizes source schemas, `upgrade.rs` converts into staging tables, and `migrations.rs` publishes or resumes the conversion. PostgreSQL has no Gophish importer.

Keep original Gophish SQL in `tests/fixtures/sqlite-legacy/` and `tests/fixtures/mysql-legacy/`, with provenance and license notices. Runtime recognition inventories and independent fixtures must agree. Preserve supported identities, hashes, attribution, dates, queue dispositions, and service configuration while applying the documented privacy transformations.

Use the [migration guide](../../migration/from-gophish/index.md) for operator-visible behavior. Development tests must additionally challenge interrupted conversion, malformed or altered schemas, unknown histories, and reopen after success or failure.

## Verify the change

Use [database-provider tests](../testing/database-provider-tests.md) for focused checks, server preparation, version matrices, and cleanup. Run affected consumers when changing shared semantics. Keep [legacy-test obligations](../../../tests/legacy-test-map.toml) accurate and report ignored server cases separately from executed results.
