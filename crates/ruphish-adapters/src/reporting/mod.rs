//! Shared export orchestration over authorized provider snapshots.

pub(crate) mod exports;

use ruphish_application::{auth::Identity, reporting::*, resources::Error};
use std::sync::Arc;
// Array positions are shared by raw totals, distinct observations and export projections.
pub(crate) const METRIC_LABELS: [&str; 5] = [
    Kind::EmailSent.label(),
    Kind::EmailOpened.label(),
    Kind::LinkClicked.label(),
    Kind::FormSubmitted.label(),
    Kind::EmailReported.label(),
];
pub(crate) const MAX_EXPORT_ROWS: usize = 100_000;
pub(crate) const MAX_EXPORT_BYTES: i64 = 32 * 1024 * 1024;

pub(crate) struct Reporting {
    store: Arc<dyn Snapshots>,
    exports: Arc<tokio::sync::Semaphore>,
}
impl Reporting {
    pub(crate) fn new(store: Arc<dyn Snapshots>) -> Self {
        Self {
            store,
            exports: Arc::new(tokio::sync::Semaphore::new(2)),
        }
    }
}
#[async_trait::async_trait]
impl Repository for Reporting {
    async fn analysis(&self, caller: Identity, id: i64, filter: Filter) -> Result<Analysis, Error> {
        self.store.snapshot(caller, id, &filter, false).await
    }
    async fn export(
        &self,
        caller: Identity,
        id: i64,
        filter: Filter,
        format: &str,
        scope: &str,
    ) -> Result<Download, Error> {
        if !["csv", "xlsx"].contains(&format)
            || !["events", "recipients", "all"].contains(&scope)
            || format == "csv" && scope == "all"
        {
            return Err(Error::Invalid("export_invalid_format_or_scope".into()));
        }
        let permit = self
            .exports
            .clone()
            .try_acquire_owned()
            .map_err(|_| Error::Invalid("export_busy".into()))?;
        let snapshot = self.store.snapshot(caller, id, &filter, true).await?;
        let format = format.to_owned();
        let scope = scope.to_owned();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            crate::reporting::exports::generate(snapshot, &filter, &format, &scope)
        })
        .await
        .map_err(|_| Error::Internal)?
    }
}

/// Event kind labels from stored identifiers for an `events` row aliased `e`, generated from the
/// domain's kinds. Unknown imported kinds keep their stored name, as in the `event_history` view.
pub(crate) fn event_message() -> String {
    let mut sql = String::from("CASE e.kind");
    for kind in Kind::ALL {
        sql.push_str(&format!(" WHEN '{}' THEN '{}'", kind.key(), kind.label()));
    }
    sql.push_str(" ELSE e.kind END");
    sql
}

/// The campaign's reporting mode, as stored; a campaign without recorded policy is identified.
pub(crate) fn mode(stored: Option<String>) -> Result<Mode, Error> {
    stored.map_or(Ok(Mode::Identified), |stored| {
        Mode::from_stored(&stored).ok_or(Error::Internal)
    })
}

/// Only typed, closed SQL fragments reach ORDER BY; user strings never do. Equal values are in
/// label order: pseudonyms by number, addresses by text.
pub(crate) fn recipient_order(filter: &Filter, provider: &str) -> String {
    use ruphish_domain::reporting::{RecipientSort as S, SortDirection};
    let direction = match filter.order {
        SortDirection::Asc => "ASC",
        SortDirection::Desc => "DESC",
    };
    let label = crate::campaigns::sort::binary("label", provider);
    let column = match filter.sort {
        S::Participant => return format!("number {direction},{label} {direction},id ASC"),
        S::Name => crate::campaigns::sort::binary("name", provider),
        S::Delivery => crate::campaigns::sort::binary("delivery", provider),
        S::Accepted => "accepted".into(),
        S::Opened => "opened".into(),
        S::Clicked => "clicked".into(),
        S::Submitted => "submitted".into(),
        S::Reported => "reports".into(),
    };
    format!("{column} {direction},number ASC,{label} ASC,id ASC")
}

