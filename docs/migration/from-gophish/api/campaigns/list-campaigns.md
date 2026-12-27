---
title: List campaigns
description: Migrate GET /api/campaigns/ to the current Ruphish contract.
sidebar:
  order: 201
prev: {"label": "Choose endpoint comparisons", "link": "/docs/migration/from-gophish/api/"}
next: {"label": "Verify and cut over", "link": "/docs/migration/from-gophish/verification-and-rollback/"}
---

Update the campaign parser for shared visibility, nullable dates, snapshots, and sanitized history.

| | Gophish 0.12.1 | Ruphish |
| --- | --- | --- |
| Operation | `GET /api/campaigns/` | `GET /api/campaigns/` |
| Success | `200 OK` | `200 OK` |
| Response type | `[]models.Campaign` | `Vec<campaign::details::Campaign>` |

Use a Bearer API key. The [common changes](../common-contract-changes.md) explain shared access, error handling, metadata, and example conventions.

## Required changes

| Attribute / behavior | Gophish 0.12.1 | Ruphish / client change |
| --- | --- | --- |
| Visibility | Campaigns selected by authenticated owner. | Shared installation campaigns, subject to permissions. |
| `id`, `name`, `status`, `url` | Integer ID and strings. | Retained. `status` is campaign lifecycle, not SMTP outcome. |
| Schedule/completion dates | RFC 3339 strings; unset values can be Go zero time. | Nullable RFC 3339 strings. Use null for no deadline or completion. |
| Attribution and `track_opens` | Absent. | Nullable attribution fields and an explicit boolean open-tracking setting. |
| `reporting_mode` | Absent. | `identified` or `pseudonymous`. Migrated campaigns are `identified`; a [pseudonymous campaign](../../../../api/results-and-exports.md#reporting-mode) uses the same fields without names or addresses. |
| `template`, `page`, `smtp` | Related resource objects loaded from saved resources. | Authored content/sender identity snapshots with resource metadata. SMTP transport stays live; password is omitted and `has_password` added. |
| `results` | Array of recipients with `id`, `email`, `first_name`, `last_name`, `position`, and status fields. | Replaced by `participants`. Each has `participant` with `reference`, `label` (the address), and `name` (first and last name joined), plus `position` and the status fields. |
| `results[].id` | String public recipient token. | Removed. Use `participant.reference`; it is not the tracking token. |
| `results[].ip`, `latitude`, `longitude` | Could contain network/location data. | Removed. Ruphish keeps no network or location data for recipients. |
| `timeline[].email` | Recipient address. | Replaced by `timeline[].participant`, null for campaign-wide events. |
| `timeline[].details`, `client` | String-encoded details could contain captured values and raw browser data; no `client`. | Sanitized string details plus nullable coarse `client` categories. Imported `client` is null. |

## Gophish request

`GET /api/campaigns/`

No request body.

## Gophish response

```json
[
  {
    "id": 1,
    "name": "Training campaign",
    "status": "Queued",
    "created_date": "2026-11-03T12:00:00Z",
    "launch_date": "2030-01-01T00:00:00Z",
    "send_by_date": "0001-01-01T00:00:00Z",
    "completed_date": "0001-01-01T00:00:00Z",
    "url": "http://127.0.0.1:8081",
    "template": {
      "id": 1,
      "name": "Training message",
      "modified_date": "2026-11-03T12:00:00Z",
      "subject": "Training notification",
      "text": "Hello {{.FirstName}}",
      "html": "<p>Hello {{.FirstName}}</p>",
      "envelope_sender": "",
      "attachments": []
    },
    "page": {
      "id": 1,
      "name": "Training page",
      "modified_date": "2026-11-03T12:00:00Z",
      "html": "<html><head></head><body><h1>Training page</h1></body></html>",
      "redirect_url": "",
      "capture_credentials": false,
      "capture_passwords": false
    },
    "smtp": {
      "id": 1,
      "name": "Training sender",
      "modified_date": "2026-11-03T12:00:00Z",
      "interface_type": "SMTP",
      "host": "smtp.example.com:587",
      "from_address": "training@example.com",
      "ignore_cert_errors": false,
      "headers": [],
      "username": "training@example.com",
      "password": "example-password"
    },
    "results": [
      {
        "id": "AbCd1234",
        "email": "ada@example.com",
        "first_name": "Ada",
        "last_name": "Lovelace",
        "position": "Engineer",
        "status": "Scheduled",
        "ip": "",
        "latitude": 0.0,
        "longitude": 0.0,
        "reported": false,
        "send_date": "2030-01-01T00:00:00Z",
        "modified_date": "2026-11-03T12:00:00Z"
      }
    ],
    "timeline": [
      {
        "campaign_id": 1,
        "email": "",
        "time": "2026-11-03T12:00:00Z",
        "message": "Campaign Created",
        "details": ""
      }
    ]
  }
]
```

## Ruphish request

No request body.

```sh
curl --request GET "$RUPHISH_URL/api/campaigns/" \
  --header "Authorization: Bearer $RUPHISH_API_KEY"
```

## Ruphish response

```json
[
  {
    "created_at": "2026-11-03T12:00:00Z",
    "created_by": {
      "id": 1,
      "username": "operator",
      "deleted": false
    },
    "edited_by": {
      "id": 1,
      "username": "operator",
      "deleted": false
    },
    "edited_at": "2026-11-03T12:00:00Z",
    "track_opens": false,
    "id": 1,
    "name": "Training campaign",
    "status": "Queued",
    "created_date": "2026-11-03T12:00:00Z",
    "launch_date": "2030-01-01T00:00:00Z",
    "send_by_date": null,
    "completed_date": null,
    "url": "http://127.0.0.1:8081",
    "template": {
      "created_at": "2026-11-03T12:00:00Z",
      "created_by": {
        "id": 1,
        "username": "operator",
        "deleted": false
      },
      "edited_by": {
        "id": 1,
        "username": "operator",
        "deleted": false
      },
      "edited_at": "2026-11-03T12:00:00Z",
      "revision": 1,
      "id": 1,
      "name": "Training message",
      "modified_date": "2026-11-03T12:00:00Z",
      "subject": "Training notification",
      "text": "Hello {{.FirstName}}",
      "html": "<p>Hello {{.FirstName}}</p>",
      "envelope_sender": "",
      "attachments": []
    },
    "page": {
      "created_at": "2026-11-03T12:00:00Z",
      "created_by": {
        "id": 1,
        "username": "operator",
        "deleted": false
      },
      "edited_by": {
        "id": 1,
        "username": "operator",
        "deleted": false
      },
      "edited_at": "2026-11-03T12:00:00Z",
      "revision": 1,
      "id": 1,
      "name": "Training page",
      "modified_date": "2026-11-03T12:00:00Z",
      "html": "<h1>Training page</h1>",
      "redirect_url": ""
    },
    "smtp": {
      "created_at": "2026-11-03T12:00:00Z",
      "created_by": {
        "id": 1,
        "username": "operator",
        "deleted": false
      },
      "edited_by": {
        "id": 1,
        "username": "operator",
        "deleted": false
      },
      "edited_at": "2026-11-03T12:00:00Z",
      "revision": 1,
      "id": 1,
      "name": "Training sender",
      "modified_date": "2026-11-03T12:00:00Z",
      "interface_type": "SMTP",
      "host": "smtp.example.com:587",
      "from_address": "training@example.com",
      "ignore_cert_errors": false,
      "headers": [],
      "username": "training@example.com",
      "has_password": true
    },
    "reporting_mode": "identified",
    "participants": [
      {
        "participant": {
          "reference": "5f0c6d0e9b7a4c0f8a4be2c1d3f60718",
          "label": "ada@example.com",
          "name": "Ada Lovelace"
        },
        "position": "Engineer",
        "status": "Scheduled",
        "reported": false,
        "send_date": "2030-01-01T00:00:00Z",
        "modified_date": "2026-11-03T12:00:00Z"
      }
    ],
    "timeline": [
      {
        "client": null,
        "campaign_id": 1,
        "participant": null,
        "time": "2026-11-03T12:00:00Z",
        "message": "Campaign Created",
        "details": ""
      }
    ]
  }
]
```

## Behavior and verification

Requires `view_objects`. These full projections can include substantial content and history. An empty `timeline` is omitted; source `groups` are supplied when an identified campaign is created, not ordinary reads. New paged directory/overview endpoints are available through the current reference.

Check one imported campaign and one newly launched campaign, including missing historical attribution and an absent timeline.

Current contract: [List campaigns](../../../../api/campaigns.md). Comparison source: [Gophish handler at the pinned version](https://github.com/gophish/gophish/blob/95618469799295e2c0fec980805a2dfbb818816b/controllers/api/campaign.go).
