//! The demo dispatcher must satisfy real consumers, not a second set of invented schemas.
#![cfg(all(feature = "demo", not(target_arch = "wasm32")))]
#![allow(clippy::expect_used, reason = "Test setup and contract assertions")]

use ruphish_contracts::auth;
use ruphish_contracts::campaign::reads as campaign_reads;
use ruphish_contracts::campaign::workflow as campaign_workflow;
use ruphish_contracts::domains;
use ruphish_contracts::integrations;
use ruphish_contracts::overview;
use ruphish_contracts::resources;
use ruphish_contracts::resources::details as resource_details;
use ruphish_contracts::settings;
use ruphish_contracts::starter_templates;
use serde::de::DeserializeOwned;
use serde_json::Value;

fn decode<T: DeserializeOwned>(values: &Value, path: &str) {
    let result = serde_json::from_value::<T>(values[path].clone());
    assert!(
        result.is_ok(),
        "{path}: {}",
        result.err().expect("decode failure")
    );
}

#[test]
fn demo_responses_decode_through_the_existing_contracts() {
    let script =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../demo/contract-samples.mjs");
    let output = std::process::Command::new("node")
        .arg(script)
        .output()
        .expect("Node is required for demo contract tests");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let values: Value = serde_json::from_slice(&output.stdout).expect("synthetic responses");
    // Follow the initial format through demo CSV review into the real creation draft.
    use ruphish_ui::resources::imports::preparation::ImportError;
    use ruphish_ui::resources::imports::preparation::initial_format;
    use ruphish_ui::resources::imports::preparation::prepare_creation;
    let reviews = values["csv_reviews"]
        .as_array()
        .expect("CSV workflow responses");
    let imported = prepare_creation("groups", initial_format("groups"), reviews[0].clone())
        .expect("downloaded template populates the default group import");
    assert_eq!(imported.fields["targets"][0]["email"], "alex@example.test");
    assert_eq!(
        imported.fields["targets"]
            .as_array()
            .expect("targets")
            .len(),
        2
    );
    assert!(imported.review.ready());
    let mut rejected = prepare_creation("groups", initial_format("groups"), reviews[2].clone())
        .expect("partial import remains reviewable");
    assert_eq!(
        rejected.fields["targets"]
            .as_array()
            .expect("unique targets")
            .len(),
        1
    );
    assert_eq!(rejected.review.rejected_rows.len(), 2);
    assert!(!rejected.review.ready());
    rejected.review.acknowledged = true;
    assert!(rejected.review.ready());
    assert!(matches!(
        prepare_creation("groups", initial_format("groups"), reviews[4].clone()),
        Err(ImportError::NoValidRecipients)
    ));
    for family in ["templates", "pages", "learning-pages", "smtp"] {
        prepare_creation(
            family,
            initial_format(family),
            values[format!("/api/{family}/1")].clone(),
        )
        .expect("other resource imports still start with resource JSON");
        assert!(prepare_creation(family, initial_format(family), reviews[0].clone()).is_err());
    }
    decode::<auth::BrowserSession>(&values, "/auth/session");
    decode::<ruphish_contracts::profile_diagnostics::History>(&values, "/api/smtp/1/tests");
    decode::<overview::Snapshot>(&values, "/api/overview");
    decode::<overview::PostureResponse>(&values, "/api/overview/posture?window=30d");
    decode::<campaign_reads::Directory>(&values, "/api/campaigns/directory");
    decode::<campaign_reads::Delivery>(&values, "/api/campaigns/3/delivery");
    decode::<campaign_reads::Results>(&values, "/api/campaigns/3/results");
    decode::<campaign_reads::Attempts>(
        &values,
        &format!("/api/campaigns/3/delivery/{:032x}/attempts", 30001),
    );
    decode::<campaign_reads::ParticipantHistory>(
        &values,
        &format!("/api/campaigns/3/participants/{:032x}/events", 30001),
    );
    decode::<campaign_reads::Header>(&values, "/api/campaigns/6/context");
    decode::<campaign_reads::Delivery>(&values, "/api/campaigns/6/delivery");
    decode::<campaign_reads::Results>(&values, "/api/campaigns/6/results");
    decode::<campaign_workflow::Duplicate>(&values, "/api/campaigns/6/draft");
    assert_eq!(
        values["/api/campaigns/6/results"]["reporting_mode"],
        "pseudonymous"
    );
    decode::<campaign_reads::Draft>(&values, "/api/campaign-drafts/1");
    decode::<campaign_workflow::Review>(&values, "review");
    let scheduled: campaign_reads::Header =
        serde_json::from_value(values["/api/campaigns/4/context"].clone()).expect("campaign");
    let hours = scheduled.working_hours.expect("sample working hours");
    // The demo merges this rule's answer into its review. 2026-10-31 is a Saturday.
    let saturday = ruphish_domain::datetime::parse("2026-10-31T12:00:00Z").expect("instant");
    let review_schedule = |deadline: &str| {
        let times = serde_json::json!({
            "working_hours": hours,
            "complete_by_local": {"local": deadline, "time_zone": "UTC"},
        });
        ruphish_ui::campaigns::demo_schedule::review(&times.to_string(), saturday.as_second())
    };
    // The only email waits until Monday at 09:00.
    assert_eq!(review_schedule("2026-11-02T09:00"), None);
    let answer = review_schedule("2026-11-02T09:01").expect("valid sample schedule");
    let answer: serde_json::Map<String, Value> = serde_json::from_str(&answer).expect("answer");
    let mut review = values["review"].clone();
    review.as_object_mut().expect("review").extend(answer);
    let review: campaign_workflow::Review = serde_json::from_value(review).expect("review");
    assert_eq!(review.working_hours, Some(hours));
    assert_eq!(review.launch_date, saturday.as_second());
    let monday = ruphish_domain::datetime::parse("2026-11-02T09:00:00Z").expect("instant");
    assert_eq!(review.first_eligible_date, Some(monday.as_second()));
    assert_eq!(review.complete_by_date, Some(monday.as_second() + 60));
    for state in [
        "created_draft",
        "reopened_draft",
        "updated_draft",
        "launched_draft",
    ] {
        decode::<campaign_reads::Draft>(&values, state);
    }
    decode::<campaign_reads::Header>(&values, "launch");
    decode::<settings::Settings>(&values, "/api/settings");
    decode::<settings::ClosureResult>(&values, "closure");
    decode::<Vec<auth::UserSummary>>(&values, "/api/users/");
    decode::<auth::User>(&values, "/api/users/1");
    decode::<Vec<integrations::Webhook>>(&values, "/api/webhooks/");
    decode::<Vec<integrations::Mailbox>>(&values, "/api/reporting-mailboxes/");
    decode::<Vec<domains::Domain>>(&values, "/api/domains/");
    decode::<Vec<starter_templates::Summary>>(&values, "/api/starter-templates/");
    for row in values["/api/starter-templates/"]
        .as_array()
        .expect("catalog")
    {
        let id = row["id"].as_str().expect("catalog ID");
        decode::<starter_templates::Entry>(&values, &format!("/api/starter-templates/{id}"));
    }
    decode::<resources::GroupSummaries>(&values, "/api/groups/summary");
    for (family, kind) in [
        ("groups", resource_details::Kind::Group),
        ("templates", resource_details::Kind::Template),
        ("pages", resource_details::Kind::Page),
        ("learning-pages", resource_details::Kind::LearningPage),
        ("smtp", resource_details::Kind::Profile),
    ] {
        if family != "groups" {
            decode::<resources::ResourceSummaries>(&values, &format!("/api/{family}/summary"));
        }
        resource_details::decode(kind, values[format!("/api/{family}/1")].clone())
            .expect("complete resource detail");
    }
}
