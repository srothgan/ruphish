//! Saved-draft behavior through the real executable, with independent SQLite inspection.
use super::*;

fn request(base: &str, method: &str, path: &str, body: &Value) -> reqwest::blocking::Response {
    client()
        .request(method.parse().unwrap(), format!("{base}{path}"))
        .bearer_auth("synthetic-bootstrap-token")
        .json(body)
        .send()
        .unwrap()
}
fn create_request(
    base: &str,
    key: &str,
    configuration: &Value,
    step: i64,
) -> reqwest::blocking::Response {
    client()
        .post(format!("{base}/api/campaign-drafts"))
        .bearer_auth("synthetic-bootstrap-token")
        .header("Idempotency-Key", key)
        .json(&json!({"configuration":configuration,"step":step}))
        .send()
        .unwrap()
}
fn create(base: &str, key: &str, configuration: &Value, step: i64) -> Value {
    let response = create_request(base, key, configuration, step);
    assert_eq!(response.status(), 201);
    let value: Value = response.json().unwrap();
    assert!(value["id"].as_i64().unwrap() > 0);
    let confirmed: ruphish_contracts::campaign::reads::Draft =
        serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(confirmed).unwrap(), value);
    value
}
fn save(base: &str, path: &str, revision: Value, configuration: &Value, step: i64) -> Value {
    let value: Value = request(
        base,
        "PUT",
        path,
        &json!({"revision":revision,"configuration":configuration,"step":step}),
    )
    .error_for_status()
    .unwrap()
    .json()
    .unwrap();
    let confirmed: ruphish_contracts::campaign::reads::Draft =
        serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(confirmed).unwrap(), value);
    value
}
fn counts(directory: &Path) -> Vec<i64> {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let pool = sqlx::SqlitePool::connect(&format!(
            "sqlite:{}",
            directory.join("installation.sqlite3").display()
        ))
        .await
        .unwrap();
        let mut result = Vec::new();
        for query in [
            "SELECT count(*) FROM campaigns",
            "SELECT count(*) FROM results",
            "SELECT count(*) FROM events",
            "SELECT count(*) FROM ruphish_delivery",
            "SELECT count(*) FROM email_requests",
            "SELECT count(*) FROM ruphish_webhook_jobs",
        ] {
            result.push(sqlx::query_scalar(query).fetch_one(&pool).await.unwrap());
        }
        pool.close().await;
        result
    })
}
fn configuration_for(base: &str) -> Value {
    let legacy = resources(base, "127.0.0.1:9");
    let review = post(base, "/api/campaigns/prepare", &legacy);
    let reference = |key: &str| json!({"id":review["selection"][key]["id"]});
    json!({"name":"Saved training","url":legacy["url"],"selection":{"groups":review["selection"]["groups"].as_array().unwrap().iter().map(|g|json!({"id":g["id"]})).collect::<Vec<_>>(),"template":reference("template"),"page":reference("page"),"smtp":reference("smtp")},"policy":review["policy"]})
}
fn launch_body(base: &str, configuration: &Value, revision: &Value) -> Value {
    let review = post(base, "/api/campaigns/prepare", configuration);
    let mut campaign = configuration.clone();
    campaign["selection"] = reviewed_selection(&review);
    campaign["policy"] = review["policy"].clone();
    json!({"revision":revision,"campaign":campaign})
}

#[test]
fn conflicting_schedule_forms_reject_every_command_without_effects_then_draft_launch_recovers() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    let key = "conflicting-schedule-01";
    let mut config = configuration_for(&base);
    config["launch_local"] = json!({"local":"2030-01-01T10:00","time_zone":"UTC"});
    config["send_by_local"] = json!({"local":"2030-01-01T11:00","time_zone":"UTC"});
    let saved = create(&base, key, &config, 3);
    let path = &format!("/api/campaign-drafts/{}", saved["id"]);
    let launch_path = format!("{path}/launch");
    let mut body = launch_body(&base, &config, &saved["revision"]);
    let before = counts(directory.path());
    for (absolute, local, times) in [
        (
            "launch_date",
            "launch_local",
            ["2030-01-01T10:00:00Z", "2030-01-01T09:00:00Z"],
        ),
        (
            "send_by_date",
            "send_by_local",
            ["2030-01-01T11:00:00Z", "2030-01-01T12:00:00Z"],
        ),
    ] {
        for time in times {
            let mut conflict = body["campaign"].clone();
            conflict[absolute] = json!(time);
            for endpoint in [
                "/api/campaigns/prepare",
                "/api/campaign-drafts/prepare",
                "/api/campaigns/",
                "/api/campaigns/test",
                &launch_path,
            ] {
                let input = match endpoint {
                    "/api/campaigns/test" => {
                        json!({"campaign":conflict,"email":"admin@example.test"})
                    }
                    p if p == launch_path => {
                        json!({"campaign":conflict,"revision":saved["revision"]})
                    }
                    _ => conflict.clone(),
                };
                let response = request(&base, "POST", endpoint, &input);
                assert_eq!(response.status(), 400, "{endpoint}: {absolute} {time}");
                let error: Value = response.json().unwrap();
                let issues = error["validation"]["issues"].as_array().unwrap();
                for field in [absolute.to_owned(), format!("{local}.local")] {
                    assert!(
                        issues
                            .iter()
                            .any(|i| i["field"] == field && i["code"] == "invalid"),
                        "{endpoint}: {error}"
                    );
                }
                assert_eq!(counts(directory.path()), before, "{endpoint}");
                assert_eq!(read(&base, path), saved, "{endpoint}");
            }
        }
        // Different boundaries may use different forms; null is absence.
        let mut mixed = config.clone();
        mixed[absolute] = json!(times[0]);
        mixed[local] = Value::Null;
        let review = post(&base, "/api/campaigns/prepare", &mixed);
        assert_eq!(review["launch_date"], 1_893_492_000_i64);
        assert_eq!(review["send_by_date"], 1_893_495_600_i64);
    }
    body["campaign"]["launch_date"] = Value::Null;
    body["campaign"]["send_by_date"] = Value::Null;
    let launched: Value = request(&base, "POST", &launch_path, &body)
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(launched["launch_date"], "2030-01-01T10:00:00Z");
    assert_eq!(launched["send_by_date"], "2030-01-01T11:00:00Z");
    let retried: Value = request(&base, "POST", &launch_path, &body)
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(launched["id"], retried["id"]);
    assert_eq!(counts(directory.path())[..4], [1, 1, 1, 1]);
    process.stop();
}

