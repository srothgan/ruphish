//! Changing the completion deadline of a launched campaign.
use super::{CampaignHeader, CampaignStatus, Schedule};
use crate::{
    datetime,
    resources::{Error, require_revision},
};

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
