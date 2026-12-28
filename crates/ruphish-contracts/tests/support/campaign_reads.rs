use super::*;
use serde_json::{Value, json};

fn snapshots() -> Value {
    serde_json::from_str(include_str!("../campaign-read-snapshots.json")).unwrap()
}

/// The same snapshot as a pseudonymous campaign fills it.
fn pseudonymous(kind: &str) -> Value {
    let shown =
        json!({"reference":"a".repeat(32),"label":"participant-1@pseudonymous.invalid","name":""});
    let mut value = snapshots()[kind].clone();
    for rows in ["participants", "items", "events"] {
        for row in value
            .get_mut(rows)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if !row["participant"].is_null() {
                row["participant"] = shown.clone();
            }
        }
    }
    value
}

#[test]
fn both_reporting_modes_are_read_through_one_shape() {
    for value in [snapshots()["analysis"].clone(), pseudonymous("analysis")] {
        let decoded: Results = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(&decoded).unwrap(), value);
    }
    for mut value in [snapshots()["delivery"].clone(), pseudonymous("delivery")] {
        let decoded: Delivery = serde_json::from_value(value.clone()).unwrap();
        let encoded = serde_json::to_value(&decoded).unwrap();
        assert_eq!(encoded["items"], value["items"]);
        // A pseudonymous attempt has no message identifier, and says so.
        value["items"][0]["attempts"][0]["message_id"] = Value::Null;
        assert!(serde_json::from_value::<Delivery>(value.clone()).is_ok());
        let attempt = value["items"][0]["attempts"][0].as_object_mut().unwrap();
        attempt.remove("message_id");
        assert!(serde_json::from_value::<Delivery>(value).is_err());
    }
}

#[test]
fn a_participant_is_complete_and_selected_by_a_canonical_reference() {
    let fixture = snapshots()["analysis"].clone();
    for field in ["reference", "label", "name"] {
        let mut broken = fixture.clone();
        let participant = broken["participants"][0]["participant"].as_object_mut();
        participant.unwrap().remove(field);
        assert!(
            serde_json::from_value::<Results>(broken).is_err(),
            "missing {field}"
        );
    }
    for reference in [json!("ada@example.test"), json!("A".repeat(32)), json!(1)] {
        let mut broken = fixture.clone();
        broken["participants"][0]["participant"]["reference"] = reference;
        assert!(serde_json::from_value::<Results>(broken).is_err());
    }
    // Imported history that matched no single recipient names an address and selects nobody.
    let mut unmatched = fixture.clone();
    unmatched["events"][0]["participant"]["reference"] = Value::Null;
    let decoded: Results = serde_json::from_value(unmatched).unwrap();
    let shown = decoded.events[0].participant.as_ref().unwrap();
    assert_eq!(shown.reference, None);
    let mut missing = fixture;
    missing["events"][0]
        .as_object_mut()
        .unwrap()
        .remove("participant");
    assert!(serde_json::from_value::<Results>(missing).is_err());
}

#[test]
fn incomplete_campaign_snapshots_are_errors_instead_of_empty_lists_or_zero_metrics() {
    let fixture = snapshots();
    assert_eq!(
        serde_json::from_value::<Directory>(fixture["directory"].clone())
            .unwrap()
            .items
            .len(),
        4
    );
    assert_eq!(
        serde_json::from_value::<Results>(fixture["analysis"].clone())
            .unwrap()
            .progression
            .values(),
        [1, 1, 1, 1, 0]
    );
    for kind in ["directory", "delivery", "analysis"] {
        for key in fixture[kind].as_object().unwrap().keys() {
            let mut broken = fixture[kind].clone();
            broken.as_object_mut().unwrap().remove(key);
            let rejected = match kind {
                "directory" => serde_json::from_value::<Directory>(broken).is_err(),
                "delivery" => serde_json::from_value::<Delivery>(broken).is_err(),
                _ => serde_json::from_value::<Results>(broken).is_err(),
            };
            assert!(rejected, "{kind}.{key}");
        }
    }
    let mut broken = fixture["analysis"].clone();
    broken["progression"] = json!([1, 1]);
    assert!(serde_json::from_value::<Results>(broken).is_err());
    let mut broken = fixture["analysis"].clone();
    broken["participants"][0]
        .as_object_mut()
        .unwrap()
        .remove("counts");
    assert!(serde_json::from_value::<Results>(broken).is_err());
}