/// The saved draft, not the submitted command, decides whether a launch may start.
#[test]
fn a_draft_with_an_unusable_schedule_cannot_launch_until_it_is_corrected() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    let ready = configuration_for(&base);
    let mut broken = ready.clone();
    broken["launch_local"] = json!({"local":"2030-01-07T10:00","time_zone":"Mars/Olympus"});
    broken["send_by_local"] = json!({"local":"2030-02-30T10:00","time_zone":"UTC"});
    broken["working_hours"] =
        json!({"weekdays":["monday"],"opens":"09:00","closes":"","time_zone":"UTC"});
    let saved = create(&base, "unusable-schedule-01", &broken, 3);
    let path = format!("/api/campaign-drafts/{}", saved["id"]);
    let launch_path = format!("{path}/launch");
    process.stop();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    assert_eq!(read(&base, &path), saved);
    let before = counts(directory.path());

    // A valid command for the same resources must not stand in for the saved schedule.
    let body = launch_body(&base, &ready, &saved["revision"]);
    let response = request(&base, "POST", &launch_path, &body);
    assert_eq!(response.status(), 400);
    assert_eq!(
        response.json::<Value>().unwrap()["validation"]["issues"],
        json!([
            {"field":"launch_local.time_zone","code":"invalid"},
            {"field":"send_by_local.local","code":"invalid"},
            {"field":"working_hours.closes","code":"required"},
        ])
    );
    assert_eq!(counts(directory.path()), before);
    assert_eq!(read(&base, &path), saved);

    let mut corrected = ready;
    corrected["launch_local"] = json!({"local":"2030-01-07T10:00","time_zone":"Europe/Berlin"});
    corrected["send_by_local"] = json!({"local":"2030-01-07T12:00","time_zone":"Europe/Berlin"});
    corrected["working_hours"] =
        json!({"weekdays":["monday"],"opens":"09:00","closes":"17:00","time_zone":"UTC"});
    let saved = save(&base, &path, saved["revision"].clone(), &corrected, 3);
    // Each part of the schedule belongs to the review; changing any one is another launch.
    let reviewed = launch_body(&base, &corrected, &saved["revision"]);
    for (field, value) in [
        (
            "launch_local",
            json!({"local":"2030-01-07T10:01","time_zone":"Europe/Berlin"}),
        ),
        (
            "send_by_local",
            json!({"local":"2030-01-07T12:00","time_zone":"UTC"}),
        ),
        ("working_hours", Value::Null),
    ] {
        let mut unreviewed = reviewed.clone();
        unreviewed["campaign"][field] = value;
        let response = request(&base, "POST", &launch_path, &unreviewed);
        assert_eq!(response.status(), 412, "{field}");
        assert_eq!(counts(directory.path()), before, "{field}");
    }
    let launched: Value = request(&base, "POST", &launch_path, &reviewed)
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(launched["launch_date"], "2030-01-07T09:00:00Z");
    assert_eq!(launched["send_by_date"], "2030-01-07T11:00:00Z");
    assert_eq!(launched["working_hours"], corrected["working_hours"]);
    assert_eq!(counts(directory.path())[0], before[0] + 1);
    process.stop();
}

/// Time passes between review and launch, so a reviewed launch time can expire unnoticed.
#[test]
fn a_launch_time_that_passes_after_review_is_refused_instead_of_sending_immediately() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    let mut config = configuration_for(&base);
    let launch = time::OffsetDateTime::now_utc() + time::Duration::seconds(5);
    let (year, month, day) = launch.to_calendar_date();
    let local = format!(
        "{year}-{:02}-{day:02}T{:02}:{:02}:{:02}",
        u8::from(month),
        launch.hour(),
        launch.minute(),
        launch.second()
    );
    config["launch_local"] = json!({"local":local,"time_zone":"UTC"});
    let saved = create(&base, "expiring-launch-time-01", &config, 3);
    let path = format!("/api/campaign-drafts/{}", saved["id"]);
    let review = request(&base, "POST", "/api/campaign-drafts/prepare", &config);
    assert_eq!(review.status(), 200, "the launch time must still be ahead");
    let body = launch_body(&base, &config, &saved["revision"]);
    let before = counts(directory.path());
    while time::OffsetDateTime::now_utc().unix_timestamp() <= launch.unix_timestamp() {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    for (path, body) in [
        (format!("{path}/launch"), &body),
        ("/api/campaign-drafts/prepare".to_owned(), &config),
    ] {
        let response = request(&base, "POST", &path, body);
        assert_eq!(response.status(), 400, "{path}");
        let error: Value = response.json().unwrap();
        assert_eq!(error["code"], "DRAFT_SCHEDULE_PAST", "{path}");
        assert_eq!(
            error["validation"]["issues"],
            json!([{"field":"launch_local.local","code":"schedule_past"}]),
            "{path}"
        );
    }
    assert_eq!(counts(directory.path()), before);
    assert_eq!(read(&base, &path), saved);
    process.stop();
}

/// The reporting choice travels from a draft through review and launch to every list and copy,
/// and launching with another choice than the saved one is refused.
#[test]
fn reporting_mode_is_chosen_in_a_draft_reviewed_launched_and_kept_by_a_copy() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    let mut config = configuration_for(&base);
    let unspecified = create(&base, "reporting-mode-default-01", &config, 3);
    assert_eq!(unspecified["configuration"]["reporting_mode"], "identified");
    let review = post(&base, "/api/campaigns/prepare", &config);
    assert_eq!(review["reporting_mode"], "identified");

    config["reporting_mode"] = json!("pseudonymous");
    let saved = create(&base, "reporting-mode-chosen-001", &config, 3);
    assert_eq!(saved["configuration"]["reporting_mode"], "pseudonymous");
    let review = post(&base, "/api/campaign-drafts/prepare", &config);
    assert_eq!(review["reporting_mode"], "pseudonymous");
    let path = format!("/api/campaign-drafts/{}/launch", saved["id"]);
    let mut body = launch_body(&base, &config, &saved["revision"]);
    let before = counts(directory.path());
    for (mode, status) in [("identified", 412), ("anonymous", 400)] {
        body["campaign"]["reporting_mode"] = json!(mode);
        assert_eq!(request(&base, "POST", &path, &body).status(), status);
    }
    assert_eq!(counts(directory.path()), before);
    let directory_modes = || {
        read(&base, "/api/campaigns/directory")["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["kind"].as_str().unwrap().to_owned(),
                    row["reporting_mode"].as_str().unwrap().to_owned(),
                )
            })
            .collect::<Vec<_>>()
    };
    let row = |kind: &str, mode: &str| (kind.to_owned(), mode.to_owned());
    assert_eq!(
        directory_modes(),
        [row("draft", "identified"), row("draft", "pseudonymous")]
    );

    body["campaign"]["reporting_mode"] = json!("pseudonymous");
    let launched: Value = request(&base, "POST", &path, &body)
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(launched["reporting_mode"], "pseudonymous");
    assert!(!launched.to_string().contains("alice@example.test"));
    assert_eq!(
        directory_modes(),
        [row("draft", "identified"), row("campaign", "pseudonymous")]
    );
    assert_eq!(
        read(&base, "/api/overview")["recent"][0]["reporting_mode"],
        "pseudonymous"
    );
    let copy = read(&base, &format!("/api/campaigns/{}/draft", launched["id"]));
    assert_eq!(copy["reporting_mode"], "pseudonymous");
    assert_eq!(copy["selection"]["groups"], json!([]));

    // The direct command accepts the same choice without a draft.
    let mut direct = body["campaign"].clone();
    direct["name"] = json!("Direct pseudonymous");
    let created = post(&base, "/api/campaigns/", &direct);
    assert_eq!(created["reporting_mode"], "pseudonymous");
    process.stop();
}

