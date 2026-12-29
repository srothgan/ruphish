//! Recipient expansion survives table refresh; history merges only confirmed responses.
use crate::api::error::ApiError;
use ruphish_contracts::campaign::reads::{Attempt, HistoryEvent};
use std::collections::BTreeMap;

/// Where an older page continues in each stream; a stream without a cursor is fully loaded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursors {
    /// Exclusive bound for older delivery attempts.
    pub attempt: Option<i64>,
    /// Exclusive bound for older participant events.
    pub event: Option<i64>,
}

/// The records of one request, with the continuations of the streams it read.
#[derive(Default)]
pub struct Page {
    /// Delivery attempts in any order.
    pub attempts: Vec<Attempt>,
    /// Participant events in any order.
    pub events: Vec<HistoryEvent>,
    /// Exclusive cursor for older attempts.
    pub next_attempt: Option<i64>,
    /// Exclusive cursor for older events.
    pub next_event: Option<i64>,
    /// New events do not reach back to the ones shown before.
    pub event_gap: bool,
}

#[derive(Clone, Default)]
/// Confirmed history and the request currently owned by one expanded recipient.
pub struct History {
    /// User-controlled expansion, independent of table refresh.
    pub open: bool,
    /// Latest current request failure; confirmed records remain available.
    pub error: Option<String>,
    /// Attempts indexed by their persistent generation.
    pub attempts: BTreeMap<i64, Attempt>,
    /// Sanitized events indexed by their persistent ID.
    pub events: BTreeMap<i64, HistoryEvent>,
    /// Exclusive cursor for older attempts, absent at the beginning of history.
    pub next_attempt: Option<i64>,
    /// Exclusive cursor for older events, absent at the beginning of history.
    pub next_event: Option<i64>,
    sequence: u64,
    active: Option<(u64, bool)>,
    initialized: bool,
    older_loaded: bool,
    /// Retry the failed direction without discarding loaded pages.
    pub retry_older: bool,
}
impl History {
    /// A confirmed write supersedes any history response begun before that write.
    pub fn invalidate_reads(&mut self) {
        self.active = None;
        self.sequence += 1;
    }

    /// Whether an initial history read has completed successfully.
    pub fn has_loaded(&self) -> bool {
        self.initialized
    }

    /// Whether this expansion currently owns an in-flight request.
    pub fn loading(&self) -> bool {
        self.active.is_some()
    }
    /// Closing invalidates pending responses; reopening permits fresh validation.
    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.error = None;
        }
        if !self.open {
            self.active = None;
        }
    }
    /// Start a bounded request, suppressing parallel loads for this recipient. The newest pages
    /// have no cursors.
    pub fn begin(&mut self, older: bool) -> Option<(u64, Cursors)> {
        if !self.open
            || self.loading()
            || (older && self.next_attempt.is_none() && self.next_event.is_none())
        {
            return None;
        }
        self.sequence += 1;
        self.active = Some((self.sequence, older));
        self.retry_older = older;
        self.error = None;
        let cursors = if older {
            Cursors {
                attempt: self.next_attempt,
                event: self.next_event,
            }
        } else {
            Cursors::default()
        };
        Some((self.sequence, cursors))
    }
    /// Accept current responses before changing records, cursors or failure state.
    pub fn finish(&mut self, request: u64, result: Result<Page, ApiError>) {
        let Some((active, older)) = self.active else {
            return;
        };
        if active != request || !self.open {
            return;
        }
        self.active = None;
        let page = match result {
            Ok(page) => page,
            Err(e) => {
                if e.is_terminal() {
                    self.events.clear();
                    self.attempts.clear();
                    self.next_event = None;
                    self.next_attempt = None;
                    self.initialized = false;
                    self.older_loaded = false;
                    self.retry_older = false;
                }
                self.error = Some(e.message);
                return;
            }
        };
        // If a fresh page no longer overlaps loaded history, resume from its
        // boundary so a burst of new records cannot leave an invisible gap.
        fn disjoint<T>(oldest: Option<i64>, loaded: &BTreeMap<i64, T>) -> bool {
            let newest = loaded.last_key_value().map(|(id, _)| *id);
            oldest
                .zip(newest)
                .is_some_and(|(oldest, newest)| oldest > newest)
        }
        let oldest_attempt = page.attempts.iter().map(|a| a.generation).min();
        let oldest_event = page.events.iter().map(|e| e.id).min();
        let attempt_gap = !older && disjoint(oldest_attempt, &self.attempts);
        let event_gap = !older && (page.event_gap || disjoint(oldest_event, &self.events));
        if !older {
            self.events.clear();
        }
        for attempt in page.attempts {
            if older {
                self.attempts.entry(attempt.generation).or_insert(attempt);
            } else {
                self.attempts.insert(attempt.generation, attempt);
            }
        }
        for event in page.events {
            let shown = self.events.get(&event.id);
            if shown.is_none_or(|shown| event.record.revision >= shown.record.revision) {
                self.events.insert(event.id, event);
            }
        }
        if older || !self.initialized || !self.older_loaded {
            self.next_attempt = page.next_attempt;
            self.next_event = page.next_event;
        } else {
            if attempt_gap && page.next_attempt.is_some() {
                self.next_attempt = page.next_attempt;
            }
            if event_gap && page.next_event.is_some() {
                self.next_event = page.next_event;
            }
        }
        self.initialized = true;
        self.older_loaded |= older;
    }
}

