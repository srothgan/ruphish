//! Pseudonymous and identified campaigns with the same audience and journey, side by side.
//! Everything outside the results view must agree on what happened and differ only in how it
//! refers to a participant.
use super::pseudonymous_reporting::{
    FIREFOX, MARKERS, ORIGIN, audience, filter, journey, selection,
};
use super::query_work::Inspector;
use super::*;
use ruphish_application::{
    campaign::{DeliverySelection, DeliveryView},
    event_edit::{Action, Change, Presence, Value},
    integrations::WebhookEdit,
    reporting::{Mode, ParticipantReference},
};
use ruphish_domain::events::{Kind as EventKind, RecordedKind};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use webhook_receiver::Receiver;

/// The executable tests' receiver, which verifies every signature over the exact wire body.
#[path = "../../../../tests/support/webhook_receiver.rs"]
mod webhook_receiver;

/// One campaign of the pair, its public tracking identifiers and its delivery view.
struct Launched {
    id: i64,
    rids: BTreeMap<String, String>,
    delivery: DeliveryView,
}
impl Launched {
    /// The participant whose label contains `text`.
    fn participant(&self, text: &str) -> ParticipantReference {
        let mut rows = self.delivery.items.iter();
        let row = rows.find(|r| r.participant.label.contains(text)).unwrap();
        row.participant.reference.clone().unwrap()
    }
}

async fn launch(
    db: &Database,
    actor: auth::Identity,
    input: &campaign::Create,
    mode: Mode,
    now: i64,
) -> Launched {
    let mut input = input.clone();
    input.reporting = mode;
    input.name = format!("Side by side {mode:?}");
    let campaigns = db.campaigns();
    let created = campaigns.create(actor, input, now).await.unwrap();
    assert_eq!(created.reporting, mode);
    let rids = journey(db, created.id, now).await;
    Launched {
        id: created.id,
        rids,
        delivery: campaigns
            .deliveries(actor, created.id, 0, 50)
            .await
            .unwrap(),
    }
}

/// `config` is reopened with a policy that lets webhooks reach the loopback receiver.
pub(super) async fn exercise(
    config: Config,
    inspect: &mut Inspector,
    actor: auth::Identity,
    mut input: campaign::Create,
    now: i64,
) {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let policy = Policy::new(&["127.0.0.1".into()]).unwrap();
    let opened = database::open(config, policy).await.unwrap();
    let db = &opened;
    let receiver = Receiver::new();
    let hook = db
        .integrations()
        .save_webhook(
            actor,
            None,
            WebhookEdit {
                name: "Participant events".into(),
                url: receiver.url.clone(),
                secret: Some("HOOK-SECRET-CANARY".into()),
                active: true,
                revision: None,
            },
        )
        .await
        .unwrap();
    let group = audience(db, actor, "Side by side").await;
    input.groups = vec![selection(&group)];
    input.idempotency = None;
    let hidden = launch(db, actor, &input, Mode::Pseudonymous, now).await;
    let named = launch(db, actor, &input, Mode::Identified, now).await;

    let active = details(db, actor, &hidden, &named, now + 60).await;
    delivery(db, actor, &hidden, &named).await;
    overview(db, actor, &hidden, &named, now + 60).await;
    webhooks(db, inspect, &receiver, &hidden, &named, &active).await;
    corrections(db, inspect, actor, &hidden, &named, &active, now + 100).await;
    corrupt(db, inspect, &receiver, &hidden, &active, now + 200).await;

    for id in [hidden.id, named.id] {
        db.campaigns().delete(actor, id).await.unwrap();
    }
    db.resources()
        .delete(
            actor,
            Kind::Group,
            group.id,
            Some(group.revision.to_string()),
        )
        .await
        .unwrap();
    db.integrations()
        .delete_webhook(actor, hook.id, Some(hook.revision))
        .await
        .unwrap();
    opened.close().await;
}

