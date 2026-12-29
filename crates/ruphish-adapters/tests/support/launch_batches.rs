//! Launches whose audience needs several inserts keep every recipient, order and send time.
use super::query_work::Inspector;
use super::*;
use ruphish_domain::reporting::Mode;

/// More than two full batches of rows.
const RECIPIENTS: i64 = 2500;

fn address(index: i64) -> String {
    format!("batch-{index:04}@example.test")
}

/// Fails every write of `email` to `table`, after the rows before it were written.
pub(super) async fn reject(inspect: &mut Inspector, table: &str, email: &str) {
    let statements = match inspect {
        Inspector::Sqlite(_) => vec![format!("CREATE TRIGGER reject_last BEFORE INSERT ON {table} WHEN NEW.email='{email}' BEGIN SELECT RAISE(ABORT,'injected write failure'); END")],
        Inspector::Mysql(_) => vec![format!("CREATE TRIGGER reject_last BEFORE INSERT ON {table} FOR EACH ROW BEGIN IF NEW.email='{email}' THEN SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT='injected write failure'; END IF; END")],
        Inspector::Postgres(_) => vec![
            "CREATE FUNCTION reject_last() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'injected write failure'; END $$".into(),
            format!("CREATE TRIGGER reject_last BEFORE INSERT ON {table} FOR EACH ROW WHEN (NEW.email='{email}') EXECUTE FUNCTION reject_last()"),
        ],
    };
    for statement in statements {
        inspect.execute(&statement).await;
    }
}
pub(super) async fn accept(inspect: &mut Inspector, table: &str) {
    let statements = match inspect {
        Inspector::Postgres(_) => vec![
            format!("DROP TRIGGER reject_last ON {table}"),
            "DROP FUNCTION reject_last()".into(),
        ],
        _ => vec!["DROP TRIGGER reject_last".into()],
    };
    for statement in statements {
        inspect.execute(&statement).await;
    }
}

pub(super) async fn exercise(
    db: &Database,
    inspect: &mut Inspector,
    actor: auth::Identity,
    mut input: campaign::Create,
    now: i64,
) {
    let member = Recipient {
        email: address(0),
        ..Recipient::default()
    };
    let group = db
        .resources()
        .save(
            actor,
            resource("Batched launch", Content::Group(vec![member])),
            None,
            None,
        )
        .await
        .unwrap();
    let members: Vec<_> = (1..RECIPIENTS)
        .map(|index| format!("('{}','','','')", address(index)))
        .collect();
    inspect
        .execute(&format!(
            "INSERT INTO targets(email,first_name,last_name,position) VALUES {}",
            members.join(",")
        ))
        .await;
    inspect
        .execute(&format!(
            "INSERT INTO group_targets(group_id,target_id) SELECT {},id FROM targets WHERE email LIKE 'batch-%' AND email<>'{}' ORDER BY id",
            group.id,
            address(0)
        ))
        .await;
    input.groups = vec![campaign::Selection {
        id: group.id,
        revision: None,
    }];
    // One recipient a minute, all in the future: other scenarios never claim them.
    let launch = now + 10_000;
    input.schedule.launch = Some(launch);
    input.schedule.send_by = Some(launch + RECIPIENTS * 60);
    let campaigns = db.campaigns();
    let expected: Vec<String> = (0..RECIPIENTS).map(address).collect();

    let tables = [
        "campaigns",
        "results",
        "ruphish_delivery",
        "ruphish_participants",
        "ruphish_participant_recipients",
        "ruphish_campaign_creation",
    ];
    let mut before = Vec::new();
    for table in tables {
        before.push(
            inspect
                .scalar(&format!("SELECT COUNT(*) FROM {table}"))
                .await,
        );
    }
    reject(inspect, "results", &address(RECIPIENTS - 1)).await;
    input.idempotency = Some(("batched-Identified".into(), "digest".into()));
    assert!(campaigns.create(actor, input.clone(), now).await.is_err());
    accept(inspect, "results").await;
    for (table, count) in tables.into_iter().zip(before) {
        assert_eq!(
            inspect
                .scalar(&format!("SELECT COUNT(*) FROM {table}"))
                .await,
            count,
            "{table} keeps nothing of a launch that failed in its last batch"
        );
    }

    for mode in [Mode::Identified, Mode::Pseudonymous] {
        input.reporting = mode;
        input.idempotency = Some((format!("batched-{mode:?}"), "digest".into()));
        let created = campaigns.create(actor, input.clone(), now).await.unwrap();
        let id = created.id;
        assert_eq!(created.participants.len() as i64, RECIPIENTS);
        let again = campaigns.create(actor, input.clone(), now).await.unwrap();
        assert_eq!(again.id, id, "a retried launch creates nothing");

        // Equal send times are claimed in stored order, so it must be the sending order.
        let mut stored = inspect
            .texts(&format!(
                "SELECT email FROM results WHERE campaign_id={id} ORDER BY id"
            ))
            .await;
        assert_eq!(
            stored == expected,
            mode == Mode::Identified,
            "only a pseudonymous campaign changes the order of its groups"
        );
        stored.sort_unstable();
        assert_eq!(stored, expected);
        let due = format!(
            "SELECT COUNT(*) FROM results r JOIN ruphish_delivery d ON d.result_id=r.id WHERE r.campaign_id={id} AND d.campaign_id={id} AND d.state='ready' AND d.due={launch}+60*(SELECT COUNT(*) FROM results earlier WHERE earlier.campaign_id={id} AND earlier.id<r.id)"
        );
        assert_eq!(inspect.scalar(&due).await, RECIPIENTS);
        assert_eq!(
            inspect
                .scalar(&format!(
                    "SELECT COUNT(DISTINCT r_id) FROM results WHERE campaign_id={id}"
                ))
                .await,
            RECIPIENTS
        );
        // Everyone has one participant, stored in an order that does not reveal the audience's.
        let linked = "ruphish_participants p JOIN ruphish_participant_recipients l ON l.participant_id=p.id JOIN results r ON r.id=l.result_id";
        assert_eq!(
            inspect
                .scalar(&format!(
                    "SELECT COUNT(DISTINCT r.id) FROM {linked} WHERE p.campaign_id={id} AND r.campaign_id={id}"
                ))
                .await,
            RECIPIENTS
        );
        let by_participant = inspect
            .texts(&format!(
                "SELECT r.email FROM {linked} WHERE p.campaign_id={id} ORDER BY p.id"
            ))
            .await;
        let by_recipient = inspect
            .texts(&format!(
                "SELECT email FROM results WHERE campaign_id={id} ORDER BY id"
            ))
            .await;
        assert_ne!(by_participant, by_recipient);
        campaigns.delete(actor, id).await.unwrap();
    }
}