/// Consistent semantic colors for state labels and timeline markers.
pub fn tone(state: &str) -> &'static str {
    match state {
        "accepted" => "success",
        "failed" | "blocked" => "failure",
        "unknown" | "retry" => "warning",
        _ => "neutral",
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// An event or attempt with the given values, completed by unremarkable ones.
    fn complete<T: serde::de::DeserializeOwned>(mut defaults: Value, values: &Value) -> T {
        for (key, value) in values.as_object().unwrap() {
            if key == "record" {
                for (key, value) in value.as_object().unwrap() {
                    defaults["record"][key] = value.clone();
                }
            } else {
                defaults[key] = value.clone();
            }
        }
        serde_json::from_value(defaults).unwrap()
    }
    fn event(values: &Value) -> HistoryEvent {
        let defaults = json!({"id":0,"time":"2026-10-01T00:00:00Z","at":null,"message":"Email Opened","details":"","record":{
            "id":values["id"],"revision":0,"edited":false,"source":"public","client":null,"current":{"time":"2026-10-01T00:00:00Z","kind":{"type":"known","value":"email_opened"},"presence":{}}}});
        complete(defaults, values)
    }
    fn attempt(values: &Value) -> Attempt {
        let defaults = json!({"generation":0,"started":1,"finished":null,"state":"accepted","stage":"","smtp_code":null,"message_id":null});
        complete(defaults, values)
    }
    fn page(values: Value) -> Page {
        let rows = |key: &str| values[key].as_array().cloned().unwrap_or_default();
        Page {
            attempts: rows("attempts").iter().map(attempt).collect(),
            events: rows("events").iter().map(event).collect(),
            next_attempt: values["next_attempt"].as_i64(),
            next_event: values["next_event"].as_i64(),
            event_gap: values["event_gap"] == true,
        }
    }
    #[test]
    fn obsolete_terminal_failures_cannot_erase_a_confirmed_edit_or_new_request() {
        for status in [401, 403, 404] {
            let mut history = History::default();
            history.toggle();
            let (initial, _) = history.begin(false).unwrap();
            history.finish(
                initial,
                Ok(page(json!({
                    "events":[{"id":5,"record":{"revision":0}}],
                    "attempts":[{"generation":2,"state":"accepted"}],
                    "next_event":5,"next_attempt":2
                }))),
            );
            let (stale, _) = history.begin(false).unwrap();
            // Same mounted history: the event-edit acknowledgement invalidates reads.
            history.invalidate_reads();
            history
                .events
                .insert(5, event(&json!({"id":5,"record":{"revision":1}})));
            let (current, _) = history.begin(true).unwrap();
            history.finish(
                stale,
                Err(ApiError::http(status, String::new(), "Obsolete".into())),
            );
            assert_eq!(history.events[&5].record.revision, 1);
            assert_eq!(history.attempts[&2].state.as_str(), "accepted");
            assert_eq!(history.next_event, Some(5));
            assert_eq!(history.next_attempt, Some(2));
            assert!(history.loading());
            assert!(history.error.is_none());
            assert!(history.has_loaded());
            history.finish(
                current,
                Err(ApiError::http(503, String::new(), "Retry".into())),
            );
            assert_eq!(history.error.as_deref(), Some("Retry"));
            assert_eq!(history.events.len(), 1);
            assert_eq!(history.attempts.len(), 1);
            assert_eq!(history.next_event, Some(5));
            assert_eq!(history.next_attempt, Some(2));
            assert!(history.retry_older);
            let (current, _) = history.begin(true).unwrap();
            history.finish(
                current,
                Err(ApiError::http(status, String::new(), "Current".into())),
            );
            assert!(history.events.is_empty());
            assert!(history.attempts.is_empty());
            assert!(history.next_event.is_none());
            assert!(history.next_attempt.is_none());
            assert!(!history.has_loaded());
            assert!(!history.loading());
            assert!(!history.retry_older);
            assert_eq!(history.error.as_deref(), Some("Current"));
            assert!(history.open);
        }
    }

    #[test]
    fn confirmed_writes_invalidate_old_reads_and_refresh_removes_deleted_rows() {
        let mut history = History::default();
        history.toggle();
        let (r, _) = history.begin(false).unwrap();
        history.finish(
            r,
            Ok(page(
                json!({"events":[{"id":5,"record":{"revision":0}}],"next_event":5}),
            )),
        );
        let (r, _) = history.begin(true).unwrap();
        history.finish(
            r,
            Ok(page(
                json!({"events":[{"id":1,"record":{"revision":0}}],"next_event":null}),
            )),
        );
        let (stale, _) = history.begin(false).unwrap();
        history.invalidate_reads();
        history.events.insert(
            5,
            event(&json!({"id":5,"record":{"revision":1,"edited":true}})),
        );
        history.finish(
            stale,
            Ok(page(json!({"events":[{"id":5,"record":{"revision":0}}]}))),
        );
        assert_eq!(history.events[&5].record.revision, 1);
        assert!(history.events.contains_key(&1));
        let (r, _) = history.begin(false).unwrap();
        history.finish(r, Ok(page(json!({"events":[{"id":5,"record":{"revision":1,"edited":true}}],"next_event":null}))));
        assert!(!history.events.contains_key(&1));
        assert!(history.events[&5].record.edited);
    }
    #[test]
    fn expansion_refresh_retry_and_older_pages_preserve_confirmed_history() {
        let mut h = History::default();
        assert!(h.begin(false).is_none());
        h.toggle();
        let (first, _) = h.begin(false).unwrap();
        assert!(h.begin(false).is_none());
        h.finish(first,Ok(page(json!({"attempts":[{"generation":2,"state":"submitting"}],"events":[{"id":102}],"next_event":102,"next_attempt":2}))));
        let (old, cursors) = h.begin(true).unwrap();
        assert_eq!(
            cursors,
            Cursors {
                attempt: Some(2),
                event: Some(102)
            }
        );
        h.finish(old, Err(ApiError::local("Connection failed".into())));
        assert!(h.open);
        assert_eq!(h.events.len(), 1);
        assert!(h.retry_older);
        let (retry, _) = h.begin(true).unwrap();
        h.finish(retry,Ok(page(json!({"attempts":[{"generation":1,"state":"retry"}],"events":[{"id":1}],"next_event":null,"next_attempt":null}))));
        let (refresh, _) = h.begin(false).unwrap();
        h.finish(refresh,Ok(page(json!({"attempts":[{"generation":2,"state":"accepted"}],"events":[{"id":103},{"id":102},{"id":1}],"next_event":102,"next_attempt":2}))));
        assert_eq!(h.attempts.len(), 2);
        assert_eq!(h.attempts[&2].state.as_str(), "accepted");
        assert_eq!(h.events.len(), 3);
        assert!(h.next_event.is_none());
        let (stale, _) = h.begin(false).unwrap();
        h.toggle();
        h.toggle();
        let (current, _) = h.begin(false).unwrap();
        h.finish(stale, Err(ApiError::local("Stale failure".into())));
        assert!(h.loading());
        assert!(h.error.is_none());
        h.finish(current, Err(ApiError::local("Current failure".into())));
        assert!(!h.loading());
        assert!(h.error.is_some());
        assert_eq!(h.events.len(), 3);
    }
    #[test]
    fn repeated_events_keep_individual_identities_and_occurrence_times() {
        let mut h = History::default();
        h.toggle();
        let (request, _) = h.begin(false).unwrap();
        h.finish(request, Ok(page(json!({"events":[{"id":1,"at":32,"message":"Clicked Link"},{"id":2,"at":32,"message":"Clicked Link"}]}))));
        assert_eq!(h.events.len(), 2);
        assert_eq!(h.events[&1].at, Some(32));
        assert_eq!(h.events[&2].at, Some(32));
    }

    #[test]
    fn a_refresh_burst_reopens_pagination_instead_of_hiding_a_history_gap() {
        let mut h = History::default();
        h.toggle();
        let (r, _) = h.begin(false).unwrap();
        h.finish(r, Ok(page(json!({"events":[{"id":2}],"next_event":2}))));
        let (r, _) = h.begin(true).unwrap();
        h.finish(r, Ok(page(json!({"events":[{"id":1}],"next_event":null}))));
        assert!(h.next_event.is_none());
        let (r, _) = h.begin(false).unwrap();
        h.finish(
            r,
            Ok(page(json!({"events":[{"id":105},{"id":104},{"id":2},{"id":1}],"event_gap":true,"next_event":104}))),
        );
        assert_eq!(h.next_event, Some(104));
        let (r, q) = h.begin(true).unwrap();
        assert_eq!(
            q,
            Cursors {
                attempt: None,
                event: Some(104)
            }
        );
        h.finish(
            r,
            Ok(page(json!({"events":[{"id":103},{"id":2}],"next_event":2}))),
        );
        assert!(h.events.contains_key(&1));
        assert!(h.events.contains_key(&103));
        assert_eq!(h.events.len(), 5);
    }
}
