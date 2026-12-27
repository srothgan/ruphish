---
title: Results and exports
description: Analysis filters, event shapes, observation counts, and CSV or XLSX downloads.
sidebar:
  order: 23
---

These endpoints require `view_objects`. Results distinguish observed event totals, unique recipients, and cumulative progression. Export applies the same selection filters to a downloadable snapshot.

## GET `/api/campaigns/{id}/results`

Read filtered counts, participant rows, events, and time buckets.

**Request:** Query: reporting::Filter. **Response:** `200 OK`, `campaign::reads::Results` as `application/json`.

This independent example shows an active campaign with one public click. The source filter excludes SMTP and campaign-lifecycle events from the observed counts; delivery state remains visible on the participant row.

```sh
curl --request GET "$RUPHISH_URL/api/campaigns/1/results?source=public&offset=0&limit=50" \
  --header "Authorization: Bearer $RUPHISH_API_KEY"
```

Example response:

```json
{
  "reporting_mode": "identified",
  "track_opens": true,
  "first_observed": {
    "accepted": null,
    "opened": null,
    "clicked": 1793707200,
    "submitted": null,
    "reported": null
  },
  "last_observed": {
    "accepted": null,
    "opened": null,
    "clicked": 1793707200,
    "submitted": null,
    "reported": null
  },
  "id": 1,
  "name": "Training campaign",
  "status": "In progress",
  "as_of": 1793707260,
  "audience": 1,
  "unique": {
    "accepted": 0,
    "opened": 0,
    "clicked": 1,
    "submitted": 0,
    "reported": 0
  },
  "progression": {
    "accepted": 0,
    "opened": 1,
    "clicked": 1,
    "submitted": 0,
    "reported": 0
  },
  "totals": {
    "accepted": 0,
    "opened": 0,
    "clicked": 1,
    "submitted": 0,
    "reported": 0
  },
  "recipient_total": 1,
  "event_total": 1,
  "participants": [
    {
      "participant": {
        "reference": "5f0c6d0e9b7a4c0f8a4be2c1d3f60718",
        "label": "ada@example.com",
        "name": "Ada Lovelace"
      },
      "delivery": "accepted",
      "counts": {
        "accepted": 0,
        "opened": 0,
        "clicked": 1,
        "submitted": 0,
        "reported": 0
      }
    }
  ],
  "events": [
    {
      "client": {
        "browser": "firefox",
        "os": "linux",
        "device": "desktop"
      },
      "edited": false,
      "id": 3,
      "participant": {
        "reference": "5f0c6d0e9b7a4c0f8a4be2c1d3f60718",
        "label": "ada@example.com",
        "name": "Ada Lovelace"
      },
      "time": "2026-11-03T12:00:00Z",
      "kind": {
        "type": "known",
        "value": "link_clicked"
      },
      "source": "public",
      "password_present": null,
      "username_present": null
    }
  ],
  "buckets": [
    {
      "time": 1793707200,
      "counts": {
        "accepted": 0,
        "opened": 0,
        "clicked": 1,
        "submitted": 0,
        "reported": 0
      }
    }
  ],
  "participant_buckets": [
    {
      "time": 1793707200,
      "counts": {
        "accepted": 0,
        "opened": 0,
        "clicked": 1,
        "submitted": 0,
        "reported": 0
      }
    }
  ],
  "bucket_seconds": 60
}
```

### Query fields

| Attribute | Type | Contract |
| --- | --- | --- |
| `participant` | `string or null` | Participant reference. |
| `participants` | `string` | Comma-separated participant references for multi-selection; empty means all. |
| `from` | `integer or null` | Inclusive UTC seconds. |
| `until` | `integer or null` | Exclusive UTC seconds. |
| `event` | `string` | Select participants with any of these comma-separated event identifiers in the time/source scope, retaining all their scoped events. Empty means no selection. Validated by HTTP. |
| `search` | `string` | Text within a label or name, or a whole reference. |
| `source` | `string` | Observation source supplied by the client; the HTTP boundary validates it. |
| `event_sort` | `EventSort` | Event ordering before pagination. |
| `event_order` | `SortDirection` | Event direction, independent of participant ordering. |
| `sort` | `RecipientSort` | Participant ordering before pagination, independent of event ordering. |
| `order` | `SortDirection` | Sort direction; equal values follow ascending label order. |
| `offset` | `integer` | Row offset. |
| `limit` | `integer` | Page length. |
| `format` | `string` | Download format. |
| `scope` | `string` | Download scope. |

