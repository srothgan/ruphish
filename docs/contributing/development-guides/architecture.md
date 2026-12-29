---
title: Architecture
description: Understand the application components, dependency direction, and main request and worker flows.
sidebar:
  order: 210
---

Ruphish has a native Rust server, an administration interface compiled from Leptos to WebAssembly, and a separate listener for participant pages and observations. SQLite, MySQL, or PostgreSQL stores application state. Workers deliver mail, verify domains, process reporting mailboxes, and send webhooks.

The administration browser calls HTTP endpoints; it never connects directly to a database or mail service. Participant pages are rendered by the server and do not require the administration bundle.

## Responsibility boundaries

| Crate | Owns | Direct workspace dependencies |
| --- | --- | --- |
| `ruphish-domain` | Invariants, validation, permissions, state transitions, scheduling rules | None |
| `ruphish-contracts` | Browser-safe request/response types and wire serialization | Domain |
| `ruphish-application` | Use cases, transaction boundaries, storage and integration interfaces | Domain |
| `ruphish-adapters` | Databases, SMTP, IMAP, webhooks, imports, rendering, outbound policy | Domain, application |
| `ruphish-http` | Routing, session/CSRF integration, authorization boundaries, contract mapping | Application, contracts |
| `ruphish-ui` | Admin pages, client requests, incomplete edit state, presentation | Contracts, domain |
| `ruphish` | CLI/configuration, dependency wiring, listeners, workers, shutdown | Backend crates; never UI |

`tests/workspace.rs` verifies permitted direct workspace dependencies. Keep business rules in the domain, use cases and provider interfaces in the application layer, and external-system details in adapters. The executable wires these pieces together and owns their lifetime.

The `ruphish-fuzz` workspace member owns fuzz entry points and deterministic harness assertions. It shares the root lockfile and dependency patches, depends inward on product crates, and stays outside the default product build. Select it explicitly for harness tests or instrumented campaigns. The workspace tests also verify that dependency resolution retains the temporary SQLx pool and template escape-decoder fixes until their replacement issues are resolved.

## Module organization

