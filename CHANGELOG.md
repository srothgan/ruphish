# Changelog

Development previews have short notes on GitHub Releases. This changelog records user-facing changes for final releases.

## Unreleased

### Features

- Enforce bounded JSON object requests (by [@srothgan](https://github.com/srothgan) in #149).
- Add CSV downloads for saved recipient groups (#112) (by [@pankaj-basnet](https://github.com/pankaj-basnet) in #139).
- Record campaign results through campaign reporting participants and derive recipient status from delivery and events; see [Upgrade to 0.2.0](https://ruphish.com/docs/migration/releases/0-2-0/) before upgrading (by [@srothgan](https://github.com/srothgan) in #150).
- Built-in `Viewer` role with read/export access (`view_objects`) and no modify or administration permissions. New and upgraded SQLite, MySQL, and PostgreSQL installations receive the role automatically and idempotently; custom roles and permission mappings are preserved. (#114) (by [@pankaj-basnet](https://github.com/pankaj-basnet) in #151).
- Describe each person with one `participant` in campaign, delivery, and result responses, webhooks, and exports, in place of separate recipient fields. Update API clients, webhook receivers, and export scripts; see [Upgrade to 0.2.0](https://ruphish.com/docs/migration/releases/0-2-0/) (#135) (by [@srothgan](https://github.com/srothgan) in #162).
- Return only campaign metadata when a saved draft is launched, instead of every participant. Update API clients that read the launch response; see [Upgrade to 0.2.0](https://ruphish.com/docs/migration/releases/0-2-0/) (by [@srothgan](https://github.com/srothgan)).
- Create pseudonymous campaigns, which show pseudonyms instead of names and addresses in Sending, Results, exports, and webhooks (#136, #137) (by [@srothgan](https://github.com/srothgan)).
- Download a saved recipient group as CSV from its page, including with read-only access (#113) (by [@pankaj-basnet](https://github.com/pankaj-basnet) in #169).
- Limit a campaign's sending, including retries, to chosen weekdays and hours in a named time zone, and see the hours, the earliest sending time, and the next opening (#124, #125, #126) (by [@srothgan](https://github.com/srothgan)).
- Complete a campaign automatically at a planned deadline, which you can set while preparing it and move or remove until then (#120, #121, #122) (by [@srothgan](https://github.com/srothgan)).
- Protect HTTPS, mail, mailbox, webhook, and database connections with post-quantum key exchange when the other side supports it (by [@srothgan](https://github.com/srothgan)).
- Choose how fast each sending profile sends campaign mail with `SMTP_SEND_INTERVAL_MS`, for example without a pause through your own mail server or more slowly for a provider with strict limits; the default stays at two messages per second (by [@srothgan](https://github.com/srothgan)).
- Choose how fast each webhook endpoint receives its events with `WEBHOOKS_SEND_INTERVAL_MS`; the default stays at two events per second (by [@srothgan](https://github.com/srothgan)).

### Fixes

- Start normally on a PostgreSQL database restored with `pg_dump` and `pg_restore`, instead of rejecting its schema as unsupported (#163) (by [@srothgan](https://github.com/srothgan)).
- Let every account replace its own API key, offer the Viewer role in the account form, and protect the last administrator by permission instead of role name (#115) (by [@srothgan](https://github.com/srothgan)).
- Show Viewers the saved details instead of disabled forms, and hide hints about creating content they cannot create (#116) (by [@srothgan](https://github.com/srothgan)).
- Keep a sending profile working when the database is briefly unavailable just before a message is sent, instead of pausing it for up to 15 minutes (by [@srothgan](https://github.com/srothgan)).
- Continue sending through a profile within about two minutes after Ruphish crashed or was killed, instead of up to 20 minutes (by [@srothgan](https://github.com/srothgan)).
- Open the results of large campaigns quickly, without blocking other pages on SQLite or timing out on PostgreSQL right after a launch (by [@srothgan](https://github.com/srothgan)).
- Open the dashboard quickly on SQLite after large campaigns, without blocking other pages (by [@srothgan](https://github.com/srothgan)).
- Launch campaigns with up to 100,000 recipients without running into the request time limit (by [@srothgan](https://github.com/srothgan)).
- Launch large campaigns on SQLite without blocking participants and other pages for as long (by [@srothgan](https://github.com/srothgan)).
- Create and edit recipient groups with up to 100,000 members without running into the request time limit (by [@srothgan](https://github.com/srothgan)).
- Keep sending and the rest of Ruphish responsive while a very large number of messages is due (by [@srothgan](https://github.com/srothgan)).
- Search recipients in campaign results after typing pauses instead of loading a report for every character (by [@srothgan](https://github.com/srothgan)).
- Use far less memory for undo when editing large templates and pages visually (by [@srothgan](https://github.com/srothgan)).
- Stop refreshing mailbox and webhook pages in hidden browser tabs, and refresh less often while the server is failing (by [@srothgan](https://github.com/srothgan)).
- Deliver webhooks to every endpoint at its own steady speed, without holding them back for a slow receiver (by [@srothgan](https://github.com/srothgan)).
- Pause a webhook endpoint that answers 429, or 503 with `Retry-After`, so a busy receiver no longer loses events of a large backlog (by [@srothgan](https://github.com/srothgan)).

### Dependencies

- Update vulnerable Rust and JavaScript dependencies (by [@srothgan](https://github.com/srothgan) in #149).
- Update the template engine, which adds `{{else with}}` and stops templates that use excessive memory or nest too deeply (by [@srothgan](https://github.com/srothgan)).

## 0.1.0 - 2026-11-13

Initial release of Ruphish, a self-hosted phishing simulation platform and successor to Gophish.

### Added

- Create personalized phishing emails with reusable recipient groups, email templates, attachments, and landing pages.
- Save campaign drafts, preview and review content before launch, and send immediately or schedule delivery over a chosen time window.
- Send through your own SMTP service, test sending profiles, and inspect delivery attempts with recovery options for uncertain sends.
- Manage campaign domains and verify them before use, with an optional administrator policy requiring verification.
- Show reusable learning pages after form submissions to explain the exercise and help recipients recognize phishing.
- Explore dashboards and campaign and recipient timelines, with optional email-open tracking, click and submission events, password-presence indicators, and browser and device categories. Export results as CSV or Excel (XLSX).
- Process reported phishing emails through multiple IMAP mailboxes and forward campaign events to signed webhooks.
- Work together on shared resources, drafts, campaigns, and results, with account permissions, creator and editor attribution, and protection against conflicting edits.
- Use the interface in English or German, with separate date-format and time-zone preferences.
- Automate resource management, campaigns, and reporting through a documented HTTP API.
- Run as a standalone native executable with the administration interface included, or deploy with Docker Compose. Choose SQLite, MySQL, or PostgreSQL for storage.
- Migrate supported Gophish SQLite and MySQL databases.

The built-in submission collector records interactions and password presence without collecting entered usernames, passwords, one-time codes, or other form values. Learning pages provide educational content without tracking training completion. See [participant data](https://ruphish.com/docs/user-guide/results/participant-data/) for collection details and limits.

Start with the [installation guide](https://ruphish.com/docs/getting-started/install-ruphish/) or [your first campaign](https://ruphish.com/docs/getting-started/run-your-first-campaign/). If you are moving from Gophish, review the [migration guide](https://ruphish.com/docs/migration/): Ruphish has its own interface and API contracts, so existing integrations need review.