pub(crate) fn event_order(filter: &Filter, provider: &str) -> String {
    use ruphish_domain::reporting::{EventSort as S, SortDirection};
    let normalized_time = format!(
        "COALESCE(({}),'')",
        crate::campaigns::sort::timestamp_key("time", provider)
    );
    let column = match (filter.event_sort, provider) {
        (S::Time, _) => &normalized_time,
        (S::Kind, "sqlite") => "message COLLATE BINARY",
        (S::Kind, "mysql") => "CAST(message AS BINARY)",
        (S::Kind, _) => "message COLLATE \"C\"",
        (S::Source, "sqlite") => "source COLLATE BINARY",
        (S::Source, "mysql") => "CAST(source AS BINARY)",
        (S::Source, _) => "source COLLATE \"C\"",
        (S::PasswordPresent, "sqlite") => {
            "CASE WHEN json_valid(details) THEN CASE json_type(details,'$.password_present') WHEN 'true' THEN 1 WHEN 'false' THEN 0 ELSE -1 END ELSE -1 END"
        }
        (S::PasswordPresent, "mysql") => {
            "CASE WHEN json_valid(details) THEN CASE WHEN JSON_TYPE(JSON_EXTRACT(details,'$.password_present')) COLLATE utf8mb4_bin='BOOLEAN' THEN CASE WHEN JSON_EXTRACT(details,'$.password_present')=CAST('true' AS JSON) THEN 1 ELSE 0 END ELSE -1 END ELSE -1 END"
        }
        (S::PasswordPresent, _) => {
            "CASE WHEN details IS JSON OBJECT THEN CASE details::jsonb->'password_present' WHEN 'true'::jsonb THEN 1 WHEN 'false'::jsonb THEN 0 ELSE -1 END ELSE -1 END"
        }
    };
    let direction = if filter.event_order == SortDirection::Asc {
        "ASC"
    } else {
        "DESC"
    };
    format!("{column} {direction},id {direction}")
}

/// The totals of a report's participant rows, in the order of [`METRIC_LABELS`].
const TOTALS: [&str; 5] = ["accepted", "opened", "clicked", "submitted", "reports"];

/// The page of `selected` participants with their `observed` totals. `second` is the UTC second
/// of an event's `time`. Totals and participants are grouped together rather than joined: a
/// planner with outdated row estimates compares every total with every participant. `events` is
/// the table read for each shown participant's latest event.
pub(crate) fn recipient_page(
    (integer, second, events): (&str, &str, &str),
    order: &str,
    page: &str,
) -> String {
    let join = |part: &dyn Fn(&str) -> String| TOTALS.map(part).join(",");
    let zeros = join(&|total| format!("0 AS {total}"));
    let sums = join(&|total| format!("CAST(sum({total}) AS {integer}) AS {total}"));
    let counts = TOTALS
        .iter()
        .zip(METRIC_LABELS)
        .map(|(total, label)| {
            format!("sum(CASE WHEN message='{label}' THEN 1 ELSE 0 END) AS {total}")
        })
        .collect::<Vec<_>>()
        .join(",");
    let totals = TOTALS.join(",");
    format!(
        r#"
        , tallies AS (
            SELECT subject,{counts} FROM observed WHERE subject IS NOT NULL GROUP BY subject
        ), people AS (
            SELECT id,max(reference) AS reference,max(number) AS number,max(label) AS label,
                max(name) AS name,max(position) AS position,max(delivery) AS delivery,
                max(due) AS due,{sums}
            FROM (
                SELECT id,reference,number,label,name,position,delivery,due,{zeros} FROM selected
                UNION ALL
                SELECT subject,NULL,NULL,NULL,NULL,NULL,NULL,NULL,{totals} FROM tallies
            ) parts GROUP BY id HAVING count(reference)>0
        )
        SELECT page.*,(SELECT CAST(max({second}) AS {integer}) FROM {events} WHERE participant_id=page.id) AS latest
        FROM (SELECT * FROM people ORDER BY {order} {page}) page ORDER BY {order}
        "#
    )
}
/// The page of `observed` events, each with its [`imported_address`].
///
/// [`imported_address`]: crate::database::participants::imported_address
pub(crate) fn event_page(mode: Mode, order: &str, page: &str) -> String {
    let address = crate::database::participants::imported_address(mode);
    format!(
        "SELECT e.*,{address} AS address FROM (SELECT * FROM observed ORDER BY {order} {page}) e ORDER BY {order}"
    )
}
/// The text bytes an export would load. `bytes` measures one text expression.
pub(crate) fn export_size(mode: Mode, integer: &str, bytes: fn(&str) -> String) -> String {
    let address = crate::database::participants::imported_address(mode);
    let event = bytes(&format!(
        "CONCAT(COALESCE({address},''),COALESCE(time,''),COALESCE(message,''),COALESCE(details,''))"
    ));
    let identity = bytes("CONCAT(reference,label)");
    // Each recipient row also carries its two derived 20-byte timestamps.
    let recipient = bytes("CONCAT(reference,label,name,position)");
    format!(
        r#"
        , named AS (
            SELECT sum(events)*max(identity_bytes) AS bytes FROM (
                SELECT id,0 AS events,{identity} AS identity_bytes FROM audience
                UNION ALL
                SELECT subject,1,0 FROM observed WHERE subject IS NOT NULL
            ) parts GROUP BY id
        )
        SELECT CAST(COALESCE((SELECT sum({event}) FROM observed e),0)
            +COALESCE((SELECT sum(bytes) FROM named),0)
            +COALESCE((SELECT sum({recipient}+40) FROM selected),0) AS {integer}) AS bytes
        "#
    )
}