Related modules live under their owning feature or responsibility. Campaign contracts, for example, group commands, requests, details, workflow responses, and reads under `ruphish-contracts/src/campaign/`. Database providers are private children of `ruphish-adapters/src/database/`; each provider groups startup/schema preparation, campaigns, and integration workers without exposing its pool through the facade. Statements that every database runs live once under `database/shared/`; see [database development](database-development.md#share-statements-between-providers).

The UI library owns both browser views and the state exercised by native tests. Feature folders such as `campaigns/`, `resources/`, and `overview/` keep their queries and state beside their views. Browser-only modules are gated to `wasm32`; the binary only calls the library's mounting entry point. Shared controls remain under `shared/components/`, with shared forms, dates, navigation, and state under `shared/` and transport/query infrastructure under `api/`.

Editable recipient-group rows belong to `resources/recipients/`. Campaign recipient analysis and delivery history belong to `campaigns/results/` and `campaigns/delivery/`. Saved sender-profile connection checks and test emails use production `profile_diagnostics` modules; automated regressions remain in test modules and test targets.

## Follow a resource edit

1. The UI loads a browser-safe response and keeps the editable form separate from the confirmed record.
2. The HTTP layer authenticates the request, decodes its contract, and maps it to an application input.
3. Shared domain validation checks the input. The application/provider operation checks the caller's permissions and the current revision.
4. The provider saves the record, nested content, new revision, and attribution in one transaction.
5. HTTP maps the confirmed result to a response. The UI updates its confirmed state while preserving any newer local edits.

A stale revision fails without overwriting another person's change. A lost response can leave the client uncertain even if the database committed. These are different outcomes and require different recovery behavior. See [backend development](backend-development.md), [database development](database-development.md), and [frontend development](frontend-development.md).

## Follow a campaign

Campaign preparation resolves selected resources and recipients, validates the intended destinations, and produces review data. Launch stores the audience, policy, and immutable content snapshot. Later resource edits do not rewrite a launched campaign's email or pages.

Delivery workers claim persisted work, compose personalized messages, use the current SMTP transport, and persist the outcome. An SMTP server can accept a message before Ruphish loses the acknowledgement of its own database write; recovery must preserve this uncertainty rather than resend blindly.

Participant requests resolve a registered origin and campaign before rendering a page or accepting an observation. Event persistence and publication of related work must stay atomic. Webhook and mailbox workers similarly use durable claims/checkpoints so restart and competing processes do not erase ownership decisions.

### Working hours

`campaign::working_hours` in the domain crate defines when a campaign with working hours may send. Drafts may hold unfinished hours. Preparation, launch, and every read of a launched campaign convert them through the same validator, and launch stores the reviewed policy with the campaign.

A policy has one or more weekdays, one daily window set to the minute, and one named IANA time zone. The start is included and the end excluded. A window that ends earlier than it starts continues into the next day and belongs to the weekday on which it opens. Policies without weekdays, with equal start and end times, or with an unknown zone are invalid. Several windows per day, holidays, and recipient-local zones are not supported.

The queue applies the policy twice, each time from the stored hours and the current time, so no opening times are stored. A claim skips campaigns that are closed, and the submission check repeats the test because hours may close while a message is prepared. A message stopped there returns to the queue with its due time and retry count unchanged. Damaged stored hours hold only their own campaign and are logged.

Sending is eligible only while the local clock shows a time inside the window. Schedule input instead moves a skipped local time forward, but doing that here would permit sending outside the configured hours. When clocks move forward, skipped times are lost, which can remove a short window for that day. When clocks move back, a repeated time inside the window is eligible both times.

Working hours combine with the other sending rules as follows:

- **Initial sending window and retries:** A message may be sent once it is due and working hours are open. Working hours do not change due times or redistribute recipients, so messages that become due while closed all become eligible at the next opening. Waiting does not consume a retry, and an operator's retry waits as well.
- **Completion:** Completion takes precedence. Messages and retries still waiting when a campaign completes are not sent.

### Campaign schedule

`campaign::schedule` in the domain crate holds the launch, distribution end, completion deadline, and working hours in UTC seconds, together with the rules between them. Saved drafts, preparation, launch, and changes after launch all use it, so a deadline is always judged with the working hours that can postpone the last planned email.

The completion deadline is a plan. `campaigns.status` and `completed_date` remain the only record that a campaign ended, and sending and participant requests do not consult the deadline. The boundary is therefore the transaction that completes the campaign: whatever is recorded or submitted before it counts, and nothing new is afterwards.

The campaign schedule worker checks once a second for due campaigns and completes each in its own transaction, with the same operation as an operator. It reads the deadline and locks the campaign in one statement, so a moved deadline is never applied and several servers cannot complete a campaign twice. It runs in every server mode and without the mailer. Startup completes overdue campaigns before the listeners serve requests. No timers are kept in memory.

`campaigns.revision` protects the settings an operator can change after launch. Delivery progress and completion do not raise it, so a running campaign does not invalidate an operator's open form.

## HTTP surfaces

| Surface | Purpose |
| --- | --- |
| `/api/` | Resource and workflow endpoints; the [HTTP reference](../../api/index.md) documents API-key integration access |
| `/auth/` | Browser authentication and session lifecycle |
| `/internal/` | Browser-only account operations, such as preferences |
| `/health/live`, `/health/ready` | Unauthenticated deployment probes |
| Participant listener | Campaign pages, learning content, and observations |

Public API contracts and browser session behavior have different consumers. Internal routes are not an additional integration API. Keep authorization and credential handling at their respective boundaries.

## Shared state and privacy

Application resources are shared across the installation according to role permissions. Historical creator columns retain attribution; they do not restrict a resource to its creator. Accounts, sessions, caller-scoped idempotency keys, and worker claims still have their own ownership rules.

The built-in participant collector accepts a closed observation schema and optional presence booleans. It does not collect entered usernames, passwords, OTPs, or arbitrary form values. Authored landing-page scripts can read their own controls, so the collector guarantee is separate from arbitrary authored code. Review privacy changes through collection, decoding, persistence, logs, exports, and webhooks.

## Find the next level of detail

| Question | Guide |
| --- | --- |
| How do I change a request, validation rule, or worker? | [Backend development](backend-development.md) |
| How do transactions, schema checks, and migrations work? | [Database development](database-development.md) |
| How do I preserve form state and handle late responses? | [Frontend development](frontend-development.md) |
| Where do translations and time conversion belong? | [Localization](localization.md) |
| Which tests cover the change? | [Testing](../testing/index.md) |