#[test]
fn incomplete_review_step_draft_reopens_rejects_review_and_launch_then_recovers() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    let key = "incomplete-review-step-01";
    let incomplete = json!({"name":"","url":"","selection":{"groups":[],"template":{"id":0},"page":{"id":0},"smtp":{"id":0}},"policy":{"redirect_url":null,"track_opens":false}});
    let saved = create(&base, key, &incomplete, 3);
    let path = &format!("/api/campaign-drafts/{}", saved["id"]);
    let before = counts(directory.path());
    process.stop();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    assert_eq!(read(&base, path), saved);
    let review = request(&base, "POST", "/api/campaign-drafts/prepare", &incomplete);
    assert_eq!(review.status(), 400);
    let error: Value = review.json().unwrap();
    assert!(
        error["validation"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["field"] == "name")
    );
    let launch = request(
        &base,
        "POST",
        &format!("{path}/launch"),
        &json!({"revision":saved["revision"],"campaign":incomplete}),
    );
    assert_eq!(launch.status(), 400);
    assert_eq!(read(&base, path), saved);
    assert_eq!(counts(directory.path()), before);

    let mut complete = configuration_for(&base);
    complete["policy"]["track_opens"] = json!(false);
    complete["launch_local"] = json!({"local":"","time_zone":"UTC"});
    let scheduled_incomplete = save(&base, path, saved["revision"].clone(), &complete, 2);
    let response = request(&base, "POST", "/api/campaign-drafts/prepare", &complete);
    assert_eq!(response.status(), 400);
    let error: Value = response.json().unwrap();
    assert_eq!(
        error["validation"]["issues"][0]["field"],
        "launch_local.local"
    );
    assert_eq!(read(&base, path), scheduled_incomplete);
    assert_eq!(counts(directory.path()), before);

    complete["launch_local"] = Value::Null;
    let saved = save(
        &base,
        path,
        scheduled_incomplete["revision"].clone(),
        &complete,
        3,
    );
    request(&base, "POST", "/api/campaign-drafts/prepare", &complete)
        .error_for_status()
        .unwrap();
    let body = launch_body(&base, &complete, &saved["revision"]);
    let launched: Value = request(&base, "POST", &format!("{path}/launch"), &body)
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    let context = read(&base, &format!("/api/campaigns/{}/context", launched["id"]));
    assert_eq!(launched, context, "a launch returns metadata only");
    assert_eq!(launched["policy"]["track_opens"], false);
    assert_eq!(launched["total"], 1);
    let retried: Value = request(&base, "POST", &format!("{path}/launch"), &body)
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(launched["id"], retried["id"]);
    assert_eq!(counts(directory.path())[..4], [1, 1, 1, 1]);
    process.stop();
}

