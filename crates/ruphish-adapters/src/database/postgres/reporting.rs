//! Observed-event analysis with a separate cumulative progression summary.
use crate::database::participants::{event_columns, shown};
use crate::reporting::{MAX_EXPORT_BYTES, MAX_EXPORT_ROWS, METRIC_LABELS};
use ruphish_application::{
    auth::{Identity, Permission},
    reporting::*,
    resources::Error,
};
use sqlx::{PgPool, Row};

/// Authorized reporting snapshot reads using the startup pool.
pub struct Reports {
    pool: PgPool,
}
impl Reports {
    /// Compose reporting over the existing database.
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}
fn storage(error: sqlx::Error) -> Error {
    crate::database::postgres::resource_error(error)
}
// The campaign's participants as it shows them, and its events by stored participant (`subject`).
const PARAMETERS: &str = r#"WITH parameters AS (SELECT $1::bigint AS campaign, $2::bigint AS since, $3::bigint AS until_time, $4::bigint AS participant, $5::text AS event_kind, $6::text AS search, $7::text AS source_filter, $8::bigint[] AS ids)"#;
const SOURCES: &str = r#", audience AS (
 SELECT s.*,d.state AS delivery,d.due FROM __SHOWN__ s LEFT JOIN ruphish_delivery d ON d.result_id=s.result_id
 WHERE ((SELECT participant FROM parameters) IS NULL OR s.id=(SELECT participant FROM parameters)) AND ((SELECT search FROM parameters)='' OR strpos(lower(CONCAT(s.label,' ',s.name)),lower((SELECT search FROM parameters)))>0 OR s.reference=lower((SELECT search FROM parameters)))
 AND (cardinality((SELECT ids FROM parameters))=0 OR s.id=ANY((SELECT ids FROM parameters)::bigint[]))
), eligible AS (
 SELECT e.id,e.time,(__MESSAGE__)::text AS message,e.metadata AS details,e.participant_id AS subject,e.source,e.edited,__IDENTITY__
 FROM events e
 LEFT JOIN audience s ON s.id=e.participant_id
 WHERE e.campaign_id=(SELECT campaign FROM parameters) AND ((SELECT since FROM parameters) IS NULL OR __EVENT_SECOND__>=(SELECT since FROM parameters)) AND ((SELECT until_time FROM parameters) IS NULL OR __EVENT_SECOND__<(SELECT until_time FROM parameters))
 AND ((SELECT source_filter FROM parameters)='' OR e.source=(SELECT source_filter FROM parameters))
 AND (((SELECT participant FROM parameters) IS NULL AND (SELECT search FROM parameters)='' AND cardinality((SELECT ids FROM parameters))=0) OR s.id IS NOT NULL)
)"#;
// Qualify rows by event kind within the time/source scope, then retain all eligible event kinds
// for that selection. Without an event filter, preserve unattributed history and rows without
// observations.
const SELECTION: &str = r#"
, selected AS (SELECT * FROM audience a WHERE ((SELECT event_kind FROM parameters)='[]' AND (SELECT source_filter FROM parameters)='') OR EXISTS(SELECT 1 FROM eligible e WHERE e.subject=a.id AND ((SELECT event_kind FROM parameters)='[]' OR e.message IN (SELECT jsonb_array_elements_text((SELECT event_kind FROM parameters)::jsonb)))))
, observed AS (SELECT e.* FROM eligible e WHERE (SELECT event_kind FROM parameters)='[]' OR EXISTS(SELECT 1 FROM selected s WHERE s.id=e.subject))
"#;
const COUNTS: &str = r#"
    CAST(sum(CASE WHEN e.message='Email Sent' THEN 1::bigint ELSE 0::bigint END) AS BIGINT) AS accepted,
    CAST(sum(CASE WHEN e.message='Email Opened' THEN 1::bigint ELSE 0::bigint END) AS BIGINT) AS opened,
    CAST(sum(CASE WHEN e.message='Clicked Link' THEN 1::bigint ELSE 0::bigint END) AS BIGINT) AS clicked,
    CAST(sum(CASE WHEN e.message='Submitted Data' THEN 1::bigint ELSE 0::bigint END) AS BIGINT) AS submitted,
    CAST(sum(CASE WHEN e.message='Email Reported' THEN 1::bigint ELSE 0::bigint END) AS BIGINT) AS reports