#[test]
fn sparse_counts_and_explicit_empty_pages_remain_valid() {
    let fixture = snapshots();
    let delivery: Delivery = serde_json::from_value(fixture["delivery"].clone()).unwrap();
    assert_eq!(
        delivery
            .counts
            .get(&ruphish_domain::campaign::DeliveryState::Accepted),
        Some(&1)
    );
    assert!(
        !delivery
            .counts
            .contains_key(&ruphish_domain::campaign::DeliveryState::Failed)
    );
    let empty: Directory = serde_json::from_value(json!({"items":[],"next_after":null})).unwrap();
    assert!(empty.items.is_empty());
    assert!(empty.next_after.is_none());
    let mut value = fixture["analysis"].clone();
    value["progression"] = json!({"accepted":0,"opened":0,"clicked":0,"submitted":0,"reported":0});
    assert_eq!(
        serde_json::from_value::<Results>(value)
            .unwrap()
            .progression
            .values(),
        [0; 5]
    );
}

#[test]
fn draft_null_selections_are_distinct_from_missing_read_fields() {
    let value = json!({"created_at":null,"created_by":null,"edited_by":null,"edited_at":null,"id":1, "revision":1,"step":0,"created":null,"modified":null,"campaign_id":null,"status":"draft", "configuration":{"name":"","url":"","selection":{"groups":[],"template":{"id":0},"page":{"id":0},"smtp":{"id":0}},"policy":null,"launch_local":null,"send_by_local":null,"complete_by_local":null,"working_hours":null,"reporting_mode":"identified"}});
    assert!(serde_json::from_value::<Draft>(value.clone()).is_ok());
    for key in [
        "name",
        "url",
        "selection",
        "policy",
        "launch_local",
        "send_by_local",
        "complete_by_local",
        "working_hours",
        "reporting_mode",
    ] {
        let mut broken = value.clone();
        broken["configuration"].as_object_mut().unwrap().remove(key);
        assert!(serde_json::from_value::<Draft>(broken).is_err(), "{key}");
    }
}

