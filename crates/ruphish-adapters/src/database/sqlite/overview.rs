//! Shared dashboard aggregation over the existing database. Read-only, and
//! never reads entered participant values: credentials-entered counts only the
//! stored password-presence boolean.
use ruphish_application::{
    auth::{Identity, Permission},
    overview::*,
    resources::Error,
};
use ruphish_domain::campaign::DeliveryState;
use sqlx::{Row, SqlitePool};

/// Dashboard reads share the startup pool.
pub struct Overview {
    pool: SqlitePool,
}
impl Overview {
    /// Compose dashboard aggregation over the existing database.
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}
fn storage(error: sqlx::Error) -> Error {
    crate::database::sqlite::resource_error(error)
}

#[async_trait::async_trait]
impl Repository for Overview {
    async fn snapshot(&self, caller: Identity, now: i64) -> Result<Snapshot, Error> {
        let mut tx = self.pool.begin().await.map_err(storage)?;
        crate::database::sqlite::resources::authorize(&mut tx, caller, Permission::View).await?;

        // Recent campaigns, newest first, with audience size.
        let rows = sqlx::query(
            "SELECT id,name,status,launch_date,\
             (SELECT p.reporting_mode FROM ruphish_campaign_policy p WHERE p.campaign_id=c.id) AS reporting_mode,\
             (SELECT count(*) FROM results r WHERE r.campaign_id=c.id) AS total \
             FROM campaigns c  ORDER BY id DESC LIMIT 5",
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(storage)?;
        let mut recent = Vec::with_capacity(rows.len());
        for r in rows {
            recent.push(RecentCampaign {
                id: r.try_get("id").map_err(storage)?,
                name: r.try_get("name").map_err(storage)?,
                status: ruphish_domain::campaign::CampaignStatus::from_stored(
                    &r.try_get::<String, _>("status").map_err(storage)?,
                )
                .ok_or(Error::Internal)?,
                launch: r
                    .try_get::<Option<String>, _>("launch_date")
                    .map_err(storage)?
                    .unwrap_or_default(),
                reporting: crate::reporting::mode(r.try_get("reporting_mode").map_err(storage)?)?,
                recipients: r.try_get("total").map_err(storage)?,
                outcomes: aggregate(&mut tx, None, now, Some(r.try_get("id").map_err(storage)?))
                    .await?,
            });
        }

        // Resource inventory. Each installation-wide count is an explicit literal query.
        let inventory = Inventory {
            reporting_mailboxes: sqlx::query_scalar(
                "SELECT count(*) FROM ruphish_mailboxes ",
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(storage)?,
            templates: sqlx::query_scalar(crate::database::sqlite::inventory_sql::TEMPLATES)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?,
            pages: sqlx::query_scalar(crate::database::sqlite::inventory_sql::PAGES)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?,
            groups: sqlx::query_scalar(crate::database::sqlite::inventory_sql::GROUPS)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?,
            profiles: sqlx::query_scalar(crate::database::sqlite::inventory_sql::PROFILES)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?,
            domains: sqlx::query_scalar("SELECT count(*) FROM ruphish_domains ")
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?,
            domains_verified: sqlx::query_scalar(
                "SELECT count(*) FROM ruphish_domains WHERE (SELECT verification_required FROM ruphish_domain_policy WHERE id=ruphish_domains.id) AND (SELECT eligible_until FROM ruphish_domain_policy WHERE id=ruphish_domains.id)>?",
            )
            .bind(now)
            .fetch_one(&mut *tx)
            .await
            .map_err(storage)?,
        };

        // Attention items.
        let unverified_enabled_domains: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM ruphish_domains WHERE enabled=1 AND (SELECT verification_required FROM ruphish_domain_policy WHERE id=ruphish_domains.id) AND (SELECT eligible_until FROM ruphish_domain_policy WHERE id=ruphish_domains.id)<=?",
        )
        .bind(now)
        .fetch_one(&mut *tx)
        .await
        .map_err(storage)?;
        // The domain owns which delivery states are problems.
        let [failed, unknown, blocked] = DeliveryState::PROBLEMS.map(DeliveryState::as_str);
        let delivery_problems: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM ruphish_delivery d JOIN campaigns c ON c.id=d.campaign_id \
             WHERE c.status!='Completed' AND d.state IN (?,?,?)",
        )
        .bind(failed)
        .bind(unknown)
        .bind(blocked)
        .fetch_one(&mut *tx)
        .await
        .map_err(storage)?;
        let campaign_ids: Vec<i64> = sqlx::query_scalar("SELECT DISTINCT c.id FROM campaigns c JOIN ruphish_delivery d ON d.campaign_id=c.id WHERE c.status!='Completed' AND d.state IN (?,?,?) ORDER BY c.id LIMIT 10")
            .bind(failed)
            .bind(unknown)
            .bind(blocked)
            .fetch_all(&mut *tx).await.map_err(storage)?;
        let next_launch = sqlx::query(
            "SELECT id,name,launch_date FROM campaigns \
             WHERE status!='Completed' AND unixepoch(launch_date)>? \
             ORDER BY unixepoch(launch_date),id LIMIT 1",
        )
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(storage)?;
        let next_launch = match next_launch {
            Some(r) => Some(NextLaunch {
                id: r.try_get("id").map_err(storage)?,
                name: r.try_get("name").map_err(storage)?,
                launch: r
                    .try_get::<Option<String>, _>("launch_date")
                    .map_err(storage)?
                    .unwrap_or_default(),
            }),
            None => None,
        };

        tx.commit().await.map_err(storage)?;
        Ok(Snapshot {
            as_of: now,
            recent,
            inventory,
            attention: Attention {
                unverified_enabled_domains,
                delivery_problems,
                campaign_ids,
                next_launch,
            },
        })
    }