"#;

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
        let mut tx = crate::database::postgres::locks::snapshot(&self.pool)
            .await
            .map_err(storage)?;
        crate::database::postgres::resources::authorize(&mut tx, caller, Permission::View).await?;
        let campaign = sqlx::query("SELECT name,status,created_date,COALESCE((SELECT track_opens FROM ruphish_campaign_policy WHERE campaign_id=campaigns.id),TRUE) AS track_opens,(SELECT reporting_mode FROM ruphish_campaign_policy WHERE campaign_id=campaigns.id) AS reporting_mode FROM campaigns WHERE id=$1 ")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .ok_or(Error::NotFound("Campaign"))?;
        let mode = crate::reporting::mode(campaign.try_get("reporting_mode").map_err(storage)?)?;
        let mut keys = Vec::with_capacity(f.participants.len() + 1);
        for reference in f.participant.iter().chain(&f.participants) {
            let (participant, _) = crate::database::postgres::participants::select(
                &mut tx,
                CampaignId::new(id),
                reference,
            )
            .await?;
            keys.push(participant.id().get());
        }
        let single = f.participant.as_ref().and(keys.first().copied());
        let selected_ids = keys.split_off(usize::from(single.is_some()));
        let audience: i64 =
            sqlx::query_scalar("SELECT count(*) FROM ruphish_participants WHERE campaign_id=$1")
                .bind(id)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?;
        let event_kinds =
            serde_json::to_string(&f.event.iter().map(|kind| kind.label()).collect::<Vec<_>>())
                .map_err(|_| Error::Internal)?;
        let sources = SOURCES
            .replace(
                "__SHOWN__",
                &shown(mode, "(SELECT campaign FROM parameters)"),
            )
            .replace("__IDENTITY__", event_columns(mode))
            .replace("__MESSAGE__", &crate::reporting::event_message());
        let cte = format!("{PARAMETERS}{sources}{SELECTION}").replace(
            "__EVENT_SECOND__",
            "(CASE WHEN e.time>='1000' THEN floor(extract(epoch FROM e.time::timestamptz))::bigint END)",
        );
        macro_rules! query {
            ($tail:expr) => {
                sqlx::query(sqlx::AssertSqlSafe(format!("{cte} {}", $tail)))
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
        let metrics = query!(
            r#"
                SELECT message,count(*) AS total,count(DISTINCT subject) AS unique_count, min((CASE WHEN time>='1000' THEN floor(extract(epoch FROM time::timestamptz))::bigint END)) AS first_observed, max((CASE WHEN time>='1000' THEN floor(extract(epoch FROM time::timestamptz))::bigint END)) AS last_observed
                FROM observed
                GROUP BY message
            "#
        )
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
        let flags = crate::database::postgres::engagement::FLAGS;
        let groups = crate::database::postgres::engagement::GROUPS;
        let evidence = query!(format!(
            ", outcomes AS (SELECT e.subject,{flags} FROM observed e WHERE e.subject IS NOT NULL GROUP BY e.subject) {groups}"
        ))
        .fetch_all(&mut *tx)
        .await
        .map_err(storage)?;
        let progression =
            crate::database::postgres::engagement::summarize(evidence).map_err(storage)?;
        let counts = query!(
            r#"
                SELECT (SELECT count(*)
                FROM observed) AS events,(SELECT count(*)
                FROM selected) AS recipients, (SELECT min((CASE WHEN time>='1000' THEN floor(extract(epoch FROM time::timestamptz))::bigint END))
                FROM observed) AS first,(SELECT max((CASE WHEN time>='1000' THEN floor(extract(epoch FROM time::timestamptz))::bigint END))
                FROM observed) AS last
            "#
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(storage)?;
        let event_total: i64 = counts.try_get("events").map_err(storage)?;
        let recipient_total: i64 = counts.try_get("recipients").map_err(storage)?;
        if export
            && (event_total > MAX_EXPORT_ROWS as i64 || recipient_total > MAX_EXPORT_ROWS as i64)
        {
            return Err(Error::Invalid("export_too_large: narrow the time range or recipient filter (100000 rows per sheet maximum)".into()));
        }
        if export {
            // Each recipient row also carries its two derived 20-byte timestamps.
            let size = query!(r#"
                    SELECT COALESCE((SELECT CAST(sum(octet_length(CONCAT(COALESCE(reference,''),COALESCE(label,''),COALESCE(time,''),COALESCE(message,''),COALESCE(details,'')))) AS BIGINT)
                    FROM observed),0) + COALESCE((SELECT CAST(sum(octet_length(CONCAT(reference,label,name,position))+40) AS BIGINT)
                    FROM selected),0) AS bytes
                "#)
                .fetch_one(&mut *tx).await.map_err(storage)?.try_get::<i64,_>("bytes").map_err(storage)?;
            if size > MAX_EXPORT_BYTES {
                return Err(Error::Invalid(
                    "export_too_large: narrow the filters (32 MiB input limit)".into(),
                ));
            }
        }
        let limit = if export { MAX_EXPORT_ROWS } else { f.limit };
        let offset = if export { 0 } else { f.offset };
        let event_order = crate::reporting::event_order(f, "postgres");
        let event_rows = query!(format!(
            r#"
                SELECT *
                FROM observed
                ORDER BY {event_order} LIMIT {limit} OFFSET {offset}
            "#
        ))
        .fetch_all(&mut *tx)
        .await
        .map_err(storage)?;
        let recipient_order = crate::reporting::recipient_order(f, "postgres");
        let created = crate::reporting::created_second(
            campaign
                .try_get::<Option<String>, _>("created_date")
                .map_err(storage)?,
        );
        let recipient_rows = query!(format!(
            r#"
                SELECT people.*,(SELECT max(CASE WHEN h.time>='1000' THEN floor(extract(epoch FROM h.time::timestamptz))::bigint END) FROM events h WHERE h.participant_id=people.id) AS latest FROM (
                SELECT a.id,a.reference,a.number,a.label,a.name,a.position,a.delivery,a.due,{COUNTS}
                FROM selected a
                LEFT JOIN observed e ON e.subject=a.id
                GROUP BY a.id,a.reference,a.number,a.label,a.name,a.position,a.delivery,a.due
                ) people ORDER BY {recipient_order} LIMIT {limit} OFFSET {offset}
            "#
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
            .map(|row| crate::reporting::event(row, storage))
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
                SELECT ((CASE WHEN time>='1000' THEN floor(extract(epoch FROM time::timestamptz))::bigint END) / {width})*{width} AS bucket,message,count(*) AS total
                FROM observed
                WHERE (CASE WHEN time>='1000' THEN floor(extract(epoch FROM time::timestamptz))::bigint END) IS NOT NULL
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
        let participant_rows = query!(format!(r#"
            , first_actions AS (
                SELECT subject,message,min((CASE WHEN time>='1000' THEN floor(extract(epoch FROM time::timestamptz))::bigint END)) AS first_time FROM observed
                WHERE subject IS NOT NULL AND (CASE WHEN time>='1000' THEN floor(extract(epoch FROM time::timestamptz))::bigint END) IS NOT NULL
                GROUP BY subject,message
            )
            SELECT (first_time / {width})*{width} AS bucket,message,count(*) AS total
            FROM first_actions GROUP BY bucket,message ORDER BY bucket
        "#)).fetch_all(&mut *tx).await.map_err(storage)?;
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
        tx.commit()
            .await
            .map_err(|e| Error::Storage(crate::database::postgres::commit_error(e)))?;
        Ok(result)
    }
}
