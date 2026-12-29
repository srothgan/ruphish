//! Pseudonymous campaigns report the same observations as identified ones, by pseudonym only.
//! The audience carries distinctive identity markers; no report path may return or select by them.
use super::query_work::Inspector;
use super::*;
use ruphish_application::attribution::Saved;
use ruphish_domain::campaign::{DeliveryFailure, DeliveryState, FailureKind, Stage};
use ruphish_domain::events::client_info::{Browser, Device, Info, OperatingSystem};
use ruphish_domain::reporting::{Mode, ParticipantView, RecipientSort, SortDirection};
use std::collections::BTreeMap;

pub(super) const ORIGIN: &str = "https://training.example.test";
/// Client categories recorded with every view and submission.
pub(super) const FIREFOX: Info = Info {
    browser: Browser::Firefox,
    os: OperatingSystem::Linux,
    device: Device::Desktop,
};
/// Identity markers that must never appear in, or select, pseudonymous reports.
pub(super) const MARKERS: [&str; 4] = [
    "zebra-ada@identity-marker.test",
    "Zebraname",
    "Adalind",
    "Marker-Position",
];

fn people() -> Vec<Recipient> {
    ["ada", "bob", "cyd"]
        .into_iter()
        .map(|name| Recipient {
            email: format!("zebra-{name}@identity-marker.test"),
            first_name: if name == "ada" {
                "Adalind".into()
            } else {
                name.into()
            },
            last_name: "Zebraname".into(),
            position: "Marker-Position".into(),
        })
        .collect()
}

pub(super) fn filter() -> reporting::Filter {
    reporting::Filter {
        limit: 50,
        ..Default::default()
    }
}

/// Saves the marked audience as a group.
pub(super) async fn audience(db: &Database, actor: auth::Identity, name: &str) -> Saved<Resource> {
    db.resources()
        .save(actor, resource(name, Content::Group(people())), None, None)
        .await
        .unwrap()
}
pub(super) fn selection(group: &Resource) -> campaign::Selection {
    campaign::Selection {
        id: group.id,
        revision: Some(group.revision.to_string()),
    }
}

/// Runs one campaign: two deliveries are accepted and cyd's fails permanently, ada records every
/// observation with repeated submissions, and bob one open. Returns the public tracking
/// identifiers, which only the sent messages reveal.
pub(super) async fn journey(db: &Database, campaign: i64, now: i64) -> BTreeMap<String, String> {
    let campaigns = db.campaigns();
    let mut rids = BTreeMap::new();
    for _ in 0..3 {
        let claim = campaigns.claim(now, &[]).await.unwrap().unwrap();
        assert_eq!(claim.campaign_id, campaign);
        assert!(campaigns.arm(&claim, now).await.unwrap());
        let name = claim.message.recipient.email.clone();
        let name = name.strip_prefix("zebra-").unwrap();
        let name = name.strip_suffix("@identity-marker.test").unwrap();
        let outcome = if name == "cyd" {
            Err(DeliveryFailure::new(
                FailureKind::Permanent,
                Stage::Envelope,
                Some(550),
            ))
        } else {
            Ok(())
        };
        campaigns.finish(&claim, outcome, now).await.unwrap();
        rids.insert(name.to_owned(), claim.message.rid);
    }
    let (ada, bob) = (rids["ada"].as_str(), rids["bob"].as_str());
    let submission = || interactions::Action::Submit {
        client: FIREFOX,
        event_id: "a".repeat(32),
        password_present: true,
    };
    for (rid, action, at) in [
        (ada, interactions::Action::Open, now + 10),
        (
            ada,
            interactions::Action::View { client: FIREFOX },
            now + 20,
        ),
        (ada, submission(), now + 30),
        (ada, submission(), now + 31),
        (ada, interactions::Action::Report, now + 40),
        (bob, interactions::Action::Open, now + 50),
    ] {
        db.interactions()
            .interact(ORIGIN, rid, action, at)
            .await
            .unwrap();
    }
    rids
}
/// A CSV download as parsed rows, header first.
async fn csv_rows(
    db: &Database,
    actor: auth::Identity,
    campaign: i64,
    filter: reporting::Filter,
    scope: &str,
) -> Vec<Vec<String>> {
    let download = db
        .reporting()
        .export(actor, campaign, filter, "csv", scope)
        .await
        .unwrap();
    csv::ReaderBuilder::new()
        .has_headers(false)
        .from_reader(download.bytes.as_slice())
        .records()
        .map(|row| row.unwrap().iter().map(str::to_owned).collect())
        .collect()
}

