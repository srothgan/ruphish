//! Planned completion in the running server: clicks, email and restarts.
use super::*;

fn now() -> i64 {
    ruphish_application::datetime::now().as_second()
}
/// A deadline far enough away that no test run can reach it.
const DISTANT: i64 = 4_102_444_800;

/// Stands in for time passing: the stored deadline is reached whatever the speed of the machine.
fn reach_deadline(directory: &Path, id: &Value, deadline: i64) {
    sql(
        directory,
        &format!("UPDATE campaigns SET complete_by={deadline} WHERE id={id}"),
    );
}
fn context(base: &str, id: &Value) -> Value {
    read(base, &format!("/api/campaigns/{id}/context"))
}
fn plan(base: &str, id: &Value, deadline: i64) {
    let time = ruphish_application::datetime::from_seconds(deadline).unwrap();
    client()
        .put(format!("{base}/api/campaigns/{id}/completion-deadline"))
        .bearer_auth("synthetic-bootstrap-token")
        .header("if-match", format!("\"{}\"", context(base, id)["revision"]))
        .json(&json!({"complete_by_date":ruphish_application::datetime::utc(time)}))
        .send()
        .unwrap()
        .error_for_status()
        .unwrap();
}
/// Opens a recipient's campaign link as their browser would through the reverse proxy.
fn click(public: &str, origin: &str, rid: &str) -> u16 {
    client()
        .get(format!("http://{public}/?rid={rid}"))
        .header("x-forwarded-host", origin.strip_prefix("https://").unwrap())
        .header("x-forwarded-proto", "https")
        .send()
        .unwrap()
        .status()
        .as_u16()
}

#[test]
fn a_running_campaign_ends_at_its_deadline_and_keeps_its_results() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &[]);
    let public = process.ready()["phish"].as_str().unwrap().to_owned();
    let training = origin(&base, "training.example.test");
    // A spare connection, so an email sent after completion would be received.
    let smtp = probe_many(3);
    let mut body = resources(&base, &smtp.address);
    let group = post(
        &base,
        "/api/groups/",
        &json!({"name":"Two","targets":[{"email":"first@example.test"},{"email":"second@example.test"}]}),
    );
    body["selection"]["groups"] = json!([{"id":group["id"]}]);
    let campaign = post(&base, "/api/campaigns/", &body);
    let id = &campaign["id"];
    let number = id.as_i64().unwrap();
    // One email is accepted; the other must wait for a retry.
    smtp.received.recv().unwrap();
    smtp.reply.send(Some("250 Accepted\r\n")).unwrap();
    wait_state(&base, number, "accepted");
    smtp.received.recv().unwrap();
    smtp.reply.send(Some("451 Try later\r\n")).unwrap();
    wait_state(&base, number, "retry");
    let rid = tracking_id(directory.path(), &campaign);
    assert_eq!(click(&public, &training, &rid), 200);

    plan(&base, id, DISTANT);
    assert_eq!(click(&public, &training, &rid), 200, "still running");
    let before = read(&base, &format!("/api/campaigns/{id}"));
    assert_eq!(before["status"], "In progress");
    assert_eq!(context(&base, id)["completed_date"], Value::Null);

    let deadline = now();
    reach_deadline(directory.path(), id, deadline);
    while context(&base, id)["status"] != "Completed" {
        std::thread::sleep(Duration::from_millis(20));
    }

    let after = read(&base, &format!("/api/campaigns/{id}"));
    let completed = after["completed_date"].as_str().unwrap();
    let completed = ruphish_application::datetime::parse_stored(completed)
        .unwrap()
        .as_second();
    assert!(completed >= deadline, "{completed} before {deadline}");
    assert_eq!(
        context(&base, id)["completed_date"],
        after["completed_date"]
    );
    assert_eq!(click(&public, &training, &rid), 404);
    assert_eq!(
        read(&base, &format!("/api/campaigns/{id}"))["timeline"],
        before["timeline"],
        "earlier results stay and nothing is added"
    );
    assert_eq!(
        read(&base, &format!("/api/campaigns/{id}/delivery"))["counts"],
        json!({"accepted":1,"cancelled":1})
    );
    assert!(smtp.received.try_recv().is_err());
    process.stop();
}

/// The public server alone, without the mailer, applies deadlines that passed while it was down.
#[test]
fn overdue_campaigns_are_completed_before_a_restarted_server_answers_a_click() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    let public = process.ready()["phish"].as_str().unwrap().to_owned();
    let training = origin(&base, "training.example.test");
    let body = resources(&base, "127.0.0.1:9");
    let campaigns: Vec<Value> = (0..3)
        .map(|_| post(&base, "/api/campaigns/", &body))
        .collect();
    let rids: Vec<String> = campaigns
        .iter()
        .map(|campaign| tracking_id(directory.path(), campaign))
        .collect();
    for rid in &rids {
        assert_eq!(click(&public, &training, rid), 200);
    }
    for campaign in &campaigns[..2] {
        plan(&base, &campaign["id"], DISTANT);
    }
    process.stop();
    let stored = || {
        use sqlx::Row;
        database(directory.path(), "SELECT status FROM campaigns ORDER BY id")
            .iter()
            .map(|row| row.get::<String, _>("status"))
            .collect::<Vec<_>>()
    };
    assert!(!stored().contains(&"Completed".into()));
    for campaign in &campaigns[..2] {
        reach_deadline(directory.path(), &campaign["id"], now() - 60);
    }

    let mut process = Process::with_options(&directory, "phish", None, None, &["--disable-mailer"]);
    let public = process.ready()["phish"].as_str().unwrap().to_owned();
    let statuses: Vec<u16> = rids
        .iter()
        .map(|rid| click(&public, &training, rid))
        .collect();
    assert_eq!(statuses, [404, 404, 200]);
    assert_eq!(stored()[..2], ["Completed", "Completed"]);
    assert_ne!(stored()[2], "Completed", "a campaign without a deadline");
    let output = process.wait_output("listeners_ready");
    let (startup, _) = output.split_once("listeners_ready").unwrap();
    assert_eq!(startup.matches("campaign_completed_at_deadline").count(), 2);
    process.stop();
}
