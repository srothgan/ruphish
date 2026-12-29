//! MySQL webhook claims; see `database::shared::webhook`.
use crate::database::mysql as provider;
use provider::InsertId;
crate::database::shared::webhook::repository!();
crate::integrations::payload::repository!(sqlx::MySqlConnection, false);

/// Recover expired claims and reserve one eligible attempt.
async fn claim(
    webhooks: &Integrations,
    clock: i64,
    waiting: &[i64],
) -> Result<Option<WebhookClaim>, Error> {
    let mut tx = provider::locks::write(&webhooks.pool).await.map_err(db)?;
    // Each webhook delivers one job at a time. A claimer skips a webhook another claimer
    // holds and takes the next one with due work, so concurrent claimers never idle on a
    // single webhook while other webhooks wait.
    let candidates: Vec<i64> = sqlx::query_scalar("SELECT j.webhook_id FROM ruphish_webhook_jobs j JOIN webhooks w ON w.id=j.webhook_id AND w.is_active=1 AND (SELECT webhooks_enabled FROM ruphish_settings WHERE id=1) JOIN ruphish_webhook_state s ON s.webhook_id=w.id AND s.revision=j.revision WHERE ((j.state IN ('queued','retry') AND j.due<=?) OR (j.state='running' AND j.lease<=?)) AND NOT (j.webhook_id MEMBER OF(CAST(? AS JSON))) GROUP BY j.webhook_id ORDER BY min(j.due),min(j.id)").bind(clock).bind(clock).bind(serde_json::to_string(waiting).map_err(|_| Error::Internal)?).fetch_all(&mut *tx).await.map_err(db)?;
    let mut claimed = None;
    for webhook in candidates {
        if sqlx::query("SELECT id FROM webhooks WHERE id=? AND is_active=1 FOR UPDATE SKIP LOCKED")
            .bind(webhook)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?
            .is_none()
        {
            continue;
        }
        let expired:Vec<i64> = sqlx::query_scalar("SELECT id FROM ruphish_webhook_jobs WHERE webhook_id=? AND state='running' AND lease<=? FOR UPDATE").bind(webhook).bind(clock).fetch_all(&mut *tx).await.map_err(db)?;
        for id in expired {
            sqlx::query("UPDATE ruphish_webhook_jobs SET state=CASE WHEN attempt>=8 THEN 'failed' ELSE 'retry' END,code='outcome_unconfirmed' WHERE id=?").bind(id).execute(&mut *tx).await.map_err(db)?;
            sqlx::query(provider::worker_sql::WEBHOOK)
                .bind(clock)
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
        }
        let job:Option<i64> = sqlx::query_scalar("SELECT j.id FROM ruphish_webhook_jobs j WHERE j.webhook_id=? AND j.state IN ('queued','retry') AND j.due<=? AND EXISTS(SELECT 1 FROM ruphish_webhook_state s WHERE s.webhook_id=j.webhook_id AND s.revision=j.revision) ORDER BY j.due,j.id LIMIT 1 FOR UPDATE SKIP LOCKED").bind(webhook).bind(clock).fetch_optional(&mut *tx).await.map_err(db)?;
        if job.is_some() {
            claimed = job;
            break;
        }
    }
    let Some(job) = claimed else {
        provider::dialect::commit(tx).await?;
        return Ok(None);
    };
    let row = sqlx::query(
        r#"
            SELECT j.id AS job,j.webhook_id,j.event_id,j.attempt,w.url,w.secret
            FROM ruphish_webhook_jobs j
            JOIN webhooks w ON w.id=j.webhook_id
            JOIN ruphish_webhook_state s ON s.webhook_id=w.id
            AND s.revision=j.revision
            JOIN events e ON e.id=j.event_id
            WHERE j.id=? AND j.state IN ('queued','retry')
            AND j.due<=?
            AND w.is_active=1 AND (SELECT webhooks_enabled FROM ruphish_settings WHERE id=1)
            ORDER BY j.due,j.id LIMIT 1
        "#,
    )
    .bind(job)
    .bind(clock)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    let Some(r) = row else {
        provider::dialect::commit(tx).await?;
        return Ok(None);
    };
    let id: i64 = r.try_get("job").map_err(db)?;
    let event: i64 = r.try_get("event_id").map_err(db)?;
    let attempt: i64 = r.try_get::<i64, _>("attempt").map_err(db)? + 1;
    // Built once per attempt from allowlisted event fields in the campaign's reporting mode.
    let body = match payload(&mut tx, event).await {
        Ok(body) => body,
        // Unpresentable state ends this job with a stored reason: it is never sent with another identity,
        // and it does not hold up the jobs behind it.
        Err(Error::Internal) => {
            sqlx::query("UPDATE ruphish_webhook_jobs SET state='failed',code=? WHERE id=?")
                .bind(crate::integrations::payload::UNPRESENTABLE)
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            provider::dialect::commit(tx).await?;
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    sqlx::query("UPDATE ruphish_webhook_jobs SET state='running',attempt=?,lease=? WHERE id=?")
        .bind(attempt)
        .bind(clock + 30)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    let run =
        sqlx::query("INSERT INTO ruphish_webhook_attempts(job_id,attempt,started) VALUES(?,?,?)")
            .bind(id)
            .bind(attempt)
            .bind(clock)
            .execute(&mut *tx)
            .await
            .map_err(db)?
            .insert_id()
            .map_err(db)?;
    let url = text(&r, "url")?;
    let secret = text(&r, "secret")?;
    provider::dialect::commit(tx).await?;
    Ok(Some(WebhookClaim {
        id,
        webhook: r.try_get("webhook_id").map_err(db)?,
        run,
        event,
        attempt,
        url,
        secret,
        body,
    }))
}
