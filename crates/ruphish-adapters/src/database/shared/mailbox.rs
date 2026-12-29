//! Report checkpoints and acknowledgement persistence.
//! The invoking module supplies `claim`, which reserves the next due mailbox.

macro_rules! repository {
    () => {
        use super::{Integrations, db, text};
        use provider::dialect;
        use ruphish_application::{
            integrations::work::{MailboxClaim, MailboxConfig as Config, MailboxQueue},
            resources::Error,
        };
        use sqlx::Row;
        pub(in crate::database) fn config(r: &dialect::Row) -> Result<Config, Error> {
            Ok(Config {
                id: r.try_get("id").map_err(db)?,
                revision: r.try_get("revision").map_err(db)?,
                host: text(r, "host")?,
                port: r.try_get::<i64, _>("port").map_err(db)? as u16,
                username: text(r, "username")?,
                password: text(r, "password")?,
                tls: r.try_get("tls").map_err(db)?,
                ignore_cert_errors: r.try_get("ignore_cert_errors").map_err(db)?,
                folder: text(r, "folder")?,
                restrict: text(r, "restrict_domain")?,
                delete: r.try_get("delete_reported").map_err(db)?,
                reset_required: r.try_get("reset_required").map_err(db)?,
                validity: r.try_get("uidvalidity").map_err(db)?,
                last: r.try_get::<i64, _>("last_uid").map_err(db)? as u32,
                initialized: r.try_get("initialized").map_err(db)?,
                initial_since: r.try_get("initial_since").map_err(db)?,
            })
        }
        #[async_trait::async_trait]
        impl MailboxQueue for Integrations {
            async fn claim_mailbox(&self, clock: i64) -> Result<Option<MailboxClaim>, Error> {
                claim(self, clock).await
            }
            async fn finish_mailbox(
                &self,
                claim: &MailboxClaim,
                code: &'static str,
                next_check: i64,
                done: i64,
            ) -> Result<(), Error> {
                let (c, run) = (&claim.config, claim.run);
                let mut tx = provider::locks::write(&self.pool).await.map_err(db)?;
                let changed = sqlx::query(dialect::sql(
                    r#"
                        UPDATE ruphish_mailboxes
                        SET lease=0,last_check=?,
                            last_success=CASE WHEN ?='passed' THEN ? ELSE last_success END,
                            code=?,failures=CASE WHEN ?='passed' THEN 0 ELSE failures+1 END,
                            reset_required=reset_required OR ?='mailbox_uidvalidity_changed',
                            next_check=?
                        WHERE id=?
                        AND revision=?
                        AND lease=?
                    "#,
                ))
                .bind(done)
                .bind(code)
                .bind(done)
                .bind(code)
                .bind(code)
                .bind(code)
                .bind(next_check)
                .bind(c.id)
                .bind(c.revision)
                .bind(claim.lease_until)
                .execute(&mut *tx)
                .await
                .map_err(db)?
                .rows_affected()
                    == 1;
                sqlx::query(dialect::sql("UPDATE ruphish_mailbox_runs SET finished=?,code=? WHERE id=? AND finished IS NULL"))
                .bind(done)
                .bind(if changed {
                    code
                } else {
                    "configuration_changed"
                })
                .bind(run)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
                Ok(dialect::commit(tx).await?)
            }
            async fn mailbox_login(&self, c: &Config) -> Result<(), &'static str> {
                sqlx::query(dialect::sql(format!(
                    "UPDATE ruphish_mailboxes SET last_login={} WHERE id=? AND revision=?",
                    dialect::NOW
                )))
                .bind(c.id)
                .bind(c.revision)
                .execute(&self.pool)
                .await
                .map_err(|_| "mailbox_storage_failed")?;
                Ok(())
            }
            async fn initialize_mailbox(
                &self,
                c: &Config,
                validity: i64,
                first: u32,
            ) -> Result<(), &'static str> {
                if !c.initialized {
                    let changed = sqlx::query(dialect::sql(
                        r#"
                        UPDATE ruphish_mailboxes
                        SET initialized=TRUE,initial_since=NULL,uidvalidity=?,last_uid=?
                        WHERE id=?
                        AND revision=? AND initialized=FALSE
                    "#,
                    ))
                    .bind(validity)
                    .bind(i64::from(first.saturating_sub(1)))
                    .bind(c.id)
                    .bind(c.revision)
                    .execute(&self.pool)
                    .await
                    .map_err(|_| "mailbox_storage_failed")?
                    .rows_affected();
                    if changed != 1 {
                        return Err("configuration_changed");
                    }
                    return Ok(());
                }
                Ok(())
            }
            async fn pending_acknowledgements(
                &self,
                c: &Config,
                validity: i64,
            ) -> Result<Vec<u32>, &'static str> {
                let pending: Vec<i64> = sqlx::query_scalar(dialect::sql(
                    r#"
                        SELECT uid
                        FROM ruphish_mailbox_messages
                        WHERE mailbox_id=?
                        AND uidvalidity=?
                        AND state='matched'
                        AND acknowledged=FALSE
                        ORDER BY uid LIMIT 25
                    "#,
                ))
                .bind(c.id)
                .bind(validity)
                .fetch_all(&self.pool)
                .await
                .map_err(|_| "mailbox_storage_failed")?;
                pending
                    .into_iter()
                    .map(|uid| u32::try_from(uid).map_err(|_| "mailbox_storage_failed"))
                    .collect()
            }
            async fn record_report(
                &self,
                c: &Config,
                run: i64,
                validity: i64,
                uid: u32,
                identified: Result<(String, String), &'static str>,
            ) -> Result<bool, &'static str> {
                let mut tx = provider::locks::write(&self.pool)
                    .await
                    .map_err(|_| "mailbox_storage_failed")?;
                provider::locks::row(&mut tx, "ruphish_mailboxes", c.id)
                    .await
                    .map_err(|_| "mailbox_storage_failed")?;
                let valid: bool = sqlx::query_scalar(dialect::sql(r#"
                        SELECT EXISTS(SELECT 1
                        FROM ruphish_mailboxes m
                        WHERE m.id=?
                        AND m.revision=?
                        AND m.enabled=TRUE AND (SELECT reporting_mailboxes_enabled FROM ruphish_settings WHERE id=1)
                        )
                    "#))
                    .bind(c.id)
                    .bind(c.revision)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(|_| "mailbox_storage_failed")?;
                if !valid {
                    return Err("configuration_changed");
                }
                let existing: Option<String> = sqlx::query_scalar(dialect::sql(
                    r#"
                        SELECT state
                        FROM ruphish_mailbox_messages
                        WHERE mailbox_id=?
                        AND uidvalidity=?
                        AND uid=?
                    "#,
                ))
                .bind(c.id)
                .bind(validity)
                .bind(i64::from(uid))
                .fetch_optional(&mut *tx)
                .await
                .map_err(|_| "mailbox_storage_failed")?;
                let mut result = None;
                let mut code = identified
                    .as_ref()
                    .err()
                    .copied()
                    .unwrap_or("mailbox_unmatched");
                if let Ok((rid, origin)) = identified {
                    let rows = sqlx::query(dialect::sql(
                        r#"
                        SELECT r.id,r.campaign_id,c.url
                        FROM results r
                        JOIN campaigns c ON c.id=r.campaign_id
                        AND c.user_id=r.user_id
                        WHERE r.r_id=?
                    "#,
                    ))
                    .bind(rid)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(|_| "mailbox_storage_failed")?;
                    if rows.len() == 1 {
                        let r = &rows[0];
                        let url: String = r.try_get("url").map_err(|_| "mailbox_storage_failed")?;
                        if url::Url::parse(&url)
                            .is_ok_and(|u| u.origin().ascii_serialization() == origin)
                        {
                            result = Some((
                                r.try_get::<i64, _>("id")
                                    .map_err(|_| "mailbox_storage_failed")?,
                                r.try_get::<i64, _>("campaign_id")
                                    .map_err(|_| "mailbox_storage_failed")?,
                            ));
                            code = "matched";
                        }
                    }
                }
                if existing.is_none() {
                    if let Some((_, campaign)) = &result
                        && !provider::locks::campaign(&mut tx, *campaign, false)
                            .await
                            .map_err(|_| "mailbox_storage_failed")?
                    {
                        result = None;
                        code = "mailbox_unmatched";
                    }
                    if let Some((_, campaign)) = &result {
                        let status: String = sqlx::query_scalar(dialect::sql(
                            "SELECT status FROM campaigns WHERE id=?",
                        ))
                        .bind(campaign)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(|_| "mailbox_storage_failed")?;
                        if status == ruphish_domain::campaign::CampaignStatus::Completed.as_str() {
                            result = None;
                            code = "mailbox_campaign_closed";
                        }
                    }
                    if let Some((result, campaign)) = &result {
                        provider::locks::row(&mut tx, "results", *result)
                            .await
                            .map_err(|_| "mailbox_storage_failed")?;
                        let stamp = ruphish_application::datetime::utc(
                            ruphish_application::datetime::now(),
                        );
                        let subject = provider::participants::subject(
                            &mut tx,
                            ruphish_domain::reporting::CampaignId::new(*campaign),
                            ruphish_domain::reporting::RecipientId::new(*result),
                        )
                        .await
                        .map_err(|_| "mailbox_storage_failed")?;
                        provider::events::record(
                            &mut tx,
                            &crate::database::events::NewEvent::reported(subject, &stamp),
                        )
                        .await
                        .map_err(|_| "mailbox_storage_failed")?;
                    }
                    sqlx::query(dialect::sql(
                        "INSERT INTO ruphish_mailbox_messages VALUES(?,?,?,?,?,FALSE)",
                    ))
                    .bind(c.id)
                    .bind(validity)
                    .bind(i64::from(uid))
                    .bind(if result.is_some() {
                        "matched"
                    } else {
                        "rejected"
                    })
                    .bind(code)
                    .execute(&mut *tx)
                    .await
                    .map_err(|_| "mailbox_storage_failed")?;
                }
                sqlx::query(dialect::sql(format!("UPDATE ruphish_mailboxes SET last_uid={}(last_uid,?) WHERE id=? AND revision=?", dialect::GREATEST)))
                .bind(i64::from(uid))
                .bind(c.id)
                .bind(c.revision)
                .execute(&mut *tx)
                .await
                .map_err(|_| "mailbox_storage_failed")?;
                if existing.is_none() {
                    sqlx::query(dialect::sql("UPDATE ruphish_mailbox_runs SET matched=matched+?,rejected=rejected+? WHERE id=?"))
                    .bind(i64::from(result.is_some()))
                    .bind(i64::from(result.is_none()))
                    .bind(run)
                    .execute(&mut *tx)
                    .await
                    .map_err(|_| "mailbox_storage_failed")?;
                }
                tx.commit().await.map_err(|_| "mailbox_storage_failed")?;
                Ok(existing
                    .as_deref()
                    .map_or(result.is_some(), |state| state == "matched"))
            }
            async fn mailbox_current(&self, c: &Config) -> Result<(), &'static str> {
                let current: bool = sqlx::query_scalar(dialect::sql(r#"
                        SELECT EXISTS(SELECT 1
                        FROM ruphish_mailboxes m
                        WHERE m.id=?
                        AND m.revision=?
                        AND m.enabled=TRUE AND (SELECT reporting_mailboxes_enabled FROM ruphish_settings WHERE id=1)
                        )
                    "#))
                .bind(c.id)
                .bind(c.revision)
                .fetch_one(&self.pool)
                .await
                .map_err(|_| "mailbox_storage_failed")?;
                if current {
                    Ok(())
                } else {
                    Err("configuration_changed")
                }
            }
            async fn acknowledge_report(
                &self,
                c: &Config,
                validity: i64,
                uid: u32,
            ) -> Result<(), &'static str> {
                sqlx::query(dialect::sql(
                    r#"
                        UPDATE ruphish_mailbox_messages
                        SET acknowledged=TRUE
                        WHERE mailbox_id=?
                        AND uidvalidity=?
                        AND uid=?
                    "#,
                ))
                .bind(c.id)
                .bind(validity)
                .bind(i64::from(uid))
                .execute(&self.pool)
                .await
                .map_err(|_| "mailbox_storage_failed")?;
                Ok(())
            }
        }
    };
}
pub(crate) use repository;