/// Accumulate first matching actions; quiet intervals retain the participant totals.
pub(crate) fn participant_buckets(
    increments: std::collections::BTreeMap<i64, [i64; 5]>,
    last: i64,
    width: i64,
) -> Vec<Bucket> {
    let Some(mut time) = increments.keys().next().copied() else {
        return Vec::new();
    };
    let mut counts = [0; 5];
    let mut buckets = Vec::new();
    while time <= last {
        if let Some(added) = increments.get(&time) {
            for (total, count) in counts.iter_mut().zip(added) {
                *total += count;
            }
        }
        buckets.push(Bucket { time, counts });
        time += width;
    }
    buckets
}

/// The campaign creation instant in UTC seconds, from its stored text.
pub(crate) fn created_second(created_date: Option<String>) -> Option<i64> {
    ruphish_application::datetime::parse_stored(&created_date.unwrap_or_default())
        .ok()
        .map(|time| time.as_second())
}

/// One row of [`recipient_page`]; `latest` is its latest event in UTC seconds. `storage` is
/// the provider's classification of a read failure.
pub(crate) fn recipient<R>(
    row: &R,
    created: Option<i64>,
    storage: fn(sqlx::Error) -> Error,
) -> Result<Recipient, Error>
where
    R: sqlx::Row,
    for<'c> &'c str: sqlx::ColumnIndex<R>,
    for<'r> i64: sqlx::Decode<'r, R::Database> + sqlx::Type<R::Database>,
    for<'r> Option<i64>: sqlx::Decode<'r, R::Database> + sqlx::Type<R::Database>,
    for<'r> String: sqlx::Decode<'r, R::Database> + sqlx::Type<R::Database>,
    for<'r> Option<String>: sqlx::Decode<'r, R::Database> + sqlx::Type<R::Database>,
{
    let count = |column: &str| row.try_get::<i64, _>(column).map_err(storage);
    Ok(Recipient {
        participant: crate::database::participants::view(row, storage)?.ok_or(Error::Internal)?,
        position: row.try_get("position").map_err(storage)?,
        // Every participant has a delivery; a missing row is corrupt state.
        delivery: ruphish_domain::campaign::DeliveryState::from_stored(
            &row.try_get::<String, _>("delivery").map_err(storage)?,
        )
        .ok_or(Error::Internal)?,
        send_date: row.try_get("due").map_err(storage)?,
        modified_date: ruphish_domain::campaign::recipient_modified(
            row.try_get("latest").map_err(storage)?,
            created,
        ),
        counts: [
            count("accepted")?,
            count("opened")?,
            count("clicked")?,
            count("submitted")?,
            count("reports")?,
        ],
    })
}

/// One row of [`event_page`]. Only presence flags leave the stored metadata.
pub(crate) fn event<R>(
    row: &R,
    shown: &crate::database::participants::ShownParticipants,
    storage: fn(sqlx::Error) -> Error,
) -> Result<Event, Error>
where
    R: sqlx::Row,
    for<'c> &'c str: sqlx::ColumnIndex<R>,
    for<'r> i64: sqlx::Decode<'r, R::Database> + sqlx::Type<R::Database>,
    for<'r> Option<i64>: sqlx::Decode<'r, R::Database> + sqlx::Type<R::Database>,
    for<'r> bool: sqlx::Decode<'r, R::Database> + sqlx::Type<R::Database>,
    for<'r> String: sqlx::Decode<'r, R::Database> + sqlx::Type<R::Database>,
    for<'r> Option<String>: sqlx::Decode<'r, R::Database> + sqlx::Type<R::Database>,
{
    let optional = |column: &str| row.try_get::<Option<String>, _>(column).map_err(storage);
    let details = optional("details")?.unwrap_or_default();
    let safe: serde_json::Value =
        serde_json::from_str(&crate::participant_privacy::details(&details)).unwrap_or_default();
    Ok(Event {
        participant: shown.event_view(row, storage)?,
        client: crate::participant_privacy::client(optional("client")?.as_deref())?,
        edited: row.try_get("edited").map_err(storage)?,
        id: row.try_get("id").map_err(storage)?,
        time: row.try_get("time").map_err(storage)?,
        kind: ruphish_domain::events::RecordedKind::from_label(
            row.try_get("message").map_err(storage)?,
        ),
        source: Source::from_stored(&row.try_get::<String, _>("source").map_err(storage)?)
            .ok_or(Error::Internal)?,
        password_present: safe["password_present"].as_bool(),
        username_present: safe["username_present"].as_bool(),
    })
}