/// Campaign details keep every participant's progress and the whole timeline. Returns the
/// participant with every observation.
async fn details(
    db: &Database,
    actor: auth::Identity,
    hidden: &Launched,
    named: &Launched,
    now: i64,
) -> ParticipantReference {
    let hidden = db.campaigns().get(actor, hidden.id).await.unwrap();
    let named = db.campaigns().get(actor, named.id).await.unwrap();
    assert!(
        hidden.groups.is_empty(),
        "membership of a source group is identity"
    );
    assert_eq!(named.groups.len(), 1);
    let labels: Vec<_> = hidden.participants.iter().map(|p| &p.view.label).collect();
    assert_eq!(
        labels,
        [
            "participant-1@pseudonymous.invalid",
            "participant-2@pseudonymous.invalid",
            "participant-3@pseudonymous.invalid"
        ]
    );
    for participant in &hidden.participants {
        assert_eq!(
            (
                participant.view.name.as_str(),
                participant.position.as_str()
            ),
            ("", "")
        );
    }
    let ada = &named.participants[0];
    assert_eq!(ada.view.label, MARKERS[0]);
    assert_eq!(ada.view.name, "Adalind Zebraname");
    assert_eq!(ada.position, "Marker-Position");
    // The same things happened at the same times, whoever is asking.
    let history = |campaign: &campaign::Campaign| {
        let mut events: Vec<_> = campaign
            .events
            .iter()
            .map(|e| (e.time.clone(), e.message.clone(), e.participant.is_some()))
            .collect();
        events.sort();
        events
    };
    assert_eq!(history(&hidden), history(&named));
    let progress = |campaign: &campaign::Campaign| {
        let mut members: Vec<_> = campaign
            .progress(now)
            .into_values()
            .map(|p| (p.status, p.delivery.as_str(), p.send_date, p.modified_date))
            .collect();
        members.sort();
        members
    };
    assert_eq!(progress(&hidden), progress(&named));
    assert_eq!(
        campaign::progression(&hidden.progress(now)),
        [2, 2, 1, 1, 1]
    );
    let events: Vec<_> = hidden
        .events
        .iter()
        .map(|e| (&e.view, e.client, &e.time, &e.message, &e.details))
        .collect();
    let events = format!("{events:?}");
    for secret in MARKERS.into_iter().chain(["identity-marker", "Firefox"]) {
        assert!(!events.contains(secret), "{secret} in {events}");
    }
    let analysis = db
        .reporting()
        .analysis(actor, hidden.id, filter())
        .await
        .unwrap();
    let mut rows = analysis.participants.into_iter();
    let active = rows.find(|p| p.counts == [1, 1, 1, 1, 1]).unwrap();
    assert!(
        hidden
            .participants
            .iter()
            .any(|p| p.view == active.participant),
        "details and results name the same participant"
    );
    active.participant.reference.unwrap()
}

/// Sending works alike in both modes and refers to participants as the results do.
async fn delivery(db: &Database, actor: auth::Identity, hidden: &Launched, named: &Launched) {
    assert_eq!(hidden.delivery.campaign.reporting, Mode::Pseudonymous);
    assert_eq!(named.delivery.campaign.reporting, Mode::Identified);
    let outcomes = |launched: &Launched| {
        let mut rows: Vec<_> = launched
            .delivery
            .items
            .iter()
            .map(|row| (row.state.as_str(), row.attempt_count))
            .collect();
        rows.sort();
        rows
    };
    assert_eq!(outcomes(hidden), outcomes(named));
    let shown = |launched: &Launched| {
        let mut rows: Vec<_> = launched
            .delivery
            .items
            .iter()
            .map(|row| row.participant.clone())
            .collect();
        rows.sort_by(|a, b| a.label.cmp(&b.label));
        rows
    };
    for launched in [hidden, named] {
        let results = db
            .reporting()
            .analysis(actor, launched.id, filter())
            .await
            .unwrap();
        let results: Vec<_> = results
            .participants
            .into_iter()
            .map(|row| row.participant)
            .collect();
        assert_eq!(shown(launched), results);
    }
    let campaigns = db.campaigns();
    let failed = |launched: &Launched| {
        let mut rows = launched.delivery.items.iter();
        let row = rows.find(|r| r.state.as_str() == "failed").unwrap();
        row.participant.reference.clone().unwrap()
    };
    for (launched, other) in [(hidden, named), (named, hidden)] {
        let failed = failed(launched);
        let attempts = campaigns
            .delivery_attempts(actor, launched.id, &failed, None)
            .await
            .unwrap();
        assert_eq!(attempts.participant, failed);
        assert_eq!(attempts.attempts.len(), 1);
        assert_eq!(
            attempts.attempts[0].message_id.is_some(),
            launched.id == named.id,
            "a message identifier leads to the address in mail server logs"
        );
        let one = |campaign| {
            let selection = DeliverySelection::Participant(failed.clone());
            campaigns.select_deliveries(actor, campaign, selection, 50)
        };
        let selected = one(launched.id).await.unwrap();
        assert_eq!(selected.items.len(), 1);
        assert_eq!(
            selected.items[0].participant.reference.as_ref(),
            Some(&failed)
        );
        assert!(selected.next_after.is_none());
        assert!(matches!(one(other.id).await, Err(Error::NotFound(_))));
        assert!(matches!(
            campaigns
                .delivery_attempts(actor, other.id, &failed, None)
                .await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            campaigns
                .resolve(actor, other.id, &failed, 1, "retry", 0)
                .await,
            Err(Error::NotFound(_))
        ));
    }
}

