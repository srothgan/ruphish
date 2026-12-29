//! Observed-event analysis with a separate cumulative progression summary.
//!
//! The invoking module supplies `sources`, the CTEs `selected` and `observed` that bind the campaign,
//! the time range, one participant, the event kinds, the search, the source and the participants;
//! `second`, the UTC second of a time column; `bytes`, the size of a text; and its `EVENTS`.

macro_rules! repository {
    () => {
        use crate::database::participants::{ShownParticipants, shown};
        use crate::reporting::{MAX_EXPORT_BYTES, MAX_EXPORT_ROWS, METRIC_LABELS};
        use provider::dialect;
        use ruphish_application::{
            auth::{Identity, Permission},
            reporting::*,
            resources::Error,
        };
        use sqlx::Row;

        /// Authorized reporting snapshot reads using the startup pool.
        pub struct Reports {
            pool: dialect::Pool,
        }
        impl Reports {
            /// Compose reporting over the existing database.
            pub fn new(pool: dialect::Pool) -> Self {
                Self { pool }
            }
        }
        fn storage(error: sqlx::Error) -> Error {
            provider::resource_error(error)
        }
        #[async_trait::async_trait]
        impl Snapshots for Reports {
            async fn snapshot(
                &self,
                caller: Identity,
                id: i64,
                f: &Filter,
                export: bool,
            ) -> Result<Analysis, Error> {
                f.validate()?;
                let mut tx = provider::locks::snapshot(&self.pool)
                    .await
                    .map_err(storage)?;
                provider::resources::authorize(&mut tx, caller, Permission::View).await?;
                let campaign = sqlx::query(dialect::sql("SELECT name,status,created_date,COALESCE((SELECT track_opens FROM ruphish_campaign_policy WHERE campaign_id=campaigns.id),TRUE) AS track_opens,(SELECT reporting_mode FROM ruphish_campaign_policy WHERE campaign_id=campaigns.id) AS reporting_mode FROM campaigns WHERE id=? "))
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(storage)?
                    .ok_or(Error::NotFound("Campaign"))?;
                let mode =
                    crate::reporting::mode(campaign.try_get("reporting_mode").map_err(storage)?)?;
                let mut keys = Vec::with_capacity(f.participants.len() + 1);
                for reference in f.participant.iter().chain(&f.participants) {
                    let (participant, _) =
                        provider::participants::select(&mut tx, CampaignId::new(id), reference)
                            .await?;
                    keys.push(participant.id().get());
                }
                let single = f.participant.as_ref().and(keys.first().copied());
                let selected_ids = keys.split_off(usize::from(single.is_some()));
                let selected_ids = dialect::ids(&selected_ids)?;
                let audience: i64 = sqlx::query_scalar(dialect::sql(
                    "SELECT count(*) FROM ruphish_participants WHERE campaign_id=?",
                ))
                .bind(id)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?;
                let event_kinds = serde_json::to_string(
                    &f.event.iter().map(|kind| kind.label()).collect::<Vec<_>>(),
                )
                .map_err(|_| Error::Internal)?;
                let cte = sources(mode);
                let second = second("time");
                let (bigint, div) = (dialect::BIGINT, DIVISION);
                macro_rules! query {
                    ($tail:expr) => {
                        sqlx::query(dialect::sql(format!("{cte} {}", $tail)))
                            .bind(id)
                            .bind(f.from)
                            .bind(f.until)
                            .bind(single)
                            .bind(&event_kinds)
                            .bind(&f.search)
                            .bind(
                                f.source
                                    .map(ruphish_domain::reporting::Source::as_str)
                                    .unwrap_or_default(),
                            )
                            .bind(&selected_ids)
                    };
                }
                let metrics = query!(format!(r#"
                        SELECT message,count(*) AS total,count(DISTINCT subject) AS unique_count, min({second}) AS first_observed, max({second}) AS last_observed
                        FROM observed
                        GROUP BY message
                    "#))
                .fetch_all(&mut *tx)
                .await
                .map_err(storage)?;
                let mut first_observed = [None; 5];
                let mut last_observed = [None; 5];
                let mut unique = [0; 5];
                let mut totals = [0; 5];
                for r in metrics {
                    let kind: String = r.try_get("message").map_err(storage)?;
                    if let Some(i) = METRIC_LABELS.iter().position(|s| *s == kind) {
                        first_observed[i] = r.try_get("first_observed").map_err(storage)?;
                        last_observed[i] = r.try_get("last_observed").map_err(storage)?;
                        unique[i] = r.try_get("unique_count").map_err(storage)?;
                        totals[i] = r.try_get("total").map_err(storage)?;
                    }
                }
                let flags = provider::engagement::FLAGS;
                let groups = provider::engagement::GROUPS;
                let evidence = query!(format!(
                    ", outcomes AS (SELECT e.subject,{flags} FROM observed e WHERE e.subject IS NOT NULL GROUP BY e.subject) {groups}"
                ))
                .fetch_all(&mut *tx)
                .await
                .map_err(storage)?;
                let progression = provider::engagement::summarize(evidence).map_err(storage)?;
                let counts = query!(format!(
                    r#"
                        SELECT (SELECT count(*)
                        FROM observed) AS events,(SELECT count(*)
                        FROM selected) AS recipients, (SELECT min({second})
                        FROM observed) AS first,(SELECT max({second})
                        FROM observed) AS last
                    "#
                ))
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?;
                let event_total: i64 = counts.try_get("events").map_err(storage)?;
                let recipient_total: i64 = counts.try_get("recipients").map_err(storage)?;
                if export
                    && (event_total > MAX_EXPORT_ROWS as i64
                        || recipient_total > MAX_EXPORT_ROWS as i64)
                {
                    return Err(Error::Invalid("export_too_large: narrow the time range or recipient filter (100000 rows per sheet maximum)".into()));
                }
                if export {
                    let size: i64 = query!(crate::reporting::export_size(mode, bigint, bytes))
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(storage)?
                        .try_get("bytes")
                        .map_err(storage)?;
                    if size > MAX_EXPORT_BYTES {
                        return Err(Error::Invalid(
                            "export_too_large: narrow the filters (32 MiB input limit)".into(),
                        ));
                    }
                }
                let page = if export {
                    format!("LIMIT {MAX_EXPORT_ROWS}")
                } else {
                    format!("LIMIT {} OFFSET {}", f.limit, f.offset)
                };
                let event_order = crate::reporting::event_order(f, dialect::NAME);
                let event_rows = query!(crate::reporting::event_page(mode, &event_order, &page))
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(storage)?;
                let subjects = ShownParticipants::subjects(&event_rows, storage)?;
                let subjects = dialect::ids(&subjects)?;
                let shown_rows = sqlx::query(dialect::sql(format!(
                    "SELECT s.id,s.reference,s.label,s.name FROM {} s WHERE s.id {}",
                    shown(mode, "?"),
                    dialect::AMONG_IDS
                )))
                .bind(id)
                .bind(&subjects)
                .fetch_all(&mut *tx)
                .await
                .map_err(storage)?;
                let shown_participants = ShownParticipants::from_rows(&shown_rows, storage)?;
                let recipient_order = crate::reporting::recipient_order(f, dialect::NAME);
                let created = crate::reporting::created_second(
                    campaign
                        .try_get::<Option<String>, _>("created_date")
                        .map_err(storage)?,
                );
                let recipient_rows = query!(crate::reporting::recipient_page(
                    (bigint, &second, EVENTS),
                    &recipient_order,
                    &page
                ))
                .fetch_all(&mut *tx)
                .await
                .map_err(storage)?;
                let participants = recipient_rows
                    .iter()
                    .map(|row| crate::reporting::recipient(row, created, storage))
                    .collect::<Result<_, _>>()?;
                let events = event_rows
                    .iter()
                    .map(|row| crate::reporting::event(row, &shown_participants, storage))
                    .collect::<Result<_, _>>()?;
                let first = counts
                    .try_get::<Option<i64>, _>("first")
                    .map_err(storage)?
                    .unwrap_or(0);
                let last = counts
                    .try_get::<Option<i64>, _>("last")
                    .map_err(storage)?
                    .unwrap_or(first);
                let width = (((last - first).max(0) / 100 + 60) / 60).max(1) * 60;
                let bucket_rows = query!(format!(
                    r#"
                        SELECT ({second} {div} {width})*{width} AS bucket,message,count(*) AS total
                        FROM observed
                        WHERE {second} IS NOT NULL
                        GROUP BY bucket,message
                        ORDER BY bucket
                    "#
                ))
                .fetch_all(&mut *tx)
                .await
                .map_err(storage)?;
                let mut buckets = std::collections::BTreeMap::<i64, [i64; 5]>::new();
                for r in bucket_rows {
                    let kind: String = r.try_get("message").map_err(storage)?;
                    if let Some(i) = METRIC_LABELS.iter().position(|s| *s == kind) {
                        buckets
                            .entry(r.try_get("bucket").map_err(storage)?)
                            .or_default()[i] = r.try_get("total").map_err(storage)?;
                    }
                }
                // Fill quiet intervals inside the observed range. Lines must return to zero
                // rather than connecting distant observations across unrecorded activity.
                if let (Some(start), Some(end)) = (
                    buckets.keys().next().copied(),
                    buckets.keys().next_back().copied(),
                ) {
                    let mut time = start;
                    while time <= end {
                        buckets.entry(time).or_default();
                        time += width;
                    }
                }
                // Deduplicate within the filtered snapshot before pagination or time bucketing.
                let participant_rows = query!(format!(
                    r#"
                    , first_actions AS (
                        SELECT subject,message,min({second}) AS first_time FROM observed
                        WHERE subject IS NOT NULL AND {second} IS NOT NULL
                        GROUP BY subject,message
                    )
                    SELECT (first_time {div} {width})*{width} AS bucket,message,count(*) AS total
                    FROM first_actions GROUP BY bucket,message ORDER BY bucket
                "#
                ))
                .fetch_all(&mut *tx)
                .await
                .map_err(storage)?;
                let mut participant_increments = std::collections::BTreeMap::<i64, [i64; 5]>::new();
                for row in participant_rows {
                    let kind: String = row.try_get("message").map_err(storage)?;
                    if let Some(i) = METRIC_LABELS.iter().position(|s| *s == kind) {
                        participant_increments
                            .entry(row.try_get("bucket").map_err(storage)?)
                            .or_default()[i] = row.try_get("total").map_err(storage)?;
                    }
                }
                let participant_buckets =
                    crate::reporting::participant_buckets(participant_increments, last, width);
                let result = Analysis {
                    track_opens: campaign.try_get("track_opens").map_err(storage)?,
                    participant_buckets,
                    first_observed,
                    last_observed,
                    id,
                    name: campaign.try_get("name").map_err(storage)?,
                    status: ruphish_domain::campaign::CampaignStatus::from_stored(
                        &campaign.try_get::<String, _>("status").map_err(storage)?,
                    )
                    .ok_or(Error::Internal)?,
                    as_of: ruphish_application::datetime::now().as_second(),
                    audience,
                    unique,
                    progression: progression.counts,
                    totals,
                    event_total,
                    recipient_total,
                    mode,
                    participants,
                    events,
                    buckets: buckets
                        .into_iter()
                        .map(|(time, counts)| Bucket { time, counts })
                        .collect(),
                    bucket_seconds: width,
                };
                dialect::commit(tx).await?;
                Ok(result)
            }
        }
    };
}
pub(crate) use repository;