| Parameter | Accepted values and behavior |
| --- | --- |
| participant / participants | A 32-character reference, or up to 200 comma-separated references. Omission or an empty multi-selection selects all. A malformed reference returns `400`, and one from another campaign `404`. |
| from / until | Inclusive start and exclusive end in Unix seconds; start must precede end. |
| event | Comma-separated keys: `campaign_created`, `email_sent`, `email_error`, `email_opened`, `link_clicked`, `form_submitted`, `email_reported`, `delivery_reconciled`. Selects participants with any matching event and retains their other scoped events. |
| source | `operator`, `legacy`, `application`, `public`, or `mailbox`; empty means all. |
| sort / order | Participant sort: `participant` (default, by label), `name`, `delivery`, `accepted`, `opened`, `clicked`, `submitted`, `reported`. Direction: `asc` (default) or `desc`. |
| event_sort / event_order | Event sort: `time` (default), `kind`, `source`, or `password_present`. Direction defaults to `desc`. |
| offset / limit | Defaults 0 and 50. Limit must be 1–200. Participant and event orderings are independent. |
| format / scope | Export only: `csv` or `xlsx`; `events`, `recipients` (the participant table), or `all`. CSV cannot use `all`. Defaults: `csv`, `events`. |

### Response fields

| Attribute | Type | Contract |
| --- | --- | --- |
| `reporting_mode` | `string` | `identified` or `pseudonymous`. See [reporting mode](#reporting-mode). |
| `track_opens` | `boolean` | Whether open counts represent an enabled observation channel. |
| `first_observed` | `ObservationTimes` | First observed UTC second per metric, before pagination; absent without valid evidence. |
| `last_observed` | `ObservationTimes` | Latest observed UTC second per metric, before pagination. |
| `id` | `integer` | Campaign identity. |
| `name` | `string` | Campaign display name. |
| `status` | `CampaignStatus` | Lifecycle state. |
| `as_of` | `integer` | Snapshot UTC seconds. |
| `audience` | `integer` | Unfiltered audience size. |
| `unique` | `Counts` | Unique participants per observed event type. |
| `progression` | `Counts` | Cumulative participant progression. |
| `totals` | `Counts` | Effective event counts. |
| `recipient_total` | `integer` | Matching participants before pagination. |
| `event_total` | `integer` | Matching events before pagination. |
| `participants` | `ResultParticipant[]` | Participant page. |
| `events` | `ResultEvent[]` | Event page. |
| `buckets` | `Bucket[]` | Chart intervals. |
| `participant_buckets` | `Bucket[]` | Cumulative distinct participants per action, independent of pagination. |
| `bucket_seconds` | `integer` | Interval width in seconds. |

`Counts` always contains integer `accepted`, `opened`, `clicked`, `submitted`, and `reported` members. `totals` counts observations, including repeats. `unique` counts participants with each observed event. `progression` also counts submissions as clicks and opens, and clicks as opens; it never infers SMTP acceptance. `first_observed` and `last_observed` use those same five keys with nullable Unix timestamps, without progression inference.

### Participant, event, and bucket fields

| Attribute | Type | Contract |
| --- | --- | --- |
| `participant` | `ParticipantView` | The person this row is about. See [participants](#participants). |
| `delivery` | `DeliveryState` | Current transport outcome. Every participant has one; imported recipients without queued work carry the outcome their Gophish status recorded. |
| `counts` | `Counts` | Observed event counts. |

| Attribute | Type | Contract |
| --- | --- | --- |
| `client` | `Info or null` | Immutable coarse request categories; null for historical or non-client observations and in a pseudonymous campaign. |
| `edited` | `boolean` | Whether an operator has changed the event values since creation. |
| `id` | `integer` | Event identity. |
| `participant` | `ParticipantView or null` | The person who caused the event; null for campaign-wide events. |
| `time` | `string` | Normalized UTC timestamp. |
| `kind` | `events::RecordedKind` | Event kind. |
| `source` | `Source` | Observation provenance. |
| `password_present` | `boolean or null` | Presence only, when recorded. |
| `username_present` | `boolean or null` | Username presence when explicitly recorded, never inferred from addressing. |

| Attribute | Type | Contract |
| --- | --- | --- |
| `time` | `integer` | UTC bucket start. |
| `counts` | `Counts` | Observed event counts. |

A recorded event kind is tagged JSON, for example:

```json
{"type":"known","value":"link_clicked"}
```

Imported unrecognized kinds use `{"type":"historical","value":"Original label"}`. Presence fields record booleans, not entered usernames or passwords. Null means unknown evidence; it is different from false.

### Participants

Results, delivery rows, campaign details, webhooks, and exports describe a person with the same three fields, called `ParticipantView` in this reference:

| Attribute | Type | Contract |
| --- | --- | --- |
| `reference` | `string or null` | Random 32-character reference, valid only within its campaign. Use it to select results, [delivery](delivery-and-history.md), and [events](event-corrections.md). Null only for imported history whose address matched no single recipient. |
| `label` | `string` | The recipient's address, or the pseudonym in a pseudonymous campaign. |
| `name` | `string` | The recipient's name; empty when unknown and in a pseudonymous campaign. |

### Reporting mode

Every campaign reports in one mode, fixed when it is created. Set `reporting_mode` when [creating a campaign](campaigns.md#prepare-and-launch) or saving a [draft](campaign-drafts.md#configuration-fields); the default is `identified`.

Both modes use the same routes, fields, filters, and sort keys, and record the same totals, progression, charts, delivery states, event kinds, and event times. In a pseudonymous campaign, a participant looks like this:

```json
{
  "reference": "5f0c6d0e9b7a4c0f8a4be2c1d3f60718",
  "label": "participant-1@pseudonymous.invalid",
  "name": ""
}
```

The number in the label is assigned at random, and the label can never receive mail. `position` is empty; `client` and the `message_id` of a delivery attempt are null. After the campaign is created, its responses, exports, and webhooks contain no names, addresses, or groups, and searching for a name or address finds nothing.

Pseudonymous reporting is not anonymous. The database and its backups store which recipient each pseudonym belongs to, recipient groups still contain the names, and exact times can be matched against mail or proxy logs.

### Client observations

`client` is null when no client observation was collected. Otherwise it has this shape:

```json
{"browser":"firefox","os":"linux","device":"desktop"}
```

| Attribute | Values |
| --- | --- |
| browser | `unknown`, `chrome`, `edge`, `firefox`, `safari`, `opera`, `samsung_internet`, `internet_explorer` |
| os | `unknown`, `windows`, `macos`, `linux`, `android`, `ios`, `chromeos` |
| device | `unknown`, `desktop`, `mobile`, `tablet` |

These are coarse request categories, not verified device identities. Responses exclude raw User-Agent headers, versions, models, and submitted field values.

## GET `/api/campaigns/{id}/export`

Download the filtered snapshot in the campaign's [reporting mode](#reporting-mode). **Request:** query `reporting::Filter`, no body. **Response:** `200 OK`, CSV bytes or an XLSX workbook, with `Content-Disposition: attachment`.

```sh
curl --request GET "$RUPHISH_URL/api/campaigns/1/export?format=csv&scope=events" \
  --header "Authorization: Bearer $RUPHISH_API_KEY" \
  --output campaign-events.csv
```

Example `text/csv; charset=utf-8` response for a selection with no events:

```csv
Event ID,Participant,Participant reference,Time (UTC),Event,Source,Password present,Edited,Browser,Operating system,Device
```

For a workbook containing both tables, request `?format=xlsx&scope=all` and save the response as `.xlsx`. Its media type is `application/vnd.openxmlformats-officedocument.spreadsheetml.sheet`; the response is binary, not JSON. Export contains the selected snapshot rather than just the current on-screen page. Participant send and modification dates are whole UTC seconds, while event times keep their recorded precision. CSV cells beginning with spreadsheet formula characters are prefixed to prevent formula execution.

The tables and columns are the same in both reporting modes:

| Table | Columns |
| --- | --- |
| `recipients` | Participant, Participant reference, Name, Position, Delivery, Accepted events, Open events, Click events, Submission events, Report events, Send Date (UTC), Modified Date (UTC) |
| `events` | Event ID, Participant, Participant reference, Time (UTC), Event, Source, Password present, Edited, Browser, Operating system, Device |

**Participant** holds the label and **Participant reference** the reference from the results; both are empty for campaign-wide events. For a pseudonymous campaign, **Name**, **Position**, **Browser**, **Operating system**, and **Device** are empty. A workbook always has a **Summary** sheet, and **Participants** or **Events** depending on the scope.
