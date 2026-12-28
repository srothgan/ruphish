---
title: Campaigns
description: Preparation, creation, execution reads, duplication, test sends, and completion.
sidebar:
  order: 20
---

Campaigns are executions. Saving incomplete configuration uses [campaign drafts](campaign-drafts.md). Reads require `view_objects`; preparation, test sends, creation, completion, completion deadlines, and deletion require `modify_objects`. Campaign request bodies are limited to 1 MiB.

## Prepare and launch

`campaign::Create` is accepted by preparation and creation, and nested inside test and draft-launch requests. Unknown fields are rejected.

| Attribute | Type | Contract |
| --- | --- | --- |
| `learning_revision` | `string or null, optional` | Reviewed learning content revision, when a learning page is selected. |
| `name` | `string` | Campaign display name. |
| `url` | `string` | Public URL template. |
| `selection` | `Selections` | Shared resource IDs and optional reviewed revisions. |
| `launch_date` | `string or null` | UTC or offset launch; exclusive with launch_local. Both absent means now. |
| `send_by_date` | `string or null` | UTC or offset distribution end; exclusive with send_by_local. |
| `policy` | `Policy or null` | Optional open tracking and destination choices. |
| `launch_local` | `LocalTime or null` | Named-zone launch input; exclusive with launch_date. |
| `send_by_local` | `LocalTime or null` | Named-zone distribution end; exclusive with send_by_date. |
| `complete_by_date` | `string or null, optional` | UTC or offset completion deadline; exclusive with complete_by_local. See [completion deadline](#completion-deadline). |
| `complete_by_local` | `LocalTime or null, optional` | Named-zone completion deadline; exclusive with complete_by_date. |
| `working_hours` | `WorkingHours or null, optional` | Weekly sending hours, fixed after creation. Null or omitted permits any time. See [working hours](#working-hours). |
| `reporting_mode` | `string, optional` | `identified` (default) or `pseudonymous`. Fixed after creation. See [reporting mode](results-and-exports.md#reporting-mode). |

### Selection

| Attribute | Type | Contract |
| --- | --- | --- |
| groups | ReviewedResource[] | Ordered recipient groups; at least one is required. |
| template | ReviewedResource | Saved email template. |
| page | ReviewedResource | Saved landing page. |
| smtp | ReviewedResource | Saved sending profile. |

| Attribute | Type | Contract |
| --- | --- | --- |
| `id` | `integer` | Shared persistent resource ID. |
| `revision` | `string or null` | Revision shown during review, if already reviewed. |

Preparation resolves missing revisions. For creation, send the reviewed revisions as strings; they detect changes between review and execution. An integer revision used elsewhere in the API is not interchangeable with this string field.

### Policy and schedule

| Attribute | Type | Contract |
| --- | --- | --- |
| `track_opens` | `boolean` | Whether email-open observations are enabled for this campaign. |
| `redirect_url` | `string or null` | Post-submission redirect override. |
| `learning_page_id` | `integer or null, optional` | Selected shared learning page; custom redirect must be empty when present. |

Absent policy defaults to open tracking enabled and the page redirect default. A null `redirect_url` inherits the page value; an empty string explicitly disables the custom redirect. A learning page and a nonempty custom redirect are mutually exclusive. When selecting learning content, carry its reviewed `learning_revision` into the launch command.

Absolute schedule fields accept RFC 3339 strings with an offset. Local schedule objects have `local` (for example `2030-01-01T09:00`) and `time_zone` (for example `Europe/Berlin`). Supply either absolute or local input for each boundary. Missing launch input means immediate launch; missing send-by input means no distribution deadline; missing complete-by input means no completion deadline. Local times are resolved on the server and invalid times are rejected. When clocks move forward, a skipped time moves forward by the same amount. When clocks move back, a repeated time means its first occurrence.

### Working hours

`working_hours` limits sending to one weekly window. All four fields are required:

| Attribute | Type | Contract |
| --- | --- | --- |
| `weekdays` | `string[]` | Lowercase English names, `monday` through `sunday`, on which the window opens. At least one is required. |
| `opens` | `string` | Local start as `HH:MM`, included. |
| `closes` | `string` | Local end as `HH:MM`, excluded. An end earlier than the start falls on the following day. |
| `time_zone` | `string` | IANA zone whose clock the window follows, independent of the launch time zone and of account preferences. |

```json
{
  "weekdays": ["monday", "tuesday", "wednesday", "thursday", "friday"],
  "opens": "09:00",
  "closes": "17:00",
  "time_zone": "Europe/Berlin"
}
```

Preparation and creation reject unfinished or invalid hours and name the field, for example `working_hours.closes`. Responses return the hours in the form the campaign keeps: weekdays once each from Monday, and the canonical zone name. They cannot be changed after launch.

Messages, retries, and manual recovery are submitted only during these hours. Due times do not change: a message that becomes due outside the hours stays `ready` or `retry` and becomes eligible at the next opening, without using a retry. A submission that started before closing may still finish.

### Completion deadline

`complete_by_date` in responses is the time at which the campaign is planned to end, or null when none is planned. The server then completes the campaign with the same effects as [completing it yourself](#post-apicampaignsidcomplete), which remains possible before the deadline.

Only `status` and `completed_date` show that a campaign has ended. `completed_date` is the time of the actual completion, normally within a second or two of the deadline. Until then the campaign still sends emails and records interactions and reports, even if the deadline has just passed. Afterwards it does neither, apart from an email that was already being submitted. If the server was not running at the deadline, it completes the campaign at the next start, before it answers requests. After a database outage, completion can follow up to about half a minute after the database is available again.

The deadline must be in the future and later than the last planned email can be sent. That is the launch time or, if later, the distribution end, moved to the next opening when it falls outside the working hours. Preparation, creation, and later changes reject an earlier deadline with the validation code `deadline_too_early` for `complete_by_local.local`.

[Change or remove the deadline](#put-apicampaignsidcompletion-deadline) at any time before completion. It stays readable afterwards and can no longer be changed.

## POST `/api/campaigns/prepare`

Resolve selections, deduplicate the audience, validate the destination, and render a sample without creating an execution.

**Request:** campaign::Create. **Response:** `200 OK`, `campaign::workflow::Review` as `application/json`.

Request body (`request.json`):

```json
{
  "name": "Training campaign",
  "url": "http://127.0.0.1:8081",
  "selection": {
    "groups": [
      {
        "id": 1,
        "revision": "1"
      }
    ],
    "template": {
      "id": 1,
      "revision": "1"
    },
    "page": {
      "id": 1,
      "revision": "1"
    },
    "smtp": {
      "id": 1,
      "revision": "1"
    }
  },
  "launch_date": "2030-01-01T00:00:00Z",
  "send_by_date": null,
  "policy": {
    "track_opens": false,
    "redirect_url": ""
  },
  "launch_local": null,
  "send_by_local": null
}
```

```sh
curl --request POST "$RUPHISH_URL/api/campaigns/prepare" \
  --header "Authorization: Bearer $RUPHISH_API_KEY" \
  --header "Content-Type: application/json" \
  --data-binary @request.json
```

Example response:

```json
{
  "learning_revision": null,
  "warnings": [],
  "total": 1,
  "duplicate_count": 0,
  "launch_date": 1893456000,
  "send_by_date": null,
  "complete_by_date": null,
  "selection": {
    "groups": [
      {
        "id": 1,
        "revision": "1",
        "name": "Training recipients"
      }
    ],
    "template": {
      "id": 1,
      "revision": "1",
      "name": "Training message"
    },
    "page": {
      "id": 1,
      "revision": "1",
      "name": "Training page"
    },
    "smtp": {
      "id": 1,
      "revision": "1",
      "name": "Training sender"
    }
  },
  "policy": {
    "track_opens": false,
    "redirect_url": ""
  },
  "working_hours": null,
  "first_eligible_date": null,
  "reporting_mode": "identified",
  "mailer_enabled": true,
  "conflict_count": 0,
  "conflicts": [],
  "preview": {
    "subject": "Training notification",
    "html": "<p>Hello Ada</p>",
    "text": "Hello Ada",
    "visible_sender": "training@example.com",
    "transport_sender": "training@example.com"
  }
}
```

### Review fields

| Attribute | Type | Contract |
| --- | --- | --- |
| `learning_revision` | `string or null` | Learning-page revision included in the reviewed launch. |
| `warnings` | `resources::details::PageWarning[]` | Advisory findings on the processed landing page. |
| `total` | `integer` | Number of unique recipients. |
| `duplicate_count` | `integer` | Number of discarded duplicate entries. |
| `launch_date` | `integer` | Resolved launch time in UTC seconds. |
| `send_by_date` | `integer or null` | Optional distribution end in UTC seconds. |
| `complete_by_date` | `integer or null` | [Completion deadline](#completion-deadline) in UTC seconds. |
| `selection` | `Selection<ReviewedResource>` | Resolved resource selections. |
| `policy` | `Policy` | Effective tracking policy confirmed by review. |
| `working_hours` | `WorkingHours or null` | [Working hours](#working-hours) in the form the launch will keep. |
| `first_eligible_date` | `integer or null` | First time at or after launch that is inside the working hours, in UTC seconds. Null without working hours. Not a promise of delivery at that time. |
| `reporting_mode` | `string` | How results will refer to participants. |
| `mailer_enabled` | `boolean` | Whether delivery is enabled by startup configuration. |
| `conflict_count` | `integer` | Total conflicts including those beyond the displayed sample. |
| `conflicts` | `Conflict[]` | Bounded conflicting recipient sample. |
| `preview` | `Preview` | Rendered sample using the first recipient. |

The audience is deduplicated by email, retaining the first occurrence in group and recipient order. `duplicate_count` counts discarded rows; differing recipient attributes are reported as conflicts without creating multiple deliveries. `selection` adds `name` to each reviewed resource.

| Attribute | Type | Contract |
| --- | --- | --- |
| `email` | `string` | Recipient mailbox identity. |
| `kept` | `RecipientAttributes` | Attributes retained from the first occurrence. |
| `discarded` | `RecipientAttributes` | Conflicting attributes from a later occurrence. |

`kept` and `discarded` each contain `first_name`, `last_name`, and `position` strings. The conflict sample is bounded; use `conflict_count` for the full count.

| Attribute | Type | Contract |
| --- | --- | --- |
| `subject` | `string` | Rendered subject. |
| `html` | `string` | Rendered HTML body. |
| `text` | `string` | Rendered plain-text body. |
| `visible_sender` | `string` | Rendered visible From address. |
| `transport_sender` | `string` | SMTP envelope sender. |

## POST `/api/campaigns/`

Create an execution using the reviewed resource selections.

**Request:** campaign::Create. **Response:** `201 Created`, `campaign::details::Campaign` as `application/json`.

Use a fresh key for each intended execution. Reuse the same key and typed request after an uncertain response; a different request with the same key conflicts. Keys are nonempty and at most 128 bytes. The header is optional for direct creation, but omitting it removes this retry protection.

Request body (`request.json`):

```json
{
  "name": "Training campaign",
  "url": "http://127.0.0.1:8081",
  "selection": {
    "groups": [
      {
        "id": 1,
        "revision": "1"
      }
    ],
    "template": {
      "id": 1,
      "revision": "1"
    },
    "page": {
      "id": 1,
      "revision": "1"
    },
    "smtp": {
      "id": 1,
      "revision": "1"
    }
  },
  "launch_date": "2030-01-01T00:00:00Z",
  "send_by_date": null,
  "policy": {
    "track_opens": false,
    "redirect_url": ""
  },
  "launch_local": null,
  "send_by_local": null
}
```

```sh
curl --request POST "$RUPHISH_URL/api/campaigns/" \
  --header "Authorization: Bearer $RUPHISH_API_KEY" \
  --header 'Idempotency-Key: training-campaign-2030-01' \
  --header "Content-Type: application/json" \
  --data-binary @request.json
```

Example response:

```json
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
  "complete_by_date": null,
  "revision": 1,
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
  "working_hours": null,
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
  "groups": [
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
      "revision": 1,
      "id": 1,
      "name": "Training recipients",
      "modified_date": "2026-11-03T12:00:00Z",
      "targets": [
        {
          "email": "ada@example.com",
          "first_name": "Ada",
          "last_name": "Lovelace",
          "position": "Engineer"
        }
      ]
    }
  ]
}
```

### Campaign response

| Attribute | Type | Contract |
| --- | --- | --- |
| `track_opens` | `boolean` | Whether this campaign collects email-open observations. |
| `id` | `integer` | Execution identity. |
| `name` | `string` | Display name. |
| `status` | `CampaignStatus` | Campaign lifecycle. |
| `created_date` | `string or null` | Creation timestamp, or explicitly unknown. |
| `launch_date` | `string or null` | Launch timestamp, or explicitly unknown. |
| `send_by_date` | `string or null` | Distribution end, or no deadline. |
| `complete_by_date` | `string or null` | [Completion deadline](#completion-deadline); null when none is planned. |
| `revision` | `integer` | Required to change the completion deadline. Raised by each such change, not by delivery or completion. |
| `completed_date` | `string or null` | Completion timestamp, or not completed. |

| Attribute | Type | Contract |
| --- | --- | --- |
| `url` | `string` | Public campaign URL. |
| `template` | `Resource<Template>` | Frozen template; unavailable imported resources have explicit empty records. |
| `page` | `Resource<Page>` | Frozen landing page. |
| `smtp` | `Resource<Profile>` | Frozen sender identity with current transport settings, never the stored password. |
| `working_hours` | `WorkingHours or null` | [Working hours](#working-hours) fixed at launch; null permits any time. |
| `reporting_mode` | `string` | `identified` or `pseudonymous`. See [reporting mode](results-and-exports.md#reporting-mode). |
| `participants` | `Participant[]` | The immutable audience in label order. |
| `timeline` | `Event[], optional` | Committed history; omitted when empty and in creation acknowledgements. |
| `groups` | `Resource<Group> or null[], optional` | Source groups, supplied only when acknowledging the creation of an identified campaign. |

The response also includes [attribution](conventions.md#attribution). `template`, `page`, and `smtp` use their resource response shapes. Authored content and audience are captured for the execution; sending credentials and domain eligibility remain operational dependencies.

### Participant and timeline fields

| Attribute | Type | Contract |
| --- | --- | --- |
| `participant` | `ParticipantView` | The person this row is about. See [participants](results-and-exports.md#participants). |
| `position` | `string` | Administrator-supplied position; empty when unknown and in a pseudonymous campaign. |
| `status` | `string` | Gophish-compatible status derived from the recipient's delivery state and recorded events: `Submitted Data`, `Clicked Link` or `Email Opened` when such an event exists, otherwise `Email Sent` (accepted), `Retrying`, `Error` (failed, blocked or uncertain outcome), or `Scheduled` until unsent or cancelled work is due and `Sending` after. |
| `reported` | `boolean` | Whether a report event is recorded. |
| `send_date` | `string or null` | Delivery due time in whole UTC seconds: scheduled, next retry, or last outcome; null when unknown. |
| `modified_date` | `string or null` | Latest recorded event for the recipient, or the campaign creation time without one, in whole UTC seconds; null when unknown. The event itself keeps its recorded precision in the timeline. |

| Attribute | Type | Contract |
| --- | --- | --- |
| `client` | `Info or null` | Immutable coarse request categories; null for historical or non-client observations and in a pseudonymous campaign. |
| `campaign_id` | `integer` | Owning execution. |
| `participant` | `ParticipantView or null` | The person who caused the event; null for campaign-wide events. |
| `time` | `string or null` | Recorded time, or explicitly unknown. |
| `message` | `string` | Recorded event name. |
| `details` | `string` | Sanitized string-encoded metadata; never participant-entered values. |

`details` is sanitized JSON encoded inside a string, or an empty string when no details remain.

| Campaign `status` | Meaning |
| --- | --- |
| Created | Created execution. |
| Queued | Waiting for its scheduled launch. |
| In progress | Active execution. |
| Emails Sent | Supported imported lifecycle state. |
| Completed | Closed execution. |

## GET `/api/campaigns/`

List complete execution records. Prefer overview or directory when full content and timelines are unnecessary.

**Request:** No body. **Response:** `200 OK`, `Vec<campaign::details::Campaign>` as `application/json`.

```sh
curl --request GET "$RUPHISH_URL/api/campaigns/" \
  --header "Authorization: Bearer $RUPHISH_API_KEY"
```

Example response:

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
    "complete_by_date": null,
    "revision": 1,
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
    "working_hours": null,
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

## GET `/api/campaigns/{id}`

Read one execution and its recorded audience and timeline.

**Request:** No body. **Response:** `200 OK`, `campaign::details::Campaign` as `application/json`.

```sh
curl --request GET "$RUPHISH_URL/api/campaigns/1" \
  --header "Authorization: Bearer $RUPHISH_API_KEY"
```

Example response:

```json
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
  "complete_by_date": null,
  "revision": 1,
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
  "working_hours": null,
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
```

## GET `/api/campaigns/{id}/context`

Read operational context without full content or recipient history. The `ETag` header holds the campaign revision.

**Request:** No body. **Response:** `200 OK`, `campaign::reads::Header` as `application/json`.

```sh
curl --request GET "$RUPHISH_URL/api/campaigns/1/context" \
  --header "Authorization: Bearer $RUPHISH_API_KEY"
```

Example response:

```json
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
  "id": 1,
  "name": "Training campaign",
  "reporting_mode": "identified",
  "status": "Queued",
  "launch_date": "2030-01-01T00:00:00Z",
  "send_by_date": null,
  "complete_by_date": null,
  "completed_date": null,
  "revision": 1,
  "url": "http://127.0.0.1:8081",
  "template": {
    "id": 1,
    "name": "Training message"
  },
  "page": {
    "id": 1,
    "name": "Training page"
  },
  "smtp": {
    "id": 1,
    "name": "Training sender"
  },
  "subject": "Training notification",
  "profile_sender": "training@example.com",
  "template_sender": "",
  "total": 1,
  "policy": {
    "track_opens": false,
    "redirect_url": ""
  },
  "working_hours": null,
  "domain_id": 1,
  "domain_block": null
}
```

### Context fields

| Attribute | Type | Contract |
| --- | --- | --- |
| `id` | `integer` | Execution identity. |
| `name` | `string` | Display name. |
| `reporting_mode` | `string` | `identified` or `pseudonymous`. |
| `status` | `CampaignStatus` | Lifecycle state. |
| `launch_date` | `string or null` | Preserved timestamp. |
| `send_by_date` | `string or null` | Distribution end; null when absent. |
| `complete_by_date` | `string or null` | [Completion deadline](#completion-deadline); null when none is planned. |
| `completed_date` | `string or null` | Actual completion; null while unfinished or when unknown. |
| `revision` | `integer` | Required to change the completion deadline. Raised by each such change, not by delivery or completion. |
| `url` | `string` | Public campaign URL. |
| `template` | `Resource` | Selected email template. |
| `page` | `Resource` | Selected landing page. |
| `smtp` | `Resource` | Selected sending profile. |
| `subject` | `string or null` | Current subject; null when unavailable. |
| `profile_sender` | `string or null` | Current sender; null when unavailable. |
| `template_sender` | `string or null` | Current override; null when unavailable. |
| `total` | `integer` | Confirmed audience size. |
| `policy` | `Policy or null` | Effective policy; null for unsupported legacy state. |
| `domain_id` | `integer or null` | Bound domain identity. |
| `working_hours` | `WorkingHours or null` | [Working hours](#working-hours) fixed at launch; null permits any time. |
| `domain_block` | `string or null` | Current domain eligibility failure. |

Resource references contain numeric `id` and nullable `name`. `policy` contains `track_opens`, `redirect_url`, and optional `learning_page_id`; null means no known historical policy.

## GET `/api/campaigns/overview`

Read a bounded page of execution contexts.

**Request:** Query: campaign::request::OverviewPage. **Response:** `200 OK`, `campaign::reads::Overview` as `application/json`.

```sh
curl --request GET "$RUPHISH_URL/api/campaigns/overview?after=0&limit=50" \
  --header "Authorization: Bearer $RUPHISH_API_KEY"
```

Example response:

```json
{
  "items": [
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
      "id": 1,
      "name": "Training campaign",
      "reporting_mode": "identified",
      "status": "Queued",
      "launch_date": "2030-01-01T00:00:00Z",
      "send_by_date": null,
      "complete_by_date": null,
      "completed_date": null,
      "revision": 1,
      "url": "http://127.0.0.1:8081",
      "template": {
        "id": 1,
        "name": "Training message"
      },
      "page": {
        "id": 1,
        "name": "Training page"
      },
      "smtp": {
        "id": 1,
        "name": "Training sender"
      },
      "subject": "Training notification",
      "profile_sender": "training@example.com",
      "template_sender": "",
      "total": 1,
      "policy": {
        "track_opens": false,
        "redirect_url": ""
      },
      "working_hours": null,
      "domain_id": 1,
      "domain_block": null
    }
  ],
  "next_after": null,
  "mailer_enabled": true
}
```

| Attribute | Type | Contract |
| --- | --- | --- |
| `after` | `integer` | Continuation returned by the previous page. |
| `limit` | `integer or null` | Requested page size. |
| `completed` | `boolean or null` | Optional completion filter. |

Pass `next_after` as the next request’s `after`; null ends traversal. `completed=true` selects completed executions, false selects unfinished executions, and omission selects both. `mailer_enabled` reflects startup configuration.

## GET `/api/campaigns/directory`

List saved drafts and executions in one bounded directory.

**Request:** Query: campaign::request::DirectoryPage. **Response:** `200 OK`, `campaign::reads::Directory` as `application/json`.

```sh
curl --request GET "$RUPHISH_URL/api/campaigns/directory?filter=all&sort=name&order=asc" \
  --header "Authorization: Bearer $RUPHISH_API_KEY"
```

Example response:

```json
{
  "items": [
    {
      "id": "1",
      "revision": null,
      "name": "Training campaign",
      "kind": "campaign",
      "status": "Queued",
      "total": 1,
      "launch_date": "2030-01-01T00:00:00Z",
      "reporting_mode": "identified"
    }
  ],
  "next_after": null
}
```

| Attribute | Type | Contract |
| --- | --- | --- |
| filter | string | `all` (default), `drafts`, `active`, `completed`, or `executions`. |
| sort | string, optional | `recent`, `name`, `status`, `total`, or `launch`. |
| order | string, optional | `asc` (default for explicit sort) or `desc`. Requires `sort`. |
| after | string | Copy `next_after` unchanged and URL-encode it. Keep the caller, filter, sort, and order unchanged. Each page contains at most 50 items. |

Directory items contain a string `id`, `name`, nullable draft `revision`, `kind` (`draft` or `campaign`), and the corresponding `status`. Draft states are `draft` and `launched`; execution states are listed above. `total` and `launch_date` are nullable for drafts. `reporting_mode` is `identified` or `pseudonymous`; a draft can still change it.

## GET `/api/campaigns/summary`

List execution metadata and progression counts.

**Request:** No body. **Response:** `200 OK`, `campaign::details::Summaries` as `application/json`.

```sh
curl --request GET "$RUPHISH_URL/api/campaigns/summary" \
  --header "Authorization: Bearer $RUPHISH_API_KEY"
```

Example response:

```json
{
  "total": 1,
  "campaigns": [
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
      "complete_by_date": null,
      "revision": 1,
      "completed_date": null,
      "reporting_mode": "identified",
      "stats": {
        "total": 1,
        "sent": 0,
        "opened": 0,
        "clicked": 0,
        "submitted_data": 0,
        "email_reported": 0,
        "error": 0
      }
    }
  ]
}
```

## GET `/api/campaigns/{id}/summary`

Read metadata and progression counts for one execution.

**Request:** No body. **Response:** `200 OK`, `campaign::details::Summary` as `application/json`.

```sh
curl --request GET "$RUPHISH_URL/api/campaigns/1/summary" \
  --header "Authorization: Bearer $RUPHISH_API_KEY"
```

Example response:

```json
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
  "complete_by_date": null,
  "revision": 1,
  "completed_date": null,
  "reporting_mode": "identified",
  "stats": {
    "total": 1,
    "sent": 0,
    "opened": 0,
    "clicked": 0,
    "submitted_data": 0,
    "email_reported": 0,
    "error": 0
  }
}
```

| Attribute | Type | Contract |
| --- | --- | --- |
| `total` | `integer` | Audience size. |
| `sent` | `integer` | Recorded SMTP acceptances. |
| `opened` | `integer` | Cumulative opens. |
| `clicked` | `integer` | Cumulative clicks. |
| `submitted_data` | `integer` | Recorded submissions. |
| `email_reported` | `integer` | Independent reports. |
| `error` | `integer` | Recipients whose delivery failed, is blocked, or has an uncertain outcome, counted even when they have engagement events. |

These summary counts represent recipient progression: a submission contributes to clicked and opened counts, and a click contributes to opened. SMTP acceptance is never inferred. Use [results](results-and-exports.md) for separate observed totals and unique counts.

## GET `/api/campaigns/{id}/draft`

Return editable duplication input without persisting a saved draft.

**Request:** No body. **Response:** `200 OK`, `campaign::workflow::Duplicate` as `application/json`.

```sh
curl --request GET "$RUPHISH_URL/api/campaigns/1/draft" \
  --header "Authorization: Bearer $RUPHISH_API_KEY"
```

Example response:

```json
{
  "name": "Training campaign (copy)",
  "url": "http://127.0.0.1:8081",
  "selection": {
    "groups": [
      {
        "id": 1
      }
    ],
    "template": {
      "id": 1
    },
    "page": {
      "id": 1
    },
    "smtp": {
      "id": 1
    }
  },
  "policy": {
    "track_opens": false,
    "redirect_url": ""
  },
  "working_hours": null,
  "reporting_mode": "identified"
}
```

The duplication response contains `name`, `url`, ID-only `selection`, nullable `policy`, nullable `working_hours`, and `reporting_mode`. A pseudonymous campaign returns no `groups`, so select them again. It carries no launch time, send-by time, completion deadline, or reviewed revisions; prepare the new configuration before creating or launching it.

## POST `/api/campaigns/test`

Send a prepared sample to one explicit recipient without creating an execution.

**Request:** campaign::Test. **Response:** `200 OK`, `common::Envelope<()>` as `application/json`.

`campaign` uses the command above. `email` is the test destination; rendering uses Sample Recipient as the recipient name. Success means SMTP acceptance, not inbox delivery.

Request body (`request.json`):

```json
{
  "campaign": {
    "name": "Training campaign",
    "url": "http://127.0.0.1:8081",
    "selection": {
      "groups": [
        {
          "id": 1,
          "revision": "1"
        }
      ],
      "template": {
        "id": 1,
        "revision": "1"
      },
      "page": {
        "id": 1,
        "revision": "1"
      },
      "smtp": {
        "id": 1,
        "revision": "1"
      }
    },
    "launch_date": "2030-01-01T00:00:00Z",
    "send_by_date": null,
    "policy": {
      "track_opens": false,
      "redirect_url": ""
    },
    "launch_local": null,
    "send_by_local": null
  },
  "email": "tester@example.com"
}
```

```sh
curl --request POST "$RUPHISH_URL/api/campaigns/test" \
  --header "Authorization: Bearer $RUPHISH_API_KEY" \
  --header "Content-Type: application/json" \
  --data-binary @request.json
```

Example response:

```json
{
  "success": true,
  "message": "Accepted by SMTP server",
  "data": null
}
```

## POST `/api/campaigns/{id}/complete`

Close the execution and stop pending delivery work.

**Request:** No body. **Response:** `200 OK`, `common::Envelope<()>` as `application/json`.

```sh
curl --request POST "$RUPHISH_URL/api/campaigns/1/complete" \
  --header "Authorization: Bearer $RUPHISH_API_KEY"
```

Example response:

```json
{
  "success": true,
  "message": "Campaign completed successfully!",
  "data": null
}
```

## PUT `/api/campaigns/{id}/completion-deadline`

Set or move the [completion deadline](#completion-deadline) of a launched campaign.

**Request:** campaign::CompletionDeadline. **Response:** `200 OK`, `campaign::reads::Header` as `application/json`, with the new revision as `ETag`.

Send exactly one of `complete_by_date` and `complete_by_local`, and the campaign `revision` as `If-Match`. A missing revision returns `428`, a stale one `412`, and a deadline that is not allowed `400`. A completed campaign returns `409` with the code `CAMPAIGN_COMPLETED`.

Request body (`request.json`):

```json
{
  "complete_by_local": {
    "local": "2030-02-01T18:00",
    "time_zone": "Europe/Berlin"
  }
}
```

```sh
curl --request PUT "$RUPHISH_URL/api/campaigns/1/completion-deadline" \
  --header "Authorization: Bearer $RUPHISH_API_KEY" \
  --header 'If-Match: "1"' \
  --header "Content-Type: application/json" \
  --data-binary @request.json
```

The response has the [context fields](#context-fields), here with `"complete_by_date": "2030-02-01T17:00:00Z"` and `"revision": 2`.

## DELETE `/api/campaigns/{id}/completion-deadline`

Remove the completion deadline, so that the campaign stays open until you complete it.

**Request:** No body. **Response:** `200 OK`, `campaign::reads::Header` as `application/json`, with the new revision as `ETag`.

Revisions and completed campaigns are handled as for [setting the deadline](#put-apicampaignsidcompletion-deadline).

```sh
curl --request DELETE "$RUPHISH_URL/api/campaigns/1/completion-deadline" \
  --header "Authorization: Bearer $RUPHISH_API_KEY" \
  --header 'If-Match: "2"'
```

## DELETE `/api/campaigns/{id}`

Delete the execution and its retained campaign data.

**Request:** No body. **Response:** `200 OK`, `common::Envelope<()>` as `application/json`.

```sh
curl --request DELETE "$RUPHISH_URL/api/campaigns/1" \
  --header "Authorization: Bearer $RUPHISH_API_KEY"
```

Example response:

```json
{
  "success": true,
  "message": "Campaign deleted successfully!",
  "data": null
}
```
