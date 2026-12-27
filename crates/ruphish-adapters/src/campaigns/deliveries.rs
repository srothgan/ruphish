//! Bounded delivery pages and attempt history of one campaign.
//!
//! Every provider runs the one `repository!` implementation with its own connection type.

/// Delivery reads for one provider connection. The invoking module supplies `storage`, the
/// classification of a read failure.
macro_rules! repository {
    ($connection:ty, $provider:expr) => {
        use super::storage;
        use crate::database::participants::{message_id, shown, view};
        use ruphish_application::{
            campaign::{Attempt, AttemptState, DeliveryItem, DeliverySelection, DeliveryState},
            reporting::{Mode, RecipientId},
            resources::Error,
        };
        use ruphish_domain::pagination::Position;
        use sqlx::Row;

        macro_rules! query {
            ($sql:expr) => {
                sqlx::query(sqlx::AssertSqlSafe(crate::sql::placeholders(
                    $sql,
                    $provider == "postgres",
                )))
            };
        }
        macro_rules! text {
            ($row:expr, $column:expr) => {
                $row.try_get::<Option<String>, _>($column)
                    .map_err(storage)?
                    .unwrap_or_default()
            };
        }
        /// Attempts returned at once, newest first.
        const ATTEMPTS: usize = 100;

        /// One page of a campaign's deliveries with its continuation.
        pub(super) struct Page {
            pub items: Vec<DeliveryItem>,
            pub next_after: Option<i64>,
            pub next_cursor: Option<String>,
        }

        /// The deliveries `selection` names, or as many of them as `limit` allows.
        pub(super) async fn page(
            c: &mut $connection,
            campaign: i64,
            mode: Mode,
            selection: DeliverySelection,
            limit: usize,
        ) -> Result<Page, Error> {
            let data = format!(
                "SELECT s.id,s.reference,s.label,s.name,s.number,d.result_id,d.state,d.due,d.retries,d.generation,d.code,(SELECT count(*) FROM ruphish_delivery_attempt a WHERE a.result_id=d.result_id) AS attempt_count FROM {} s JOIN ruphish_delivery d ON d.result_id=s.result_id",
                shown(mode, "?")
            );
            let rows = i64::try_from(limit + 1).map_err(|_| Error::Internal)?;
            let mut rows = match &selection {
 DeliverySelection::Sorted(order) => {
                let position = order.after.clone().unwrap_or_default();
                let tail = crate::campaigns::sort::tail(
                    crate::campaigns::sort::delivery(order.sort),
                    order.order,
                    $provider,
                )
                .replace("campaign_id", "k.id");
                query!(format!(
                    "WITH data AS (SELECT page.*,1 AS kind,0 AS draft_id FROM ({data}) page) {tail}"
                ))
                .bind(campaign)
                .bind(i32::from(order.after.is_some()))
                .bind(i32::from(position.present))
                .bind(position.text)
                .bind(position.number)
                .bind(position.kind)
                .bind(position.draft)
                .bind(position.id)
                .bind(rows)
            }
            DeliverySelection::After(after) => {
                query!(format!("{data} WHERE s.id>? ORDER BY s.id LIMIT ?"))
                    .bind(campaign)
                    .bind(*after)
                    .bind(rows)
            }
            DeliverySelection::Participant(reference) => {
                query!(format!("{data} WHERE s.reference=?"))
                    .bind(campaign)
                    .bind(reference.as_str())
            }
            }
            .fetch_all(&mut *c)
            .await
            .map_err(storage)?;
            if rows.is_empty() && matches!(selection, DeliverySelection::Participant(_)) {
                return Err(Error::NotFound("Participant"));
            }
            let more = rows.len() > limit;
            rows.truncate(limit);
            let next_cursor = match (&selection, rows.last()) {
                (DeliverySelection::Sorted(order), Some(row)) if more => Some(
                    serde_json::to_string(&order.cursor(Position {
                        present: row.try_get::<i64, _>("sort_present").map_err(storage)? != 0,
                        text: row.try_get("sort_text").map_err(storage)?,
                        number: row.try_get("sort_number").map_err(storage)?,
                        kind: 1,
                        draft: 0,
                        id: row.try_get("id").map_err(storage)?,
                    }))
                    .map_err(|_| Error::Internal)?,
                ),
                _ => None,
            };
            let mut items = Vec::with_capacity(rows.len());
            for row in &rows {
                let recipient = RecipientId::new(row.try_get("result_id").map_err(storage)?);
                let mut attempts = attempts(&mut *c, mode, recipient, None).await?;
                attempts.truncate(ATTEMPTS);
                items.push(DeliveryItem {
                    attempt_count: row.try_get("attempt_count").map_err(storage)?,
                    id: row.try_get("id").map_err(storage)?,
                    participant: view(row, storage)?.ok_or(Error::Internal)?,
                    state: DeliveryState::from_stored(&text!(row, "state"))
                        .ok_or(Error::Internal)?,
                    due: row.try_get("due").map_err(storage)?,
                    retries: row.try_get("retries").map_err(storage)?,
                    generation: row.try_get("generation").map_err(storage)?,
                    code: text!(row, "code"),
                    attempts,
                });
            }
            Ok(Page {
                next_after: items.last().map(|r| r.id).filter(|_| more),
                next_cursor,
                items,
            })
        }

        /// One recipient's attempts before generation `before`, with the next older one.
        pub(super) async fn history(
            c: &mut $connection,
            mode: Mode,
            recipient: RecipientId,
            before: Option<i64>,
        ) -> Result<(Vec<Attempt>, Option<i64>), Error> {
            let mut attempts = attempts(c, mode, recipient, before).await?;
            let more = attempts.len() > ATTEMPTS;
            attempts.truncate(ATTEMPTS);
            let next = attempts.last().map(|a| a.generation).filter(|_| more);
            Ok((attempts, next))
        }

        /// Up to one more attempt than a page holds, newest first.
        async fn attempts(
            c: &mut $connection,
            mode: Mode,
            recipient: RecipientId,
            before: Option<i64>,
        ) -> Result<Vec<Attempt>, Error> {
            query!(format!(
                "SELECT generation,started,finished,state,stage,smtp_code,{} AS message_id FROM ruphish_delivery_attempt WHERE result_id=? AND generation<? ORDER BY generation DESC LIMIT {}",
                message_id(mode),
                ATTEMPTS + 1
            ))
            .bind(recipient.get())
            .bind(before.unwrap_or(i64::MAX))
            .fetch_all(c)
            .await
            .map_err(storage)?
            .iter()
            .map(|row| {
                Ok(Attempt {
                    generation: row.try_get("generation").map_err(storage)?,
                    started: row.try_get("started").map_err(storage)?,
                    finished: row.try_get("finished").map_err(storage)?,
                    state: AttemptState::from_stored(&text!(row, "state"))
                        .ok_or(Error::Internal)?,
                    stage: text!(row, "stage"),
                    smtp_code: row.try_get("smtp_code").map_err(storage)?,
                    message_id: row.try_get("message_id").map_err(storage)?,
                })
            })
            .collect()
        }
    };
}
pub(crate) use repository;
