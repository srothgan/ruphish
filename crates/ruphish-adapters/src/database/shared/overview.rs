//! Shared dashboard aggregation over the existing database. Read-only, and
//! never reads entered participant values: credentials-entered counts only the
//! stored password-presence boolean.

/// The invoking module supplies `outcomes`: a CTE of this name that binds the earliest first
/// accepted message, the time of the snapshot and the campaign.
macro_rules! repository {
    () => {
        use provider::dialect;
        use ruphish_application::{
            auth::{Identity, Permission},
            overview::*,
            resources::Error,
        };
        use ruphish_domain::campaign::DeliveryState;
        use sqlx::Row;

        /// Dashboard reads share the startup pool.
        pub struct Overview {
            pool: dialect::Pool,
        }
        impl Overview {
            /// Compose dashboard aggregation over the existing database.
            pub fn new(pool: dialect::Pool) -> Self {
                Self { pool }
            }
        }
        fn storage(error: sqlx::Error) -> Error {
            provider::resource_error(error)
        }

        #[async_trait::async_trait]
        impl Repository for Overview {
            async fn snapshot(&self, caller: Identity, now: i64) -> Result<Snapshot, Error> {
                let mut tx = provider::locks::snapshot(&self.pool)
                    .await
                    .map_err(storage)?;
                provider::resources::authorize(&mut tx, caller, Permission::View).await?;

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
                        reporting: crate::reporting::mode(
                            r.try_get("reporting_mode").map_err(storage)?,
                        )?,
                        recipients: r.try_get("total").map_err(storage)?,
                        outcomes: aggregate(
                            &mut tx,
                            None,
                            now,
                            Some(r.try_get("id").map_err(storage)?),
                        )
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
                    templates: sqlx::query_scalar(provider::inventory_sql::TEMPLATES)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(storage)?,
                    pages: sqlx::query_scalar(provider::inventory_sql::PAGES)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(storage)?,
                    groups: sqlx::query_scalar(provider::inventory_sql::GROUPS)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(storage)?,
                    profiles: sqlx::query_scalar(provider::inventory_sql::PROFILES)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(storage)?,
                    domains: sqlx::query_scalar("SELECT count(*) FROM ruphish_domains ")
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(storage)?,
                    domains_verified: sqlx::query_scalar(dialect::sql("SELECT count(*) FROM ruphish_domains WHERE (SELECT verification_required FROM ruphish_domain_policy WHERE id=ruphish_domains.id) AND (SELECT eligible_until FROM ruphish_domain_policy WHERE id=ruphish_domains.id)>?"))
                    .bind(now)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(storage)?,
                };

                // Attention items.
                let unverified_enabled_domains: i64 = sqlx::query_scalar(dialect::sql("SELECT count(*) FROM ruphish_domains WHERE enabled=TRUE AND (SELECT verification_required FROM ruphish_domain_policy WHERE id=ruphish_domains.id) AND (SELECT eligible_until FROM ruphish_domain_policy WHERE id=ruphish_domains.id)<=?"))
                .bind(now)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?;
                // The domain owns which delivery states are problems.
                let [failed, unknown, blocked] = DeliveryState::PROBLEMS.map(DeliveryState::as_str);
                let delivery_problems: i64 = sqlx::query_scalar(dialect::sql("SELECT count(*) FROM ruphish_delivery d JOIN campaigns c ON c.id=d.campaign_id \
                     WHERE c.status!='Completed' AND d.state IN (?,?,?)"))
                .bind(failed)
                .bind(unknown)
                .bind(blocked)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?;
                let campaign_ids: Vec<i64> = sqlx::query_scalar(dialect::sql("SELECT DISTINCT c.id FROM campaigns c JOIN ruphish_delivery d ON d.campaign_id=c.id WHERE c.status!='Completed' AND d.state IN (?,?,?) ORDER BY c.id LIMIT 10"))
                    .bind(failed)
                    .bind(unknown)
                    .bind(blocked)
                    .fetch_all(&mut *tx).await.map_err(storage)?;
                let launch = dialect::epoch("launch_date");
                let next_launch = sqlx::query(dialect::sql(format!(
                    "SELECT id,name,launch_date FROM campaigns \
                     WHERE status!='Completed' AND {launch}>? \
                     ORDER BY {launch},id LIMIT 1"
                )))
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

                dialect::commit(tx).await?;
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

            async fn posture(
                &self,
                caller: Identity,
                window: Window,
                now: i64,
            ) -> Result<Metrics, Error> {
                let mut tx = provider::locks::snapshot(&self.pool)
                    .await
                    .map_err(storage)?;
                provider::resources::authorize(&mut tx, caller, Permission::View).await?;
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
                dialect::commit(tx).await?;
                Ok(Metrics { counts, previous })
            }
        }

        /// The outcomes of the campaign `campaign`, or of all, for participants whose first message was
        /// accepted from `since` on, as known at `now`.
        async fn aggregate(
            connection: &mut dialect::Connection,
            since: Option<i64>,
            now: i64,
            campaign: Option<i64>,
        ) -> Result<Posture, Error> {
            let groups = provider::engagement::GROUPS;
            let rows = sqlx::query(sqlx::AssertSqlSafe(format!("WITH {} {groups}", outcomes())))
                .bind(since)
                .bind(now)
                .bind(campaign)
                .fetch_all(connection)
                .await
                .map_err(storage)?;
            let summary = provider::engagement::summarize(rows).map_err(storage)?;
            let [delivered, opened, clicked, _, reported] = summary.counts;
            Ok(Posture {
                delivered,
                opened,
                clicked,
                reported,
                credentials_entered: summary.credentials_entered,
            })
        }
    };
}
pub(crate) use repository;