    async fn posture(&self, caller: Identity, window: Window, now: i64) -> Result<Metrics, Error> {
        let mut tx = self.pool.begin().await.map_err(storage)?;
        crate::database::sqlite::resources::authorize(&mut tx, caller, Permission::View).await?;
        let since = window.since(now);
        let counts = aggregate(&mut tx, since, now, None).await?;
        let previous = if let Some(until) = since {
            let start = until - (now - until);
            Some(PreviousPeriod {
                since: start,
                until,
                counts: aggregate(&mut tx, Some(start), until - 1, None).await?,
            })
        } else {
            None
        };
        tx.commit().await.map_err(storage)?;
        Ok(Metrics { counts, previous })
    }
}

/// Group by campaign participant in both reporting modes, excluding ambiguous
/// historical addresses exactly as per-campaign analysis does. Shared domain rules derive
/// progression from evidence without changing the recorded history.
///
/// CROSS JOIN and the unary plus fix the plan: read the events of each participant through their
/// own index. SQLite otherwise reads all events of the campaign again for every participant.
async fn aggregate(
    connection: &mut sqlx::SqliteConnection,
    since: Option<i64>,
    now: i64,
    campaign: Option<i64>,
) -> Result<Posture, Error> {
    let flags = crate::database::sqlite::engagement::FLAGS;
    let groups = crate::database::sqlite::engagement::GROUPS;
    let message = crate::reporting::event_message();
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        r#"
        WITH outcomes AS (
            SELECT min(CASE WHEN e.message='Email Sent' THEN e.observed END) AS first_sent, {flags}
            FROM ruphish_participants p CROSS JOIN (
                SELECT e.campaign_id,e.participant_id,unixepoch(e.time) AS observed,{message} AS message,e.metadata AS details
                FROM events e
            ) e ON e.participant_id=p.id AND +e.campaign_id=p.campaign_id
            WHERE (?3 IS NULL OR p.campaign_id=?3) AND e.observed<=?2
            GROUP BY p.id
            HAVING first_sent IS NOT NULL AND (?1 IS NULL OR first_sent>=?1)
        )
        {groups}
    "#,
    )))
    .bind(since)
    .bind(now)
    .bind(campaign)
    .fetch_all(connection)
    .await
    .map_err(storage)?;
    let summary = crate::database::sqlite::engagement::summarize(rows).map_err(storage)?;
    let [delivered, opened, clicked, _, reported] = summary.counts;
    Ok(Posture {
        delivered,
        opened,
        clicked,
        reported,
        credentials_entered: summary.credentials_entered,
    })
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        reason = "Disposable database setup and assertions"
    )]
    use super::*;
    use sqlx::Connection;
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    };

    /// Steps of the virtual machine for the posture of one campaign and of all campaigns.
    async fn work(participants: i64) -> u64 {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("overview.db");
        let config = crate::database::Config::Sqlite { path: path.clone() };
        let db = crate::database::open(config, Default::default())
            .await
            .unwrap();
        db.close().await;
        let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&path);
        let mut c = sqlx::SqliteConnection::connect_with(&options)
            .await
            .unwrap();
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "INSERT INTO users(id,username,api_key,role_id,password_change_required,account_locked) VALUES(1,'owner','key',1,FALSE,FALSE);
             INSERT INTO campaigns(id,user_id,name,status) VALUES(1,1,'First','In progress'),(2,1,'Second','In progress');
             WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<{participants}) INSERT INTO ruphish_participants(campaign_id,reference) SELECT 1+x%2,printf('%032x',x) FROM n;
             INSERT INTO events(campaign_id,time,kind,metadata,participant_id,source) SELECT p.campaign_id,'2026-12-20T10:00:00Z',k.value,'',p.id,'public' FROM ruphish_participants p, json_each('[\"email_sent\",\"email_opened\",\"link_clicked\",\"email_opened\"]') k;"
        )))
        .execute(&mut c)
        .await
        .unwrap();
        let steps = Arc::new(AtomicU64::new(0));
        let counter = steps.clone();
        c.lock_handle()
            .await
            .unwrap()
            .set_progress_handler(1, move || {
                counter.fetch_add(1, Ordering::Relaxed);
                true
            });
        for (campaign, expected) in [(Some(1), participants / 2), (None, participants)] {
            let posture = aggregate(&mut c, None, 2_000_000_000, campaign)
                .await
                .unwrap();
            assert_eq!(posture.clicked, expected);
        }
        c.lock_handle().await.unwrap().remove_progress_handler();
        steps.load(Ordering::Relaxed)
    }

    #[tokio::test]
    async fn the_work_grows_with_the_participants_not_their_square() {
        let (small, large) = (work(200).await, work(2000).await);
        assert!(large <= small * 12, "{small} -> {large} steps");
    }
}
