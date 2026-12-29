//! A campaign's audience and history, as its reporting mode shows them.
//!
//! Every provider runs the one `repository!` implementation with its own connection type.

/// Audience reads for one provider connection. The invoking module supplies `storage`, the
/// classification of a read failure.
macro_rules! repository {
    ($connection:ty, $postgres:expr) => {
        use super::storage;
        use crate::database::participants::{
            ShownParticipants, client, imported_address, shown, view,
        };
        use ruphish_application::{
            campaign::{DeliveryState, Event, Participant},
            reporting::{Mode, ParticipantId},
            resources::Error,
        };
        use sqlx::Row;

        macro_rules! query {
            ($sql:expr) => {
                sqlx::query(sqlx::AssertSqlSafe(crate::sql::placeholders($sql, $postgres)))
            };
        }
        macro_rules! text {
            ($row:expr, $column:expr) => {
                $row.try_get::<Option<String>, _>($column)
                    .map_err(storage)?
                    .unwrap_or_default()
            };
        }

        /// The participants of `campaign` with their delivery, in label order.
        pub(super) async fn participants(
            c: &mut $connection,
            campaign: i64,
            mode: Mode,
        ) -> Result<Vec<Participant>, Error> {
            query!(format!(
                "SELECT s.id,s.reference,s.label,s.name,s.position,d.state AS delivery,d.due \
                 FROM {} s LEFT JOIN ruphish_delivery d ON d.result_id=s.result_id ORDER BY s.number,s.label,s.id",
                shown(mode, "?")
            ))
            .bind(campaign)
            .fetch_all(c)
            .await
            .map_err(storage)?
            .iter()
            .map(|row| {
                Ok(Participant {
                    id: ParticipantId::new(row.try_get("id").map_err(storage)?),
                    view: view(row, storage)?.ok_or(Error::Internal)?,
                    position: text!(row, "position"),
                    // Every participant has a delivery; a missing row is corrupt state, not history.
                    delivery: DeliveryState::from_stored(&text!(row, "delivery"))
                        .ok_or(Error::Internal)?,
                    due: row.try_get("due").map_err(storage)?,
                })
            })
            .collect()
        }

        /// The ordered committed history of `campaign`, whose `audience` is already loaded.
        pub(super) async fn events(
            c: &mut $connection,
            campaign: i64,
            mode: Mode,
            audience: &[Participant],
        ) -> Result<Vec<Event>, Error> {
            let participants =
                ShownParticipants::loaded(audience.iter().map(|p| (p.id.get(), p.view.clone())));
            query!(format!(
                "SELECT e.id,e.time,{} AS message,e.metadata AS details,e.participant_id AS subject,{} AS address,{} AS client \
                 FROM events e WHERE e.campaign_id=? ORDER BY e.id",
                crate::reporting::event_message(),
                imported_address(mode),
                client(mode)
            ))
            .bind(campaign)
            .fetch_all(c)
            .await
            .map_err(storage)?
            .iter()
            .map(|row| {
                Ok(Event {
                    participant: row
                        .try_get::<Option<i64>, _>("subject")
                        .map_err(storage)?
                        .map(ParticipantId::new),
                    view: participants.event_view(row, storage)?,
                    client: crate::participant_privacy::client(
                        row.try_get::<Option<String>, _>("client")
                            .map_err(storage)?
                            .as_deref(),
                    )?,
                    id: row.try_get("id").map_err(storage)?,
                    time: text!(row, "time"),
                    message: text!(row, "message"),
                    details: crate::participant_privacy::details(&text!(row, "details")),
                })
            })
            .collect()
        }
    };
}
pub(crate) use repository;
