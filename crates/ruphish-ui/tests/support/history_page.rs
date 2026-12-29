//! A confirmed history page as the server returns it.
use ruphish_contracts::campaign::reads::{Attempt, HistoryEvent};
use ruphish_ui::campaigns::delivery::history::Page;
use serde_json::json;

/// Event 9, a submission at the given revision.
pub fn event(revision: i64) -> HistoryEvent {
    let time = "2026-10-01T00:00:00Z";
    serde_json::from_value(json!({
        "id":9,"time":time,"at":32,"message":"Submitted Data","details":"",
        "record":{"id":9,"revision":revision,"edited":false,"source":"public","client":null,
            "current":{"time":time,"kind":{"type":"known","value":"form_submitted"},"presence":{}}}
    }))
    .unwrap()
}
fn attempt() -> Attempt {
    serde_json::from_value(json!({
        "generation":3,"started":30,"finished":31,"state":"accepted","stage":"",
        "smtp_code":null,"message_id":null
    }))
    .unwrap()
}
/// Event 9 and the accepted attempt 3, with more of both to load.
pub fn page() -> Page {
    Page {
        attempts: vec![attempt()],
        events: vec![event(0)],
        next_attempt: Some(3),
        next_event: Some(9),
        ..Default::default()
    }
}