#[test]
fn campaign_draft_survives_restart_rejects_bad_input_and_launches_once_after_rollback() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    let key = "functional-draft-000001";
    let before = counts(directory.path());
    let incomplete =
        json!({"name":"Incomplete training","launch_local":{"local":"2026-","time_zone":""}});
    let saved = create(&base, key, &incomplete, 2);
    let path = &format!("/api/campaign-drafts/{}", saved["id"]);
    assert_eq!(saved["status"], "draft");
    assert_eq!(
        counts(directory.path()),
        before,
        "draft save must not create any execution effects"
    );
    assert!(
        read(&base, "/api/campaigns/")
            .as_array()
            .unwrap()
            .is_empty()
    );
    let retry = create(&base, key, &incomplete, 2);
    assert_eq!(
        retry, saved,
        "lost save response is replayable without another revision"
    );
    for invalid in [
        json!({"password":"participant-secret-canary-9031"}),
        json!({"selection":{"smtp":{"id":1,"password":"participant-secret-canary-9031"}}}),
        json!({"name":["wrong","shape"]}),
        json!({"name":"a".repeat(256)}),
    ] {
        let response = request(
            &base,
            "PUT",
            path,
            &json!({"revision":1,"configuration":invalid,"step":0}),
        );
        assert_eq!(response.status(), 400);
        assert_eq!(response.json::<Value>().unwrap()["code"], "DRAFT_INVALID");
        assert_eq!(read(&base, path), saved);
    }
    process.stop();
    assert!(!process.output().contains("participant-secret-canary-9031"));
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    assert_eq!(
        read(&base, path),
        saved,
        "restart preserves inputs and editing step"
    );
    let config = configuration_for(&base);
    let updated = save(&base, path, saved["revision"].clone(), &config, 3);
    let stale = request(
        &base,
        "PUT",
        path,
        &json!({"revision":1,"configuration":{"name":"Stale tab"},"step":0}),
    );
    assert_eq!(stale.status(), 412);
    assert_eq!(read(&base, path), updated);
    let body = launch_body(&base, &config, &updated["revision"]);
    sql(
        directory.path(),
        "CREATE TRIGGER draft_launch_fault BEFORE INSERT ON ruphish_delivery BEGIN SELECT RAISE(ABORT,'injected draft launch failure'); END;",
    );
    let failed = request(&base, "POST", &format!("{path}/launch"), &body);
    assert!(!failed.status().is_success());
    assert_eq!(
        counts(directory.path()),
        before,
        "mid-launch failure rolls back campaign, recipients, events and jobs"
    );
    assert_eq!(
        read(&base, path),
        updated,
        "failed launch leaves the saved draft editable"
    );
    sql(directory.path(), "DROP TRIGGER draft_launch_fault;");
    let (a, b) = std::thread::scope(|scope| {
        let a = scope.spawn(|| request(&base, "POST", &format!("{path}/launch"), &body));
        let b = scope.spawn(|| request(&base, "POST", &format!("{path}/launch"), &body));
        (a.join().unwrap(), b.join().unwrap())
    });
    let a: Value = a.error_for_status().unwrap().json().unwrap();
    let b: Value = b.error_for_status().unwrap().json().unwrap();
    assert_eq!(a["id"], b["id"]);
    assert_eq!(counts(directory.path())[..4], [1, 1, 1, 1]);
    assert!(
        read(&base, "/api/campaign-drafts")["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let launched = read(&base, path);
    assert_eq!(launched["campaign_id"], a["id"]);
    assert_eq!(launched["status"], "launched");
    assert_eq!(
        request(
            &base,
            "DELETE",
            &format!("{path}?revision={}", updated["revision"]),
            &json!({})
        )
        .status(),
        412
    );
    process.stop();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    let replay: Value = request(&base, "POST", &format!("{path}/launch"), &body)
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(replay["id"], a["id"]);
    assert_eq!(counts(directory.path())[..4], [1, 1, 1, 1]);
    assert_eq!(
        read(&base, "/api/campaigns/overview?completed=false")["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(
        read(&base, "/api/campaigns/overview?completed=true")["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    post(
        &base,
        &format!("/api/campaigns/{}/complete", a["id"]),
        &json!({}),
    );
    assert!(
        read(&base, "/api/campaigns/overview?completed=false")["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        read(&base, "/api/campaigns/overview?completed=true")["items"][0]["id"],
        a["id"]
    );
    process.stop();
}

#[test]
fn campaign_draft_missing_resource_and_past_schedule_preserve_work_until_corrected() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    let key = "functional-draft-000002";
    let mut config = configuration_for(&base);
    config["launch_local"] = json!({"local":"2000-01-01T12:00","time_zone":"UTC"});
    let saved = create(&base, key, &config, 3);
    let path = &format!("/api/campaign-drafts/{}", saved["id"]);
    let review = request(&base, "POST", "/api/campaign-drafts/prepare", &config);
    assert_eq!(review.status(), 400);
    assert_eq!(
        review.json::<Value>().unwrap()["code"],
        "DRAFT_SCHEDULE_PAST"
    );
    assert_eq!(
        read(&base, path),
        saved,
        "failed automatic review preserves the draft"
    );
    let body = launch_body(&base, &config, &saved["revision"]);
    let rejected = request(&base, "POST", &format!("{path}/launch"), &body);
    assert_eq!(rejected.status(), 400);
    assert_eq!(
        rejected.json::<Value>().unwrap()["code"],
        "DRAFT_SCHEDULE_PAST"
    );
    config.as_object_mut().unwrap().remove("launch_local");
    let saved = save(&base, path, saved["revision"].clone(), &config, 3);
    let body = launch_body(&base, &config, &saved["revision"]);
    let template = config["selection"]["template"]["id"].as_i64().unwrap();
    let template_path = format!("/api/templates/{template}");
    let mut changed = read(&base, &template_path);
    changed["subject"] = json!("Changed after review");
    client()
        .put(format!("{base}{template_path}"))
        .bearer_auth("synthetic-bootstrap-token")
        .header("If-Match", format!("\"{}\"", changed["revision"]))
        .json(&changed)
        .send()
        .unwrap()
        .error_for_status()
        .unwrap();
    let stale = request(&base, "POST", &format!("{path}/launch"), &body);
    assert_eq!(
        stale.status(),
        412,
        "a real resource edit invalidates the reviewed launch"
    );
    client()
        .delete(format!("{base}{template_path}"))
        .bearer_auth("synthetic-bootstrap-token")
        .header(
            "If-Match",
            format!("\"{}\"", read(&base, &template_path)["revision"]),
        )
        .send()
        .unwrap()
        .error_for_status()
        .unwrap();
    assert!(
        !request(&base, "POST", &format!("{path}/launch"), &body)
            .status()
            .is_success()
    );
    assert_eq!(
        read(&base, path),
        saved,
        "missing references do not destroy saved input"
    );
    assert_eq!(counts(directory.path())[..4], [0, 0, 0, 0]);
    request(
        &base,
        "DELETE",
        &format!("{path}?revision={}", saved["revision"]),
        &json!({}),
    )
    .error_for_status()
    .unwrap();
    assert_eq!(request(&base, "GET", path, &json!({})).status(), 404);
    process.stop();
}

#[test]
fn campaign_drafts_and_existing_campaigns_survive_repeated_startup() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    let input = resources(&base, "127.0.0.1:9");
    let campaign = post(&base, "/api/campaigns/", &input);
    let path = format!("/api/campaigns/{}", campaign["id"]);
    let existing = read(&base, &path);
    let before = counts(directory.path());
    process.stop();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    assert_eq!(read(&base, &path), existing);
    assert_eq!(counts(directory.path()), before);
    let draft = create(
        &base,
        "upgrade-persistence-001",
        &json!({"name":"After upgrade"}),
        1,
    );
    process.stop();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    assert_eq!(
        read(&base, &format!("/api/campaign-drafts/{}", draft["id"])),
        draft
    );
    assert_eq!(read(&base, &path), existing);
    assert_eq!(counts(directory.path()), before);
    process.stop();
}

#[test]
fn campaign_draft_pagination_permissions_and_invalid_queries_use_real_http_contracts() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    let before = counts(directory.path());
    for index in 0..51 {
        create(
            &base,
            &format!("pagination-draft-{index:04}"),
            &json!({"name":format!("Draft {index}")}),
            0,
        );
    }
    let first = read(&base, "/api/campaign-drafts");
    assert_eq!(first["items"].as_array().unwrap().len(), 50);
    assert_eq!(first["next_after"], 50);
    let second = read(&base, "/api/campaign-drafts?after=50");
    assert_eq!(second["items"].as_array().unwrap().len(), 1);
    assert_eq!(second["items"][0]["id"], 51);
    assert!(second["next_after"].is_null());
    assert_eq!(counts(directory.path()), before);
    assert!(
        read(&base, "/api/campaigns/overview")["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    for (method, path) in [
        ("GET", "/api/campaign-drafts?unexpected=1"),
        ("DELETE", "/api/campaign-drafts/1"),
        ("DELETE", "/api/campaign-drafts/1?revision=invalid"),
    ] {
        let response = request(&base, method, path, &json!({}));
        assert_eq!(response.status(), 400);
        assert_eq!(response.json::<Value>().unwrap()["code"], "DRAFT_INVALID");
    }
    assert_eq!(
        read(&base, "/api/campaign-drafts")["items"]
            .as_array()
            .unwrap()
            .len(),
        50
    );
    // Revoking privileges must apply to the existing bearer token, not only a new login.
    sql(
        directory.path(),
        "INSERT INTO roles(id,slug,name,description) VALUES(99,'read-only','Read only','Synthetic view-only role'); INSERT INTO role_permissions(role_id,permission_id) SELECT 99,id FROM permissions WHERE slug='view_objects'; UPDATE users SET role_id=99",
    );
    assert_eq!(
        create_request(&base, "forbidden-create", &json!({"name":"Forbidden"}), 0).status(),
        403
    );
    for (method, path, body) in [
        (
            "PUT",
            "/api/campaign-drafts/1",
            json!({"revision":1,"configuration":{"name":"Forbidden"},"step":1}),
        ),
        ("DELETE", "/api/campaign-drafts/1?revision=1", json!({})),
    ] {
        let response = request(&base, method, path, &body);
        assert_eq!(response.status(), 403);
    }
    assert_eq!(
        read(&base, "/api/campaign-drafts/1")["configuration"]["name"],
        "Draft 0"
    );
    assert_eq!(counts(directory.path()), before);
    process.stop();
}

#[test]
fn campaign_directory_pages_across_drafts_and_executions_and_refreshes_after_delete() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    for n in 0..49 {
        create(
            &base,
            &format!("mixed-directory-{n:04}"),
            &json!({"name":format!("Draft {n}")}),
            0,
        );
    }
    let configuration = configuration_for(&base);
    let body = launch_body(&base, &configuration, &json!(1));
    let first = post(&base, "/api/campaigns/", &body["campaign"]);
    let second = post(&base, "/api/campaigns/", &body["campaign"]);
    let third = post(&base, "/api/campaigns/", &body["campaign"]);
    post(
        &base,
        &format!("/api/campaigns/{}/complete", second["id"]),
        &json!({}),
    );
    let page = read(&base, "/api/campaigns/directory");
    let rows = page["items"].as_array().unwrap();
    assert_eq!(rows.len(), 50);
    assert!(
        rows[..49]
            .iter()
            .all(|r| r["kind"] == "draft" && r["total"].is_null() && r["launch_date"].is_null())
    );
    assert_eq!(rows[49]["id"], first["id"].to_string());
    assert_eq!(rows[49]["kind"], "campaign");
    assert_eq!(rows[49]["total"], 1);
    assert!(
        rows.iter().all(|r| r.get("configuration").is_none()),
        "list must not download authored draft payloads"
    );
    let cursor = page["next_after"].as_str().unwrap();
    let tail = read(&base, &format!("/api/campaigns/directory?after={cursor}"));
    assert_eq!(tail["items"].as_array().unwrap().len(), 2);
    assert_eq!(tail["items"][0]["id"], second["id"].to_string());
    assert_eq!(tail["items"][1]["id"], third["id"].to_string());
    assert!(tail["next_after"].is_null());
    for (filter, count) in [
        ("drafts", 49),
        ("active", 2),
        ("completed", 1),
        ("executions", 3),
    ] {
        let page = read(&base, &format!("/api/campaigns/directory?filter={filter}"));
        assert_eq!(page["items"].as_array().unwrap().len(), count);
        assert!(page["next_after"].is_null());
    }
    for query in [
        "filter=unknown",
        "after=campaign:-1",
        "after=draft:bad",
        "after=campaign:999999999999999999999",
        "limit=5000",
    ] {
        assert_eq!(
            request(
                &base,
                "GET",
                &format!("/api/campaigns/directory?{query}"),
                &json!({})
            )
            .status(),
            400
        );
    }
    assert_eq!(
        request(
            &base,
            "DELETE",
            "/api/campaign-drafts/1?revision=999",
            &json!({})
        )
        .status(),
        412
    );
    request(
        &base,
        "DELETE",
        "/api/campaign-drafts/1?revision=1",
        &json!({}),
    )
    .error_for_status()
    .unwrap();
    request(
        &base,
        "DELETE",
        &format!("/api/campaigns/{}", first["id"]),
        &json!({}),
    )
    .error_for_status()
    .unwrap();
    let page = read(&base, "/api/campaigns/directory");
    assert_eq!(page["items"].as_array().unwrap().len(), 50);
    assert!(
        page["next_after"].is_null(),
        "exactly full terminal page must not offer an empty next page"
    );
    assert_eq!(
        read(&base, "/api/campaigns/").as_array().unwrap().len(),
        2,
        "legacy list stays execution-only"
    );
    process.stop();
}

#[test]
fn draft_creation_requires_a_key_reconciles_retries_and_does_not_resurrect_deleted_drafts() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    let config = json!({"name":"Original"});
    let forced_id = client()
        .post(format!("{base}/api/campaign-drafts"))
        .bearer_auth("synthetic-bootstrap-token")
        .header("Idempotency-Key", "forced-id")
        .json(&json!({"id":2,"configuration":config,"step":0}))
        .send()
        .unwrap();
    assert_eq!(
        forced_id.status(),
        400,
        "creation must reject client-chosen identities"
    );
    assert_eq!(
        request(
            &base,
            "POST",
            "/api/campaign-drafts",
            &json!({"configuration":config,"step":0})
        )
        .status(),
        400
    );
    for key in ["".to_owned(), "a".repeat(129)] {
        assert_eq!(create_request(&base, &key, &config, 0).status(), 400);
    }
    sql(
        directory.path(),
        "CREATE TRIGGER draft_create_fault BEFORE INSERT ON ruphish_campaign_creation BEGIN SELECT RAISE(ABORT,'injected receipt failure'); END;",
    );
    assert!(
        create_request(&base, "retry-key", &config, 0)
            .status()
            .is_server_error()
    );
    assert!(
        read(&base, "/api/campaign-drafts")["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    sql(directory.path(), "DROP TRIGGER draft_create_fault;");
    let (a, b) = std::thread::scope(|scope| {
        let a = scope.spawn(|| create(&base, "retry-key", &config, 0));
        let b = scope.spawn(|| create(&base, "retry-key", &config, 0));
        (a.join().unwrap(), b.join().unwrap())
    });
    assert_eq!(a["id"], b["id"]);
    assert_eq!(
        read(&base, "/api/campaign-drafts")["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let path = format!("/api/campaign-drafts/{}", a["id"]);
    assert_eq!(
        request(
            &base,
            "PUT",
            &path,
            &json!({"revision":0,"configuration":config,"step":0})
        )
        .status(),
        412
    );
    assert_eq!(
        request(
            &base,
            "PUT",
            &path,
            &json!({"configuration":config,"step":0})
        )
        .status(),
        428
    );
    assert_eq!(
        request(
            &base,
            "PUT",
            "/api/campaign-drafts/999999",
            &json!({"revision":1,"configuration":config,"step":0})
        )
        .status(),
        404
    );
    assert_eq!(
        create_request(&base, "retry-key", &json!({"name":"Changed"}), 0).status(),
        409
    );
    assert_eq!(create_request(&base, "retry-key", &config, 1).status(), 409);
    let updated = save(&base, &path, json!(1), &json!({"name":"Edited"}), 1);
    assert_eq!(create(&base, "retry-key", &config, 0), updated);
    process.stop();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    assert_eq!(create(&base, "retry-key", &config, 0), updated);
    request(&base, "DELETE", &format!("{path}?revision=2"), &json!({}))
        .error_for_status()
        .unwrap();
    assert_eq!(create_request(&base, "retry-key", &config, 0).status(), 404);
    let fresh = create(&base, "new-key", &config, 0);
    assert!(fresh["id"].as_i64().unwrap() > a["id"].as_i64().unwrap());
    assert_eq!(counts(directory.path()), vec![0; 6]);
    let input = resources(&base, "127.0.0.1:9");
    let campaign: Value = client()
        .post(format!("{base}/api/campaigns/"))
        .bearer_auth("synthetic-bootstrap-token")
        .header("Idempotency-Key", "new-key")
        .json(&input)
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    assert!(campaign["id"].as_i64().unwrap() > 0);
    assert_eq!(create(&base, "new-key", &config, 0), fresh);

    process.stop();
}

#[test]
fn working_hours_are_reviewed_launched_and_copied_as_one_policy_across_restart() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    let mut config = configuration_for(&base);
    // Friday 23:30 in Berlin is 17:30 in New York, after that day's window.
    config["launch_local"] = json!({"local":"2030-01-04T23:30","time_zone":"Europe/Berlin"});
    let review = post(&base, "/api/campaign-drafts/prepare", &config);
    assert_eq!(review["working_hours"], Value::Null);
    assert_eq!(review["first_eligible_date"], Value::Null);
    config["working_hours"] = json!({"weekdays":["friday","monday"],"opens":"09:00","closes":"17:00","time_zone":"america/new_york"});
    let canonical = json!({"weekdays":["monday","friday"],"opens":"09:00","closes":"17:00","time_zone":"America/New_York"});
    let saved = create(&base, "working-hours-draft-001", &config, 3);
    assert_eq!(
        saved["configuration"]["working_hours"],
        config["working_hours"]
    );
    let review = post(&base, "/api/campaign-drafts/prepare", &config);
    assert_eq!(review["working_hours"], canonical);
    assert_eq!(review["launch_date"], 1_893_796_200);
    // Monday 7 January 2030, 09:00 in New York.
    assert_eq!(review["first_eligible_date"], 1_894_024_800);

    let launch_path = format!("/api/campaign-drafts/{}/launch", saved["id"]);
    let mut body = launch_body(&base, &config, &saved["revision"]);
    let before = counts(directory.path());
    for (field, value) in [
        ("weekdays", json!([])),
        ("opens", json!("9 am")),
        ("closes", json!("09:00")),
        ("time_zone", json!("Unknown/Place")),
    ] {
        let mut invalid = body["campaign"].clone();
        invalid["working_hours"][field] = value;
        for endpoint in [
            "/api/campaigns/prepare",
            "/api/campaign-drafts/prepare",
            "/api/campaigns/",
            &launch_path,
        ] {
            let input = if endpoint == launch_path {
                json!({"campaign":invalid,"revision":saved["revision"]})
            } else {
                invalid.clone()
            };
            let response = request(&base, "POST", endpoint, &input);
            assert_eq!(response.status(), 400, "{endpoint} {field}");
            let error: Value = response.json().unwrap();
            assert_eq!(
                error["validation"]["issues"][0]["field"],
                format!("working_hours.{field}"),
                "{endpoint}"
            );
        }
    }
    let reviewed = body["campaign"]["working_hours"].take();
    assert_eq!(request(&base, "POST", &launch_path, &body).status(), 412);
    assert_eq!(counts(directory.path()), before, "nothing was launched");
    body["campaign"]["working_hours"] = reviewed;
    let launched = post(&base, &launch_path, &body);
    assert_eq!(launched["working_hours"], canonical);
    process.stop();

    let (mut restarted, base) = start(&directory, &["--disable-mailer"]);
    let campaign = format!("/api/campaigns/{}", launched["id"]);
    assert_eq!(read(&base, &campaign)["working_hours"], canonical);
    assert_eq!(
        read(&base, &format!("{campaign}/context"))["working_hours"],
        canonical
    );
    assert_eq!(
        read(&base, &format!("{campaign}/draft"))["working_hours"],
        canonical
    );
    let delivery = read(&base, &format!("{campaign}/delivery"));
    assert_eq!(
        delivery["items"][0]["due"], 1_893_796_200,
        "working hours do not move due times"
    );
    restarted.stop();
}

#[test]
fn closed_campaigns_submit_nothing_until_working_hours_open_across_restart() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &[]);
    let smtp = probe_many(2);
    let mut body = resources(&base, &smtp.address);
    // Half a day from now, so the window cannot open while the test runs.
    let opens = ruphish_application::datetime::now().as_second() / 60 + 12 * 60;
    let time = |minute: i64| format!("{:02}:{:02}", minute / 60 % 24, minute % 60);
    let every_day = json!([
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday"
    ]);
    body["name"] = json!("Closed");
    body["working_hours"] = json!({"weekdays":every_day,"opens":time(opens),"closes":time(opens + 60),"time_zone":"UTC"});
    let closed = post(&base, "/api/campaigns/", &body);
    body["name"] = json!("Open");
    body["working_hours"] = Value::Null;
    let open = post(&base, "/api/campaigns/", &body);

    // Both share one sending profile; the closed campaign was due first.
    smtp.received.recv().unwrap();
    smtp.reply.send(Some("250 Accepted\r\n")).unwrap();
    wait_state(&base, open["id"].as_i64().unwrap(), "accepted");
    process.stop();
    let (mut restarted, base) = start(&directory, &[]);
    // Several polling intervals of the delivery worker.
    std::thread::sleep(std::time::Duration::from_secs(2));
    let id = closed["id"].as_i64().unwrap();
    let delivery = read(&base, &format!("/api/campaigns/{id}/delivery"));
    assert_eq!(delivery["counts"]["ready"], 1);
    assert_eq!(delivery["items"][0]["attempts"], json!([]));
    assert!(smtp.received.try_recv().is_err());

    // Launched hours are fixed, so move the stored window to stand in for the time passing.
    let around_now = json!({"weekdays":every_day,"opens":time(opens - 13 * 60),"closes":time(opens - 11 * 60),"time_zone":"UTC"});
    sql(
        directory.path(),
        &format!(
            "UPDATE ruphish_campaign_policy SET working_hours='{around_now}' WHERE campaign_id={id}"
        ),
    );
    smtp.received.recv().unwrap();
    smtp.reply.send(Some("250 Accepted\r\n")).unwrap();
    wait_state(&base, id, "accepted");
    smtp.thread.join().unwrap();
    restarted.stop();
}

/// Stands before the mail server, so a test sees each connection before any email passes.
struct Gate(std::net::TcpListener);
impl Gate {
    fn new() -> (Self, String) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap().to_string();
        (Self(listener), address)
    }
    fn arrival(&self, seconds: u64) -> Option<std::net::TcpStream> {
        let deadline = std::time::Instant::now() + Duration::from_secs(seconds);
        while std::time::Instant::now() < deadline {
            if let Ok((stream, _)) = self.0.accept() {
                stream.set_nonblocking(false).unwrap();
                return Some(stream);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }
}
fn pass(client: std::net::TcpStream, server: &str) {
    let server = std::net::TcpStream::connect(server).unwrap();
    for (mut from, mut to) in [
        (client.try_clone().unwrap(), server.try_clone().unwrap()),
        (server, client),
    ] {
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut from, &mut to);
            let _ = to.shutdown(std::net::Shutdown::Write);
        });
    }
}