/// The dashboard counts both campaigns alike, and it and the directory tell them apart.
async fn overview(
    db: &Database,
    actor: auth::Identity,
    hidden: &Launched,
    named: &Launched,
    now: i64,
) {
    let snapshot = db.overview().snapshot(actor, now).await.unwrap();
    let recent = |id| snapshot.recent.iter().find(|c| c.id == id).unwrap();
    let (hidden, named) = (recent(hidden.id), recent(named.id));
    assert_eq!((hidden.recipients, named.recipients), (3, 3));
    assert_eq!(hidden.outcomes, named.outcomes);
    assert!(hidden.outcomes.clicked > 0 && hidden.outcomes.reported > 0);
    assert_eq!(
        (hidden.reporting, named.reporting),
        (Mode::Pseudonymous, Mode::Identified)
    );

    let store = db.campaigns();
    let mut expected = BTreeMap::from([
        (("campaign", hidden.id), Mode::Pseudonymous),
        (("campaign", named.id), Mode::Identified),
    ]);
    for mode in [Mode::Pseudonymous, Mode::Identified] {
        let draft = store
            .create_draft(
                actor,
                (format!("side-by-side-{}", mode.as_str()), "draft".into()),
                campaign::drafts::Configuration {
                    reporting_mode: mode,
                    ..Default::default()
                },
                0,
                now,
            )
            .await
            .unwrap();
        expected.insert(("draft", draft.id), mode);
    }
    let sorted = ruphish_domain::pagination::SortedPage {
        sort: ruphish_domain::pagination::DirectorySort::Name,
        order: ruphish_domain::reporting::SortDirection::Asc,
        scope: "side-by-side".into(),
        after: None,
    };
    for sorted in [None, Some(sorted)] {
        let page = store
            .directory(
                actor,
                campaign::directory::Filter::All,
                campaign::directory::Cursor {
                    sorted,
                    ..Default::default()
                },
                200,
            )
            .await
            .unwrap();
        assert!(page.next_after.is_none());
        for ((kind, id), mode) in &expected {
            let row = page
                .items
                .iter()
                .find(|row| {
                    row.id == id.to_string() && row.revision.is_some() == (*kind == "draft")
                })
                .unwrap();
            assert_eq!(row.reporting, *mode, "{kind} {id}");
        }
    }
    for ((kind, id), _) in expected {
        if kind == "draft" {
            store.delete_draft(actor, id, 1).await.unwrap();
        }
    }
}

/// Delivers everything due, treating retry delays as elapsed. Bodies by event identity.
async fn deliver(
    db: &Database,
    inspect: &mut Inspector,
    receiver: &Receiver,
) -> BTreeMap<i64, Vec<u8>> {
    let mut bodies = BTreeMap::new();
    for _ in 0..50 {
        inspect
            .execute("UPDATE ruphish_webhook_jobs SET due=0 WHERE state IN ('queued','retry')")
            .await;
        deliver_webhooks(db.integrations().as_ref()).await.unwrap();
        while let Ok((event, body)) = receiver.requests.recv_timeout(Duration::ZERO) {
            bodies.insert(event.parse().unwrap(), body);
        }
        let pending = "SELECT COUNT(*) FROM ruphish_webhook_jobs WHERE state IN ('queued','retry')";
        if inspect.scalar(pending).await == 0 {
            return bodies;
        }
    }
    panic!("webhook jobs did not drain");
}

