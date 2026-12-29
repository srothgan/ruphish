//! Fenced webhook outcomes. The invoking module supplies `claim`, which recovers expired
//! claims and reserves the next due job.

macro_rules! repository {
    () => {
        use super::{Integrations, db, text};
        use provider::dialect;
        use ruphish_application::{
            integrations::{Worker, work::*},
            resources::Error,
        };
        use sqlx::Row;
        #[async_trait::async_trait]
        impl Worker for Integrations {
            async fn deliver_webhook(
                &self,
                claim: &WebhookClaim,
            ) -> Result<Option<std::time::Duration>, Error> {
                crate::integrations::webhook(self, &self.policy, claim).await
            }
            async fn poll_mailboxes(&self) -> Result<(), Error> {
                crate::integrations::mailboxes(self, &self.policy).await
            }
        }
        #[async_trait::async_trait]
        impl WebhookQueue for Integrations {
            async fn claim_webhook(
                &self,
                clock: i64,
                waiting: &[i64],
            ) -> Result<Option<WebhookClaim>, Error> {
                claim(self, clock, waiting).await
            }
            async fn webhook_current(&self, claim: &WebhookClaim, now: i64) -> Result<bool, Error> {
                sqlx::query_scalar(dialect::sql("SELECT EXISTS(SELECT 1 FROM ruphish_webhook_jobs j JOIN webhooks w ON w.id=j.webhook_id JOIN ruphish_webhook_state s ON s.webhook_id=w.id AND s.revision=j.revision JOIN ruphish_webhook_attempts a ON a.job_id=j.id AND a.attempt=j.attempt WHERE j.id=? AND j.attempt=? AND a.id=? AND a.finished IS NULL AND j.state='running' AND j.lease>? AND w.is_active=TRUE AND (SELECT webhooks_enabled FROM ruphish_settings WHERE id=1))"))
                    .bind(claim.id).bind(claim.attempt).bind(claim.run).bind(now)
                    .fetch_one(&self.pool).await.map_err(db)
            }
            async fn finish_webhook(
                &self,
                claim: &WebhookClaim,
                outcome: WebhookCompletion,
                done: i64,
            ) -> Result<(), Error> {
                let (id, attempt, run) = (claim.id, claim.attempt, claim.run);
                let mut tx = provider::locks::write(&self.pool).await.map_err(db)?;
                let owned = sqlx::query(dialect::sql(
                    r#"
                        UPDATE ruphish_webhook_jobs
                        SET state=?,code=?,due=?,lease=0
                        WHERE id=?
                        AND attempt=?
                        AND state='running'
                    "#,
                ))
                .bind(outcome.state)
                .bind(outcome.code)
                .bind(outcome.due)
                .bind(id)
                .bind(attempt)
                .execute(&mut *tx)
                .await
                .map_err(db)?
                .rows_affected()
                    == 1;
                sqlx::query(dialect::sql(
                    r#"
                        UPDATE ruphish_webhook_attempts
                        SET finished=?,status=?,code=?
                        WHERE id=?
                        AND finished IS NULL
                    "#,
                ))
                .bind(done)
                .bind(outcome.status.map(i64::from))
                .bind(if owned {
                    outcome.code
                } else {
                    "configuration_changed"
                })
                .bind(run)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
                Ok(dialect::commit(tx).await?)
            }
        }
    };
}
pub(crate) use repository;