#[test]
fn hours_closing_during_a_campaign_hold_the_rest_until_reopening_and_send_each_email_once() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &[]);
    // Spare connections, so an unexpected email would be received instead of refused.
    let smtp = probe_many(20);
    let (gate, address) = Gate::new();
    let mut body = resources(&base, &address);
    let audience: Vec<String> = (1..=5).map(|n| format!("person{n}@example.test")).collect();
    let targets: Vec<Value> = audience
        .iter()
        .map(|email| json!({"email":email}))
        .collect();
    let group = post(
        &base,
        "/api/groups/",
        &json!({"name":"Shift","targets":targets}),
    );
    body["selection"]["groups"] = json!([{"id":group["id"]}]);
    let now = ruphish_application::datetime::now().as_second() / 60;
    let daily = |opens: i64, closes: i64| {
        let time = |minute: i64| format!("{:02}:{:02}", minute / 60 % 24, minute % 60);
        json!({"weekdays":["monday","tuesday","wednesday","thursday","friday","saturday","sunday"],"opens":time(opens),"closes":time(closes),"time_zone":"UTC"})
    };
    let open = daily(now + 24 * 60 - 60, now + 60);
    let closed = daily(now + 12 * 60, now + 13 * 60);
    body["working_hours"] = open.clone();
    let campaign = post(&base, "/api/campaigns/", &body);
    let id = campaign["id"].as_i64().unwrap();
    // Launched hours are fixed, so move the stored window to stand in for the time passing.
    let set_hours = |hours: &Value| {
        sql(
            directory.path(),
            &format!(
                "UPDATE ruphish_campaign_policy SET working_hours='{hours}' WHERE campaign_id={id}"
            ),
        );
    };
    let counts = || read(&base, &format!("/api/campaigns/{id}/delivery"))["counts"].clone();
    let mut delivered = Vec::new();
    let mut accept = |message: String| {
        let recipient = message.lines().find_map(|line| line.strip_prefix("To: "));
        delivered.push(recipient.unwrap().trim_matches(['<', '>']).to_owned());
        smtp.reply.send(Some("250 Accepted\r\n")).unwrap();
    };

    // The hours close while the first email is being submitted: it finishes, and no other starts.
    pass(gate.arrival(30).unwrap(), &smtp.address);
    let first = smtp.received.recv_timeout(Duration::from_secs(30)).unwrap();
    set_hours(&closed);
    accept(first);
    assert!(gate.arrival(3).is_none(), "nothing starts while closed");
    assert_eq!(counts(), json!({"accepted":1,"ready":4}));

    // They close again while the second email is prepared: it must stop before submission.
    set_hours(&open);
    let prepared = gate.arrival(30).unwrap();
    set_hours(&closed);
    pass(prepared, &smtp.address);
    assert!(
        smtp.received.recv_timeout(Duration::from_secs(3)).is_err(),
        "a prepared email is not submitted after closing"
    );
    assert!(gate.arrival(1).is_none());
    assert_eq!(counts(), json!({"accepted":1,"ready":4}));

    // The next opening sends exactly the rest.
    set_hours(&open);
    for _ in 1..5 {
        pass(gate.arrival(30).unwrap(), &smtp.address);
        accept(smtp.received.recv_timeout(Duration::from_secs(30)).unwrap());
    }
    assert!(gate.arrival(3).is_none(), "nothing is sent again");
    assert_eq!(counts(), json!({"accepted":5}));
    delivered.sort_unstable();
    assert_eq!(delivered, audience);
    process.stop();
}