#[test]
fn saved_draft_structure_is_complete_even_when_values_are_unfinished() {
    use ruphish_domain::campaign::draft::Configuration as Input;
    // Incomplete writes are legitimate; confirmed reads must spell out their defaults.
    let input: Input = serde_json::from_value(json!({})).unwrap();
    assert!(serde_json::from_value::<draft::Configuration>(json!({})).is_err());
    assert_eq!(
        serde_json::to_value(draft::Configuration::from(&input)).unwrap(),
        json!({"name":"","url":"","selection":{"groups":[],"template":{"id":0},"page":{"id":0},"smtp":{"id":0}},"policy":null,"launch_local":null,"send_by_local":null,"complete_by_local":null,"working_hours":null,"reporting_mode":"identified"})
    );
    let saved = json!({
        "name":"", "url":"", "selection":{"groups":[{"id":0}],"template":{"id":0},"page":{"id":0},"smtp":{"id":0}},
        "policy":{"track_opens":true,"redirect_url":"","learning_page_id":7},
        "launch_local":{"local":"","time_zone":"Europe/Berlin"},
        "send_by_local":{"local":"2035-01-02T12:00","time_zone":""},
        "complete_by_local":{"local":"2035-01-09T12:00","time_zone":""},
        "working_hours":{"weekdays":["friday","monday"],"opens":"","closes":"17:00","time_zone":""},
        "reporting_mode":"pseudonymous"
    });
    let input: Input = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(draft::Configuration::from(&input)).unwrap(),
        saved
    );
    let confirmed: draft::Configuration = serde_json::from_value(saved.clone()).unwrap();
    // This is the editor boundary: complete reads remain usable as unfinished input.
    let reopened: Input = serde_json::from_value(serde_json::to_value(confirmed).unwrap()).unwrap();
    assert_eq!(reopened, input);
    let mut unresolved = saved.clone();
    unresolved["policy"] = json!({"track_opens":false,"redirect_url":null});
    let input: Input = serde_json::from_value(unresolved.clone()).unwrap();
    assert!(input.validate());
    let confirmed = serde_json::to_value(draft::Configuration::from(&input)).unwrap();
    assert_eq!(confirmed, unresolved);
    assert!(serde_json::from_value::<draft::Configuration>(confirmed).is_ok());
    for (object, field) in [
        ("", "reporting_mode"),
        ("/selection", "groups"),
        ("/selection", "template"),
        ("/selection", "page"),
        ("/selection", "smtp"),
        ("/selection/groups/0", "id"),
        ("/selection/template", "id"),
        ("/selection/page", "id"),
        ("/selection/smtp", "id"),
        ("/policy", "redirect_url"),
        ("/policy", "track_opens"),
        ("/launch_local", "local"),
        ("/launch_local", "time_zone"),
        ("/send_by_local", "local"),
        ("/send_by_local", "time_zone"),
        ("/complete_by_local", "local"),
        ("/complete_by_local", "time_zone"),
        ("/working_hours", "weekdays"),
        ("/working_hours", "opens"),
        ("/working_hours", "closes"),
        ("/working_hours", "time_zone"),
    ] {
        let mut broken = saved.clone();
        broken
            .pointer_mut(object)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(field);
        assert!(
            serde_json::from_value::<draft::Configuration>(broken).is_err(),
            "{object}/{field}"
        );
    }
    for object in [
        "",
        "/selection",
        "/selection/groups/0",
        "/selection/template",
        "/policy",
        "/launch_local",
        "/send_by_local",
        "/complete_by_local",
        "/working_hours",
    ] {
        let mut broken = saved.clone();
        broken.pointer_mut(object).unwrap()["unexpected"] = json!(true);
        assert!(
            serde_json::from_value::<draft::Configuration>(broken).is_err(),
            "{object}"
        );
    }
}

#[test]
fn working_hours_spell_out_weekdays_and_reject_other_names() {
    use ruphish_domain::campaign::working_hours::Definition;
    let value = json!({"weekdays":["monday","tuesday","wednesday","thursday","friday","saturday","sunday"],"opens":"09:00","closes":"17:00","time_zone":"Europe/Berlin"});
    let decoded: Definition = serde_json::from_value(value.clone()).unwrap();
    let canonical = Definition::from(&decoded.policy().unwrap());
    assert_eq!(serde_json::to_value(canonical).unwrap(), value);
    for weekday in [json!("Monday"), json!("mon"), json!(1), Value::Null] {
        let mut broken = value.clone();
        broken["weekdays"][0] = weekday;
        assert!(serde_json::from_value::<Definition>(broken).is_err());
    }
}