/// Every part of a complete Excel download, by its path in the archive.
async fn workbook(
    db: &Database,
    actor: auth::Identity,
    campaign: i64,
    filter: reporting::Filter,
) -> std::collections::BTreeMap<String, String> {
    let download = db
        .reporting()
        .export(actor, campaign, filter, "xlsx", "all")
        .await
        .unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(download.bytes)).unwrap();
    let mut parts = std::collections::BTreeMap::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut content = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut content).unwrap();
        parts.insert(name, String::from_utf8(content).unwrap());
    }
    parts
}

/// Downloads of the campaign that ran `journey` carry its whole report by pseudonym only.
async fn exports(
    db: &Database,
    actor: auth::Identity,
    (id, rids): (i64, &BTreeMap<String, String>),
    active: &ParticipantView,
    references: &[reporting::ParticipantReference],
) {
    let reference = active.reference.clone().unwrap();
    let assert_anonymous = |case: &str, content: &str| {
        for marker in MARKERS
            .into_iter()
            .chain(["identity-marker.test", "firefox", "Firefox"])
            .chain(rids.values().map(String::as_str))
        {
            assert!(!content.contains(marker), "{marker} in {case}: {content}");
        }
    };

    // One row per participant with its delivery state and counts.
    let rows = csv_rows(db, actor, id, filter(), "recipients").await;
    assert_anonymous("participants", &format!("{rows:?}"));
    assert_eq!(
        rows[0],
        [
            "Participant",
            "Participant reference",
            "Name",
            "Position",
            "Delivery",
            "Accepted events",
            "Open events",
            "Click events",
            "Submission events",
            "Report events",
            "Send Date (UTC)",
            "Modified Date (UTC)",
        ]
    );
    assert_eq!(
        rows[1..].iter().map(|row| &row[0]).collect::<Vec<_>>(),
        [
            "participant-1@pseudonymous.invalid",
            "participant-2@pseudonymous.invalid",
            "participant-3@pseudonymous.invalid"
        ]
    );
    let row = rows.iter().find(|row| row[1] == reference.as_str());
    let row = row.expect("the participant with every observation");
    assert_eq!(row[0], active.label);
    assert_eq!(row[2..10], ["", "", "accepted", "1", "1", "1", "1", "1"]);
    assert!(row[10].ends_with('Z') && row[11].ends_with('Z'));
    assert_eq!(rows.iter().filter(|row| row[4] == "failed").count(), 1);
    let reversed = reporting::Filter {
        order: SortDirection::Desc,
        // Downloads hold every matching row, not the requested page.
        limit: 1,
        ..filter()
    };
    let reversed = csv_rows(db, actor, id, reversed, "recipients").await;
    assert_eq!(reversed.len(), 4);
    assert_eq!(reversed[1], rows[3]);

    // One row per event, including delivery events, each naming its participant.
    let rows = csv_rows(db, actor, id, filter(), "events").await;
    assert_anonymous("events", &format!("{rows:?}"));
    assert_eq!(
        rows[0],
        [
            "Event ID",
            "Participant",
            "Participant reference",
            "Time (UTC)",
            "Event",
            "Source",
            "Password present",
            "Edited",
            "Browser",
            "Operating system",
            "Device",
        ]
    );
    let kinds = |rows: &[Vec<String>], kind: &str| rows.iter().filter(|row| row[4] == kind).count();
    for (kind, count) in [
        ("Email Sent", 2),
        ("Email Opened", 2),
        ("Clicked Link", 1),
        ("Submitted Data", 1),
        ("Email Reported", 1),
    ] {
        assert_eq!(kinds(&rows, kind), count, "{kind}");
    }
    assert!(
        rows.iter()
            .any(|row| row[1].is_empty() && row[2].is_empty()),
        "campaign-wide events name no participant"
    );
    assert!(
        rows[1..].iter().all(|row| row[8..] == ["", "", ""]),
        "client categories stay out of pseudonymous exports"
    );

    // One participant's history, and a selection of several.
    let history = reporting::Filter {
        participant: Some(reference.clone()),
        ..filter()
    };
    let history = csv_rows(db, actor, id, history, "events").await;
    assert_eq!(history.len(), 6, "a header and five observations");
    assert!(
        history[1..]
            .iter()
            .all(|row| row[1] == active.label && row[2] == reference.as_str())
    );
    let several = reporting::Filter {
        participants: references[..2].to_vec(),
        ..filter()
    };
    let several_rows = csv_rows(db, actor, id, several.clone(), "recipients").await;
    assert_eq!(several_rows.len(), 3);

    // The workbook holds the same data; its other parts and metadata reveal nothing either.
    let parts = workbook(db, actor, id, several).await;
    for (name, content) in &parts {
        assert_anonymous(name, content);
        assert!(!content.contains("<t>Email</t>") && !content.contains("Recipient"));
    }
    for sheet in ["Summary", "Participants", "Events"] {
        assert!(parts["xl/workbook.xml"].contains(&format!("name=\"{sheet}\"")));
    }
    assert!(parts["xl/worksheets/sheet1.xml"].contains(&format!(
        "<t>{},{}</t>",
        references[0].as_str(),
        references[1].as_str()
    )));
    for sheet in ["sheet2", "sheet3"] {
        let content = &parts[&format!("xl/worksheets/{sheet}.xml")];
        assert!(content.contains(references[0].as_str()), "{sheet}");
        assert!(!content.contains(references[2].as_str()), "{sheet}");
    }
    let formula = reporting::Filter {
        search: "=1+1".into(),
        ..filter()
    };
    let parts = workbook(db, actor, id, formula).await;
    assert!(parts["xl/worksheets/sheet1.xml"].contains("<t>=1+1</t>"));
    assert!(parts.values().all(|content| !content.contains("<f>")));

    // Adversarial: identity neither finds nor selects rows to download.
    for marker in MARKERS {
        let probe = reporting::Filter {
            search: marker.into(),
            ..filter()
        };
        for scope in ["recipients", "events"] {
            let rows = csv_rows(db, actor, id, probe.clone(), scope).await;
            assert_eq!(rows.len(), 1, "{marker} in {scope}");
        }
    }
}

