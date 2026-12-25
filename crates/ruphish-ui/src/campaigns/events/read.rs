//! Reading one participant's correctable events, wherever reporting shows that participant.
use crate::api::client::Api;
use crate::api::error::ApiError;
use crate::campaigns::delivery::history::History;
use ruphish_contracts::campaign::reads::ParticipantHistory;
use serde_json::{Value, json};

/// The pages one request reads, taken from the history that began it.
pub(crate) struct Pages {
    before: Option<i64>,
    newest: Option<i64>,
    loaded: Vec<i64>,
}
impl Pages {
    /// A refresh also revalidates already loaded pages by their saved IDs, so a burst of new
    /// observations cannot turn it into an unbounded history walk.
    pub fn new(history: &History, before: Option<i64>, older: bool) -> Self {
        let loaded = if older {
            Vec::new()
        } else {
            history
                .events
                .keys()
                .rev()
                .copied()
                .collect::<Vec<_>>()
                .chunks(100)
                .filter_map(|page| page.first().and_then(|id| id.checked_add(1)))
                .collect()
        };
        Self {
            before,
            newest: history.events.last_key_value().map(|(id, _)| *id),
            loaded,
        }
    }
}

/// Events in the shape `History::finish` merges.
pub(crate) async fn events(
    api: Api,
    campaign: &str,
    participant: &str,
    pages: Pages,
) -> Result<Value, ApiError> {
    let path = format!("/api/campaigns/{campaign}/participants/{participant}/events");
    let read = async |cursor: Option<i64>| {
        let before = cursor
            .map(|cursor| format!("?before={cursor}"))
            .unwrap_or_default();
        let read: ParticipantHistory = api.read(&format!("{path}{before}")).await?;
        if read.participant != participant {
            return Err(api.invalid_read_err());
        }
        Ok(read)
    };
    let newest = read(pages.before).await?;
    let mut events = newest.events;
    let gap = events
        .iter()
        .map(|e| e.id)
        .min()
        .zip(pages.newest)
        .is_some_and(|(oldest, previous)| oldest > previous);
    for cursor in pages.loaded {
        events.extend(read(Some(cursor)).await?.events);
    }
    Ok(json!({
        "events": events,
        "next_event": newest.next_event,
        "refresh_event_gap": gap,
    }))
}
