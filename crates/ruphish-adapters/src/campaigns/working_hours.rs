//! Stored working hours: one JSON value per campaign, or NULL when sending is unrestricted.
use ruphish_application::{
    campaign::working_hours::{Definition, WorkingHours},
    datetime,
    resources::Error,
};
use std::{collections::BTreeSet, sync::Mutex};

pub(crate) fn encode(hours: Option<&WorkingHours>) -> Result<Option<String>, Error> {
    hours
        .map(|hours| serde_json::to_string(&Definition::from(hours)))
        .transpose()
        .map_err(|_| Error::Internal)
}

/// Reject damaged values: treating them as absent would lift the restriction.
pub(crate) fn decode(stored: Option<String>) -> Result<Option<WorkingHours>, Error> {
    stored
        .map(|value| {
            serde_json::from_str::<Definition>(&value)
                .map_err(|_| Error::Internal)?
                .policy()
                .map_err(|_| Error::Internal)
        })
        .transpose()
}

/// Campaigns that must wait, given the stored hours of every campaign with due work.
pub(crate) fn closed(campaigns: Vec<(i64, String)>, now: i64) -> Result<Vec<i64>, Error> {
    let mut closed = Vec::new();
    for (campaign, stored) in campaigns {
        if !permits(campaign, Some(stored), now)? {
            closed.push(campaign);
        }
    }
    Ok(closed)
}

/// Whether a campaign may send now. Damaged hours hold only their own campaign: an error would
/// stop delivery for every other one.
pub(crate) fn permits(campaign: i64, stored: Option<String>, now: i64) -> Result<bool, Error> {
    let now = datetime::from_seconds(now).map_err(|_| Error::Internal)?;
    Ok(match decode(stored) {
        Ok(hours) => hours.is_none_or(|hours| hours.contains(now)),
        Err(_) => {
            warn_damaged(campaign);
            false
        }
    })
}

/// The queue is polled continuously, so report each held campaign once per process.
fn warn_damaged(campaign: i64) {
    static REPORTED: Mutex<BTreeSet<i64>> = Mutex::new(BTreeSet::new());
    if REPORTED.lock().is_ok_and(|mut ids| ids.insert(campaign)) {
        tracing::warn!(
            campaign,
            "Holding a campaign because its stored working hours are damaged"
        );
    }
}