/// The first validation problem as (field, code).
fn problem(response: reqwest::blocking::Response) -> (String, String) {
    assert_eq!(response.status(), 400);
    let error: Value = response.json().unwrap();
    let issue = &error["validation"]["issues"][0];
    (
        issue["field"].as_str().unwrap_or_default().into(),
        issue["code"].as_str().unwrap_or_default().into(),
    )
}
fn too_early() -> (String, String) {
    (
        "complete_by_local.local".into(),
        "deadline_too_early".into(),
    )
}
fn deadline_request(
    base: &str,
    method: &str,
    id: &Value,
    revision: Option<i64>,
    body: &Value,
) -> reqwest::blocking::Response {
    let mut request = client()
        .request(
            method.parse().unwrap(),
            format!("{base}/api/campaigns/{id}/completion-deadline"),
        )
        .bearer_auth("synthetic-bootstrap-token");
    if let Some(revision) = revision {
        request = request.header("If-Match", format!("\"{revision}\""));
    }
    if !body.is_null() {
        request = request.json(body);
    }
    request.send().unwrap()
}
/// Deadline and revision, which every read of the campaign must agree on.
fn deadline_of(base: &str, id: &Value) -> (Value, i64) {
    let path = format!("/api/campaigns/{id}");
    let response = client()
        .get(format!("{base}{path}/context"))
        .bearer_auth("synthetic-bootstrap-token")
        .send()
        .unwrap();
    let tag = response.headers()["etag"].to_str().unwrap().to_owned();
    let context: Value = response.json().unwrap();
    let revision = context["revision"].as_i64().unwrap();
    assert_eq!(tag, format!("\"{revision}\""));
    let campaign = read(base, &path);
    assert_eq!(campaign["complete_by_date"], context["complete_by_date"]);
    assert_eq!(campaign["revision"], context["revision"]);
    (context["complete_by_date"].clone(), revision)
}