#[test]
fn named_metrics_and_classified_observations_reject_missing_or_unknown_values() {
    let fixture = snapshots()["analysis"].clone();
    let decoded: Results = serde_json::from_value(fixture.clone()).unwrap();
    let observed = [
        Some(1792415923),
        Some(1792416283),
        Some(1792416388),
        Some(1792416549),
        None,
    ];
    assert_eq!(decoded.first_observed.values(), observed);
    assert_eq!(decoded.last_observed.values(), observed);
    for field in ["accepted", "opened", "clicked", "submitted", "reported"] {
        let mut broken = fixture.clone();
        broken["totals"].as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<Results>(broken).is_err(),
            "missing {field}"
        );
        for times in ["first_observed", "last_observed"] {
            let mut broken = fixture.clone();
            broken[times].as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<Results>(broken).is_err(),
                "missing {times}.{field}"
            );
        }
    }
    for pointer in [
        "/status",
        "/participants/0/delivery",
        "/events/0/source",
        "/events/0/kind/value",
    ] {
        let mut broken = fixture.clone();
        *broken.pointer_mut(pointer).unwrap() = json!("unrecognized");
        assert!(
            serde_json::from_value::<Results>(broken).is_err(),
            "{pointer}"
        );
    }
    let mut missing_edited = fixture.clone();
    missing_edited["events"][0]
        .as_object_mut()
        .unwrap()
        .remove("edited");
    assert!(serde_json::from_value::<Results>(missing_edited).is_err());
    for edited in [json!(false), json!(true)] {
        let mut value = fixture.clone();
        value["events"][0]["edited"] = edited.clone();
        let decoded: Results = serde_json::from_value(value).unwrap();
        assert_eq!(json!(decoded.events[0].edited), edited);
    }
    for invalid in [Value::Null, json!(0), json!("false")] {
        let mut value = fixture.clone();
        value["events"][0]["edited"] = invalid;
        assert!(serde_json::from_value::<Results>(value).is_err());
    }
    for present in [Value::Null, json!(false), json!(true)] {
        let mut value = fixture.clone();
        value["events"][0]["username_present"] = present.clone();
        let decoded: Results = serde_json::from_value(value).unwrap();
        assert_eq!(json!(decoded.events[0].username_present), present);
    }
    for invalid in [json!("entered-user"), json!(1), json!({"value":"private"})] {
        let mut value = fixture.clone();
        value["events"][0]["username_present"] = invalid;
        assert!(serde_json::from_value::<Results>(value).is_err());
    }
    let mut imported = fixture;
    imported["events"][0]["kind"] = json!({"type":"historical","value":"Proxied request"});
    let value: Results = serde_json::from_value(imported).unwrap();
    assert_eq!(
        value.events[0].kind,
        ruphish_domain::events::RecordedKind::Historical("Proxied request".into())
    );
}

#[test]
fn lifecycle_transport_and_history_states_cannot_be_interchanged() {
    let fixture = snapshots();
    for (pointer, invalid) in [
        ("/campaign/status", "draft"),
        ("/campaign/status", "accepted"),
        ("/items/0/state", "Completed"),
        ("/items/0/state", "historical"),
        ("/items/0/state", "abandoned"),
    ] {
        let mut value = fixture["delivery"].clone();
        *value.pointer_mut(pointer).unwrap() = json!(invalid);
        assert!(
            serde_json::from_value::<Delivery>(value).is_err(),
            "{pointer}: {invalid}"
        );
    }
    let mut value = fixture["delivery"].clone();
    value["counts"]["invented"] = json!(1);
    assert!(serde_json::from_value::<Delivery>(value).is_err());
    for (kind, status, valid) in [
        ("draft", "draft", true),
        ("draft", "launched", true),
        ("campaign", "Completed", true),
        ("campaign", "Emails Sent", true),
        ("draft", "Completed", false),
        ("draft", "Draft", false),
        ("draft", "Launched", false),
        ("campaign", "draft", false),
        ("invented", "draft", false),
    ] {
        let mut value = fixture["directory"]["items"][0].clone();
        value["kind"] = json!(kind);
        value["status"] = json!(status);
        assert_eq!(
            serde_json::from_value::<DirectoryRow>(value).is_ok(),
            valid,
            "{kind}: {status}"
        );
    }
    use ruphish_domain::campaign::AttemptState;
    assert_eq!(
        serde_json::from_value::<AttemptState>(json!("abandoned")).unwrap(),
        AttemptState::Abandoned
    );
    assert!(serde_json::from_value::<AttemptState>(json!("ready")).is_err());
    // Every recipient has a delivery state; neither null nor absence is accepted.
    let mut value = fixture["analysis"].clone();
    let mut null = value.clone();
    null["participants"][0]["delivery"] = Value::Null;
    assert!(serde_json::from_value::<Results>(null).is_err());
    value["participants"][0]
        .as_object_mut()
        .unwrap()
        .remove("delivery");
    assert!(serde_json::from_value::<Results>(value).is_err());
}
