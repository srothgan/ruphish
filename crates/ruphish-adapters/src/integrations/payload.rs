//! Participant-event webhook bodies, showing a participant as the campaign does.
//!
//! A body is built from stored state for every attempt, so queued jobs and retries follow the
//! campaign's mode without a second copy of any identity.
use ruphish_application::resources::Error;
use ruphish_domain::{
    events::client_info::Info,
    reporting::{Mode, ParticipantView},
};
use serde::Serialize;

/// Why a job cannot be sent when its campaign or participant state cannot be presented.
pub(crate) const UNPRESENTABLE: &str = "webhook_reporting_identity_invalid";

/// The closed body of one participant event.
#[derive(Serialize)]
pub(crate) struct Body {
    /// How the campaign refers to its participants.
    pub reporting_mode: Mode,
    /// Owning campaign.
    pub campaign_id: i64,
    /// Who the campaign shows; none for campaign-wide events.
    pub participant: Option<ParticipantView>,
    /// Recorded time.
    pub time: String,
    /// Recorded event name.
    pub message: String,
    /// Coarse request categories; none when unobserved or pseudonymous.
    pub client: Option<Info>,
    /// Sanitized string-encoded metadata.
    pub details: String,
}
impl Body {
    pub(crate) fn encode(&self) -> Result<Vec<u8>, Error> {
        serde_json::to_vec(self).map_err(|_| Error::Internal)
    }
}

/// Body construction for one provider connection. The invoking module supplies `db`, the
/// classification of a read failure.
macro_rules! repository {
    ($connection:ty, $postgres:expr) => {
        /// The body of `event`; [`Error::Internal`] when stored state cannot be presented in the
        /// campaign's reporting mode.
        async fn payload(c: &mut $connection, event: i64) -> Result<Vec<u8>, Error> {
            use crate::database::participants::{
                ShownParticipants, client, imported_address, shown,
            };
            use crate::integrations::payload::Body;
            macro_rules! query {
                ($sql:expr) => {
                    sqlx::query(sqlx::AssertSqlSafe(crate::sql::placeholders($sql, $postgres)))
                };
            }
            let stored = query!("SELECT e.campaign_id,p.reporting_mode FROM events e LEFT JOIN ruphish_campaign_policy p ON p.campaign_id=e.campaign_id WHERE e.id=?")
                .bind(event)
                .fetch_one(&mut *c)
                .await
                .map_err(db)?;
            let campaign_id: i64 = stored.try_get("campaign_id").map_err(db)?;
            let reporting_mode =
                crate::reporting::mode(stored.try_get("reporting_mode").map_err(db)?)?;
            let r = query!(format!(
                "SELECT e.time,{} AS message,e.metadata AS details,e.participant_id AS subject,{} AS address,{} AS client FROM events e WHERE e.id=?",
                crate::reporting::event_message(),
                imported_address(reporting_mode),
                client(reporting_mode)
            ))
            .bind(event)
            .fetch_one(&mut *c)
            .await
            .map_err(db)?;
            let participant = query!(format!(
                "SELECT s.id,s.reference,s.label,s.name FROM {} s WHERE s.id=?",
                shown(reporting_mode, "?")
            ))
            .bind(campaign_id)
            .bind(r.try_get::<Option<i64>, _>("subject").map_err(db)?)
            .fetch_all(&mut *c)
            .await
            .map_err(db)?;
            let body = Body {
                reporting_mode,
                campaign_id,
                participant: ShownParticipants::from_rows(&participant, db)?.event_view(&r, db)?,
                time: text(&r, "time")?,
                message: text(&r, "message")?,
                client: crate::participant_privacy::client(
                    r.try_get::<Option<String>, _>("client")
                        .map_err(db)?
                        .as_deref(),
                )?,
                details: crate::participant_privacy::details(&text(&r, "details")?),
            };
            body.encode()
        }
    };
}
pub(crate) use repository;