/// Webhooks carry each event once, with the participant its campaign shows, and a retry changes nothing.
async fn webhooks(
    db: &Database,
    inspect: &mut Inspector,
    receiver: &Receiver,
    hidden: &Launched,
    named: &Launched,
    active: &ParticipantReference,
) {
    // The receiver first refuses, so these jobs are retried from storage.
    deliver_webhooks(db.integrations().as_ref()).await.unwrap();
    let refused: Vec<_> = receiver.requests.try_iter().collect();
    // Server databases claim one job per webhook at a time.
    assert!(!refused.is_empty());
    receiver.status.store(204, Ordering::SeqCst);
    let bodies = deliver(db, inspect, receiver).await;
    for (event, body) in refused {
        assert_eq!(
            bodies[&event.parse::<i64>().unwrap()],
            body,
            "a retry presents the event exactly as the first attempt did"
        );
    }
    let mut messages: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    let mut credited = 0;
    let ada = named.participant("zebra-ada");
    for body in bodies.values() {
        let text = std::str::from_utf8(body).unwrap();
        let value: serde_json::Value = serde_json::from_str(text).unwrap();
        let campaign = value["campaign_id"].as_i64().unwrap();
        let keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
        assert_eq!(
            keys,
            [
                "campaign_id",
                "client",
                "details",
                "message",
                "participant",
                "reporting_mode",
                "time"
            ],
            "both modes send the same shape"
        );
        let participant = &value["participant"];
        if campaign == hidden.id {
            assert_eq!(value["reporting_mode"], "pseudonymous");
            assert!(value["client"].is_null());
            let rids = hidden.rids.values().map(String::as_str);
            for secret in MARKERS.into_iter().chain(rids).chain(["firefox"]) {
                assert!(!text.contains(secret), "{secret} in {text}");
            }
            if participant["reference"] == active.as_str() {
                credited += 1;
                assert_eq!(participant["name"], "");
                let label = participant["label"].as_str().unwrap();
                assert!(label.ends_with("@pseudonymous.invalid"), "{label}");
            }
        } else {
            assert_eq!(campaign, named.id);
            assert_eq!(value["reporting_mode"], "identified");
            if value["message"] == "Submitted Data" {
                assert_eq!(participant["label"], MARKERS[0]);
                assert_eq!(participant["name"], "Adalind Zebraname");
                assert_eq!(participant["reference"], ada.as_str());
                assert_eq!(value["client"]["browser"], "firefox");
            }
        }
        messages
            .entry(campaign)
            .or_default()
            .push(value["message"].as_str().unwrap().to_owned());
    }
    assert_eq!(
        credited, 5,
        "sent, opened, clicked, submitted and reported by one participant"
    );
    let mut sorted = |id| {
        let mut messages = messages.remove(&id).unwrap();
        messages.sort();
        messages
    };
    assert_eq!(sorted(hidden.id), sorted(named.id));
}

fn change(
    key: &str,
    event: Option<i64>,
    action: Action,
    value: Option<(EventKind, &str)>,
) -> Change {
    Change {
        request_id: format!("side-by-side-request-{key}"),
        event_id: event,
        revision: 0,
        action,
        value: value.map(|(kind, time)| Value {
            time: time.into(),
            kind,
            presence: Presence::default(),
        }),
    }
}