pub(super) async fn exercise(
    db: &Database,
    inspect: &mut Inspector,
    actor: auth::Identity,
    mut input: campaign::Create,
    now: i64,
) {
    let group = audience(db, actor, "Pseudonymous markers").await;
    input.groups = vec![selection(&group)];
    input.idempotency = None;
    input.reporting = Mode::Pseudonymous;
    input.name = "Pseudonymous reporting".into();
    let campaigns = db.campaigns();
    let created = campaigns.create(actor, input.clone(), now).await.unwrap();
    let rids = journey(db, created.id, now).await;

    let reports = db.reporting();
    let analysis = reports.analysis(actor, created.id, filter()).await.unwrap();
    // Happy path: the same metrics as an identified campaign.
    assert_eq!(analysis.audience, 3);
    assert_eq!(analysis.recipient_total, 3);
    assert_eq!(
        analysis.totals,
        [2, 2, 1, 1, 1],
        "repeated submission counts once"
    );
    assert_eq!(analysis.unique, [2, 2, 1, 1, 1]);
    assert_eq!(analysis.progression, [2, 2, 1, 1, 1]);
    assert!(analysis.first_observed.iter().all(Option::is_some));
    let reporting::Analysis {
        participants,
        events,
        ..
    } = analysis;
    let labels = |rows: &[reporting::Recipient]| {
        rows.iter()
            .map(|row| row.participant.label.clone())
            .collect::<Vec<_>>()
    };
    let numbered = [1, 2, 3].map(|n| format!("participant-{n}@pseudonymous.invalid"));
    assert_eq!(labels(&participants), numbered);
    for row in &participants {
        assert_eq!(
            (row.participant.name.as_str(), row.position.as_str()),
            ("", "")
        );
        assert!(row.modified_date.is_some());
    }
    assert!(events.iter().all(|e| e.client.is_none()));
    let mut references: Vec<_> = participants
        .iter()
        .map(|p| p.participant.reference.clone().unwrap())
        .collect();
    references.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    references.dedup();
    assert_eq!(references.len(), 3);
    assert_eq!(
        participants
            .iter()
            .filter(|p| p.delivery == DeliveryState::Accepted)
            .count(),
        2
    );
    assert_eq!(
        participants
            .iter()
            .filter(|p| p.delivery == DeliveryState::Failed)
            .count(),
        1,
        "delivery state stays in pseudonymous results"
    );
    let active = participants
        .iter()
        .find(|p| p.counts == [1, 1, 1, 1, 1])
        .expect("the participant with every observation")
        .participant
        .clone();
    let reference = active.reference.clone().unwrap();
    assert!(
        events
            .iter()
            .filter(|e| e.participant.as_ref() == Some(&active))
            .count()
            >= 5,
        "the participant's history keeps sent, opened, clicked, submitted and reported events"
    );
    assert!(
        events
            .iter()
            .filter(|e| e.participant.is_some())
            .all(|e| participants
                .iter()
                .any(|p| Some(&p.participant) == e.participant.as_ref())),
        "every participant event names a reported participant"
    );

    // Selecting by pseudonym returns that participant's history only.
    let selected = reports
        .analysis(
            actor,
            created.id,
            reporting::Filter {
                participant: Some(reference.clone()),
                ..filter()
            },
        )
        .await
        .unwrap();
    assert_eq!(selected.recipient_total, 1);
    assert_eq!(selected.participants[0].participant, active);
    assert!(
        selected
            .events
            .iter()
            .all(|e| e.participant.as_ref() == Some(&active))
    );
    let multiple = reports
        .analysis(
            actor,
            created.id,
            reporting::Filter {
                participants: references[..2].to_vec(),
                ..filter()
            },
        )
        .await
        .unwrap();
    assert_eq!(multiple.recipient_total, 2);

    // Search matches the label and the reference, never the identity behind them.
    for term in [
        active.label.replace("participant", "Participant"),
        reference.as_str().to_uppercase(),
    ] {
        let found = reports
            .analysis(
                actor,
                created.id,
                reporting::Filter {
                    search: term.clone(),
                    ..filter()
                },
            )
            .await
            .unwrap();
        assert_eq!(found.participants.len(), 1, "{term}");
        assert_eq!(found.participants[0].participant, active);
    }
    for marker in MARKERS {
        let probe = reports
            .analysis(
                actor,
                created.id,
                reporting::Filter {
                    search: marker.into(),
                    ..filter()
                },
            )
            .await
            .unwrap();
        assert_eq!(
            (probe.recipient_total, probe.event_total),
            (0, 0),
            "identity is not a query oracle: {marker}"
        );
    }

    // The default order is the participant number; the column orders both ways.
    // The name column orders too, and says nothing about anyone.
    for (sort, order, expected) in [
        (RecipientSort::Participant, SortDirection::Asc, &numbered),
        (RecipientSort::Name, SortDirection::Asc, &numbered),
        (RecipientSort::Name, SortDirection::Desc, &numbered),
    ] {
        let probe = reporting::Filter {
            sort,
            order,
            ..filter()
        };
        let sorted = reports.analysis(actor, created.id, probe).await.unwrap();
        assert_eq!(&labels(&sorted.participants)[..], expected);
    }
    let reversed = reporting::Filter {
        order: SortDirection::Desc,
        ..filter()
    };
    let reversed = reports.analysis(actor, created.id, reversed).await.unwrap();
    assert!(
        labels(&reversed.participants)
            .iter()
            .eq(numbered.iter().rev())
    );

    // A well-formed reference that is not this campaign's selects nothing.
    let foreign = reporting::ParticipantReference::parse(&"0".repeat(32)).unwrap();
    assert!(matches!(
        reports
            .analysis(
                actor,
                created.id,
                reporting::Filter {
                    participant: Some(foreign),
                    ..filter()
                },
            )
            .await,
        Err(Error::NotFound(_))
    ));
    exports(db, actor, (created.id, &rids), &active, &references).await;

    // Each campaign allocates fresh references; another campaign's reference selects nothing.
    input.name = "Pseudonymous reporting again".into();
    let again = campaigns.create(actor, input.clone(), now).await.unwrap();
    let fresh = reports.analysis(actor, again.id, filter()).await.unwrap();
    let fresh: Vec<_> = fresh
        .participants
        .iter()
        .map(|p| p.participant.reference.clone().unwrap())
        .collect();
    assert!(
        fresh
            .iter()
            .all(|reference| !references.contains(reference))
    );
    assert!(matches!(
        reports
            .analysis(
                actor,
                again.id,
                reporting::Filter {
                    participant: Some(reference.clone()),
                    ..filter()
                },
            )
            .await,
        Err(Error::NotFound(_))
    ));
    // References are stable across reads.
    let reread = reports.analysis(actor, created.id, filter()).await.unwrap();
    assert!(reread.participants.iter().any(|p| p.participant == active));

    // An identified campaign with the same audience shows it in the same shape.
    input.name = "Identified reporting".into();
    input.reporting = Mode::Identified;
    let identified = campaigns.create(actor, input, now).await.unwrap();
    let foreign = reporting::Filter {
        participant: Some(reference.clone()),
        ..filter()
    };
    assert!(matches!(
        reports.analysis(actor, identified.id, foreign).await,
        Err(Error::NotFound(_))
    ));
    let named = reports
        .analysis(actor, identified.id, filter())
        .await
        .unwrap();
    let ada = &named.participants[0];
    assert_eq!(ada.participant.label, MARKERS[0]);
    assert_eq!(ada.participant.name, "Adalind Zebraname");
    assert_eq!(ada.position, "Marker-Position");
    let named = csv_rows(db, actor, identified.id, filter(), "recipients").await;
    assert_eq!(
        [&named[1][0], &named[1][2], &named[1][3]],
        [MARKERS[0], "Adalind Zebraname", "Marker-Position"]
    );

    // A reference that reads as a number stays the exact text it is.
    let digits = "1".repeat(32);
    let rename = |to: &str, from: &str| {
        format!(
            "UPDATE ruphish_participants SET reference='{to}' WHERE campaign_id={} AND reference='{from}'",
            again.id
        )
    };
    inspect.execute(&rename(&digits, fresh[0].as_str())).await;
    let sheets = workbook(db, actor, again.id, filter()).await;
    assert!(
        sheets["xl/worksheets/sheet2.xml"].contains(&format!("<t>{digits}</t>")),
        "a numeric reference must not lose digits in a number cell"
    );

    // A corrupt stored reference fails explicitly instead of falling back to identity.
    inspect.execute(&rename(&"Z".repeat(32), &digits)).await;
    assert!(matches!(
        reports.analysis(actor, again.id, filter()).await,
        Err(Error::Internal)
    ));
    for (format, scope) in [("csv", "recipients"), ("xlsx", "all")] {
        assert!(
            matches!(
                reports
                    .export(actor, again.id, filter(), format, scope)
                    .await,
                Err(Error::Internal)
            ),
            "{format} {scope}"
        );
    }

    // The input bound applies to pseudonymous snapshots as well.
    if matches!(inspect, Inspector::Sqlite(_)) {
        inspect
            .execute(&format!(
                "UPDATE events SET metadata=json_object('padding',printf('%.*c',{},'x')) WHERE id=(SELECT min(id) FROM events WHERE campaign_id={})",
                33 * 1024 * 1024,
                created.id
            ))
            .await;
        assert!(matches!(
            reports
                .export(actor, created.id, filter(), "csv", "events")
                .await,
            Err(Error::Invalid(message)) if message.contains("32 MiB")
        ));
    }

    for id in [created.id, again.id, identified.id] {
        campaigns.delete(actor, id).await.unwrap();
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
}