#[test]
fn a_draft_deadline_must_follow_the_last_email_that_working_hours_allow() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    let mut config = configuration_for(&base);
    let utc = |local: &str| json!({"local":local,"time_zone":"UTC"});
    // Friday. Distribution ends after closing time, so its last email can wait until Monday 09:00.
    config["launch_local"] = utc("2030-01-04T10:00");
    config["send_by_local"] = utc("2030-01-04T18:00");
    config["complete_by_local"] = utc("");
    let saved = create(&base, "deadline-draft-000001", &config, 3);
    let path = format!("/api/campaign-drafts/{}", saved["id"]);
    let launch_path = format!("{path}/launch");
    assert_eq!(
        read(&base, &path)["configuration"]["complete_by_local"],
        utc("")
    );
    let prepare = |config: &Value| request(&base, "POST", "/api/campaign-drafts/prepare", config);
    assert_eq!(problem(prepare(&config)).0, "complete_by_local.local");

    // Without working hours, the end of distribution is the limit.
    config["complete_by_local"] = utc("2030-01-04T18:00");
    assert_eq!(problem(prepare(&config)), too_early());
    config["complete_by_local"] = utc("2030-01-04T18:01");
    assert_eq!(
        post(&base, "/api/campaign-drafts/prepare", &config)["complete_by_date"],
        1_893_780_060
    );
    config["working_hours"] = json!({"weekdays":["monday","tuesday","wednesday","thursday","friday"],"opens":"09:00","closes":"17:00","time_zone":"UTC"});
    assert_eq!(problem(prepare(&config)), too_early());
    config["complete_by_local"] = utc("2030-01-07T09:00");
    assert_eq!(problem(prepare(&config)), too_early());

    // A valid command cannot stand in for the saved draft, and repeating its deadline is refused.
    let saved = save(&base, &path, saved["revision"].clone(), &config, 3);
    let mut valid = config.clone();
    valid["complete_by_local"] = utc("2030-01-07T09:01");
    let before = counts(directory.path());
    let mut body = launch_body(&base, &valid, &saved["revision"]);
    assert_eq!(request(&base, "POST", &launch_path, &body).status(), 412);
    body["campaign"]["complete_by_local"] = config["complete_by_local"].clone();
    assert_eq!(
        problem(request(&base, "POST", &launch_path, &body)),
        too_early()
    );
    let saved = save(&base, &path, saved["revision"].clone(), &valid, 3);
    let mut body = launch_body(&base, &valid, &saved["revision"]);
    // Neither dropping nor moving the reviewed deadline is the launch that was reviewed.
    for unreviewed in [Value::Null, utc("2030-01-07T09:02")] {
        body["campaign"]["complete_by_local"] = unreviewed;
        assert_eq!(request(&base, "POST", &launch_path, &body).status(), 412);
    }
    assert_eq!(counts(directory.path()), before, "nothing was launched");
    body["campaign"]["complete_by_local"] = utc("2030-01-07T09:01");
    let id = post(&base, &launch_path, &body)["id"].clone();
    process.stop();

    let (mut restarted, base) = start(&directory, &["--disable-mailer"]);
    assert_eq!(deadline_of(&base, &id), (json!("2030-01-07T09:01:00Z"), 1));
    // The launched hours still decide, although this request does not mention them.
    let set = |date: &str| {
        deadline_request(
            &base,
            "PUT",
            &id,
            Some(1),
            &json!({"complete_by_date":date}),
        )
    };
    assert_eq!(problem(set("2030-01-07T09:00:00Z")), too_early());
    assert_eq!(set("2030-01-07T09:00:01Z").status(), 200);
    let copy = read(&base, &format!("/api/campaigns/{id}/draft"));
    assert!(copy["working_hours"].is_object());
    assert!(
        copy["complete_by_local"].is_null() && copy["complete_by_date"].is_null(),
        "a copy plans its own times: {copy}"
    );
    restarted.stop();
}

