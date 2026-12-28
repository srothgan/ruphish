//! Changing and applying the completion deadline of a launched campaign.
use super::{CampaignHeader, CampaignStatus, Schedule};
use crate::{
    datetime,
    resources::{Error, require_revision},
};

/// Completion of campaigns by the server once their deadline has passed.
#[async_trait::async_trait]
pub trait Completion: Send + Sync {
    /// Complete at most one unfinished campaign whose stored deadline is at or before `now`, with
    /// the same effects as an operator's completion. Returns its identity, or none when nothing is
    /// due. A campaign that another transaction is changing is left for a later call.
    async fn complete_due(&self, now: i64) -> Result<Option<i64>, Error>;
}

/// Decide a change inside the transaction that applies it. Removal needs no valid schedule.
pub fn validate(
    current: &CampaignHeader,
    revision: Option<i64>,
    complete_by: Option<i64>,
    now: i64,
) -> Result<(), Error> {
    if current.status == CampaignStatus::Completed {
        return Err(Error::CampaignCompleted);
    }
    require_revision(current.revision, revision)?;
    if complete_by.is_none() {
        return Ok(());
    }
    Schedule {
        launch: stored(&current.launch)?,
        send_by: stored(&current.send_by)?,
        complete_by,
        working_hours: current.working_hours.clone(),
    }
    .validation(now)
    .finish()?;
    Ok(())
}

/// Imported campaigns may lack a time or hold the zero time instead.
fn stored(value: &str) -> Result<Option<i64>, Error> {
    if value.is_empty() {
        return Ok(None);
    }
    let time = datetime::parse_stored(value).map_err(|_| Error::Internal)?;
    Ok((time != datetime::ZERO_TIMESTAMP).then(|| time.as_second()))
}