/// Participant histories and corrections work alike in both modes, within one campaign.
async fn corrections(
    db: &Database,
    inspect: &mut Inspector,
    actor: auth::Identity,
    hidden: &Launched,
    named: &Launched,
    active: &ParticipantReference,
    now: i64,
) {
    let campaigns = db.campaigns();
    let person = named.participant("zebra-ada");
    let anonymous = campaigns
        .participant_events(actor, hidden.id, active, None)
        .await
        .unwrap();
    let identified = campaigns
        .participant_events(actor, named.id, &person, None)
        .await
        .unwrap();
    let kinds = |history: &ruphish_application::event_edit::History| {
        history
            .events
            .iter()
            .map(|e| e.record.current.kind.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(kinds(&anonymous), kinds(&identified));
    assert_eq!(anonymous.events.len(), 5);
    assert!(anonymous.next_event.is_none());
    let time = &anonymous.events[0].record.current.time;
    assert!(
        anonymous.events.iter().all(|e| e.record.client.is_none()),
        "client categories stay out of pseudonymous histories"
    );
    assert_eq!(
        identified
            .events
            .iter()
            .filter(|e| e.record.client == Some(FIREFOX))
            .count(),
        2
    );
    let oldest = anonymous.events[3].record.id;
    let older = campaigns
        .participant_events(actor, hidden.id, active, Some(oldest))
        .await
        .unwrap();
    assert_eq!(older.events.len(), 1);

    // Every correction applies, and none of them notifies receivers.
    let clicked = |history: &ruphish_application::event_edit::History| {
        let known = RecordedKind::Known(EventKind::LinkClicked);
        let click = history
            .events
            .iter()
            .find(|e| e.record.current.kind == known);
        click.unwrap().record.id
    };
    for (campaign, participant, click) in [
        (hidden.id, active, clicked(&anonymous)),
        (named.id, &person, clicked(&identified)),
    ] {
        let edited = campaigns
            .change_event(
                actor,
                campaign,
                participant,
                change(
                    "edit",
                    Some(click),
                    Action::Edit,
                    Some((EventKind::EmailOpened, time)),
                ),
                now,
            )
            .await
            .unwrap()
            .event
            .unwrap();
        assert!(edited.edited);
        assert_eq!(edited.client.is_some(), campaign == named.id);
        let added = campaigns
            .change_event(
                actor,
                campaign,
                participant,
                change(
                    "add",
                    None,
                    Action::Add,
                    Some((EventKind::FormSubmitted, time)),
                ),
                now,
            )
            .await
            .unwrap();
        let totals = db
            .reporting()
            .analysis(actor, campaign, filter())
            .await
            .unwrap()
            .totals;
        assert_eq!(totals, [2, 3, 0, 2, 1]);
        let deleted = campaigns
            .change_event(
                actor,
                campaign,
                participant,
                change("delete", Some(added.id), Action::Delete, None),
                now,
            )
            .await
            .unwrap();
        assert!(deleted.event.is_none());
    }
    let pending = "SELECT COUNT(*) FROM ruphish_webhook_jobs WHERE state IN ('queued','retry')";
    assert_eq!(inspect.scalar(pending).await, 0);

    // A reference works only in its own campaign, and an event only for its own participant.
    let unknown = ParticipantReference::parse(&"0".repeat(32)).unwrap();
    for (campaign, participant) in [
        (named.id, active),
        (hidden.id, &person),
        (hidden.id, &unknown),
    ] {
        assert!(matches!(
            campaigns
                .participant_events(actor, campaign, participant, None)
                .await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            campaigns
                .change_event(
                    actor,
                    campaign,
                    participant,
                    change(
                        "foreign",
                        None,
                        Action::Add,
                        Some((EventKind::EmailOpened, time))
                    ),
                    now,
                )
                .await,
            Err(Error::NotFound(_))
        ));
    }
    let bob = named.participant("zebra-bob");
    let report = identified.events[0].record.id;
    assert!(
        campaigns
            .change_event(
                actor,
                named.id,
                &bob,
                change("borrowed", Some(report), Action::Delete, None),
                now,
            )
            .await
            .is_err()
    );
    let intact = campaigns
        .participant_events(actor, named.id, &person, None)
        .await
        .unwrap();
    assert!(intact.events.iter().any(|e| e.record.id == report));
}

/// A participant that cannot be presented is an explicit failure everywhere. Its webhook is not
/// sent under another identity and does not hold up other participants.
async fn corrupt(
    db: &Database,
    inspect: &mut Inspector,
    receiver: &Receiver,
    hidden: &Launched,
    active: &ParticipantReference,
    now: i64,
) {
    inspect
        .execute(&format!(
            "UPDATE ruphish_participants SET reference='{}' WHERE campaign_id={} AND reference='{}'",
            "Z".repeat(32),
            hidden.id,
            active.as_str()
        ))
        .await;
    for (name, at) in [("ada", now), ("bob", now + 1)] {
        db.interactions()
            .interact(
                ORIGIN,
                &hidden.rids[name],
                interactions::Action::View { client: FIREFOX },
                at,
            )
            .await
            .unwrap();
    }
    let bodies = deliver(db, inspect, receiver).await;
    assert_eq!(bodies.len(), 1, "only the presentable participant is sent");
    let body: serde_json::Value = serde_json::from_slice(bodies.values().next().unwrap()).unwrap();
    assert_eq!(body["message"], "Clicked Link");
    assert_ne!(body["participant"]["reference"], active.as_str());
    let refused = "SELECT COUNT(*) FROM ruphish_webhook_jobs WHERE state='failed' AND code='webhook_reporting_identity_invalid'";
    assert_eq!(inspect.scalar(refused).await, 1);
    let actor = db.accounts().by_name("admin").await.unwrap().identity;
    assert!(matches!(
        db.campaigns().get(actor, hidden.id).await,
        Err(Error::Internal)
    ));
}