#[test]
fn a_launched_deadline_changes_only_from_the_confirmed_revision_until_completion() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    let mut body = resources(&base, "127.0.0.1:9");
    body["launch_date"] = json!("2030-01-04T10:00:00Z");
    let mut early = body.clone();
    early["complete_by_date"] = json!("2030-01-04T10:00:00Z");
    let before = counts(directory.path());
    assert_eq!(
        problem(request(&base, "POST", "/api/campaigns/", &early)),
        too_early()
    );
    assert_eq!(counts(directory.path()), before);
    let id = post(&base, "/api/campaigns/", &body)["id"].clone();
    assert_eq!(deadline_of(&base, &id), (Value::Null, 1));

    let valid = json!({"complete_by_date":"2030-02-01T00:00:00Z"});
    let both = json!({"complete_by_date":"2030-02-01T00:00:00Z","complete_by_local":{"local":"2030-02-01T00:00","time_zone":"UTC"}});
    let local =
        |time: &str, zone: &str| json!({"complete_by_local":{"local":time,"time_zone":zone}});
    let set = |revision, body: &Value| deadline_request(&base, "PUT", &id, revision, body);
    let remove = |revision| deadline_request(&base, "DELETE", &id, revision, &Value::Null);
    assert_eq!(set(None, &valid).status(), 428);
    assert_eq!(set(Some(2), &valid).status(), 412);
    assert_eq!(remove(None).status(), 428);
    assert_eq!(remove(Some(2)).status(), 412);
    for (body, field, code) in [
        (json!({}), "complete_by_local.local", "required"),
        (both, "complete_by_date", "invalid"),
        (
            json!({"complete_by_date":"2020-01-01T00:00:00Z"}),
            "complete_by_local.local",
            "deadline_too_early",
        ),
        (
            json!({"complete_by_date":"2030-01-04T10:00:00Z"}),
            "complete_by_local.local",
            "deadline_too_early",
        ),
        (
            local("2030-07-01T12:00", "Mars/Olympus"),
            "complete_by_local.local",
            "invalid",
        ),
    ] {
        assert_eq!(
            problem(set(Some(1), &body)),
            (field.into(), code.into()),
            "{body}"
        );
    }
    assert_eq!(deadline_of(&base, &id), (Value::Null, 1));

    // Clocks in Berlin skip this time, so it moves forward to 03:30 as launch times do.
    let response = set(Some(1), &local("2030-03-31T02:30", "Europe/Berlin"));
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["etag"], "\"2\"");
    assert_eq!(
        response.json::<Value>().unwrap()["complete_by_date"],
        "2030-03-31T01:30:00Z"
    );
    assert_eq!(remove(Some(1)).status(), 412, "a stale removal");
    assert_eq!(deadline_of(&base, &id), (json!("2030-03-31T01:30:00Z"), 2));
    assert_eq!(remove(Some(2)).status(), 200);
    assert_eq!(deadline_of(&base, &id), (Value::Null, 3));
    assert_eq!(set(Some(3), &valid).status(), 200);

    post(&base, &format!("/api/campaigns/{id}/complete"), &json!({}));
    process.stop();
    let (mut restarted, base) = start(&directory, &["--disable-mailer"]);
    let kept = deadline_of(&base, &id);
    assert_eq!(kept.0, "2030-02-01T00:00:00Z", "still visible");
    for (method, body) in [("PUT", &valid), ("DELETE", &Value::Null)] {
        let response = deadline_request(&base, method, &id, Some(kept.1), body);
        assert_eq!(response.status(), 409, "{method}");
        let error: Value = response.json().unwrap();
        assert_eq!(error["code"], "CAMPAIGN_COMPLETED", "{method}");
    }
    assert_eq!(deadline_of(&base, &id), kept);
    let missing = deadline_request(&base, "PUT", &json!(9999), Some(1), &valid);
    assert_eq!(missing.status(), 404);
    restarted.stop();
}

#[test]
fn delivery_progress_neither_blocks_nor_overwrites_a_deadline_change() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &[]);
    let smtp = probe_many(1);
    let body = resources(&base, &smtp.address);
    let id = post(&base, "/api/campaigns/", &body)["id"].clone();
    let set = |revision, date: &str| {
        deadline_request(
            &base,
            "PUT",
            &id,
            Some(revision),
            &json!({"complete_by_date":date}),
        )
        .status()
    };
    // The worker is in the middle of submitting the email when the operator saves.
    smtp.received.recv().unwrap();
    assert_eq!(set(1, "2035-01-01T00:00:00Z"), 200);
    smtp.reply.send(Some("250 Accepted\r\n")).unwrap();
    wait_state(&base, id.as_i64().unwrap(), "accepted");
    smtp.thread.join().unwrap();
    // Sending changed the status and results, not what the operator last confirmed.
    assert_eq!(deadline_of(&base, &id), (json!("2035-01-01T00:00:00Z"), 2));
    assert_eq!(set(2, "2036-01-01T00:00:00Z"), 200);
    process.stop();
}
