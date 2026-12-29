//! MySQL mailbox claims; see `database::shared::mailbox`.
use crate::database::mysql as provider;
use provider::InsertId;
crate::database::shared::mailbox::repository!();

/// Recover expired claims and reserve one eligible mailbox.
async fn claim(mailboxes: &Integrations, clock: i64) -> Result<Option<MailboxClaim>, Error> {
    let mut tx = provider::locks::write(&mailboxes.pool).await.map_err(db)?;
    let row = sqlx::query(
        r#"
            SELECT m.*
            FROM ruphish_mailboxes m
            WHERE m.enabled=1 AND (SELECT reporting_mailboxes_enabled FROM ruphish_settings WHERE id=1)
            AND m.next_check<=?
            AND m.lease<=?

            ORDER BY m.next_check,m.id LIMIT 1 FOR UPDATE SKIP LOCKED
        "#,
    )
            .bind(clock)
    .bind(clock)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    let Some(r) = row else {
        provider::dialect::commit(tx).await?;
        return Ok(None);
    };
    let c = config(&r)?;
    sqlx::query(provider::worker_sql::MAILBOX)
        .bind(clock)
        .bind(c.id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    let frequency = u32::try_from(r.try_get::<i64, _>("frequency").map_err(db)?)
        .map_err(|_| Error::Internal)?;
    let failures =
        u32::try_from(r.try_get::<i64, _>("failures").map_err(db)?).map_err(|_| Error::Internal)?;
    sqlx::query("UPDATE ruphish_mailboxes SET lease=? WHERE id=?")
        .bind(clock + 60)
        .bind(c.id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    let run = sqlx::query("INSERT INTO ruphish_mailbox_runs(mailbox_id,started) VALUES(?,?)")
        .bind(c.id)
        .bind(clock)
        .execute(&mut *tx)
        .await
        .map_err(db)?
        .insert_id()
        .map_err(db)?;
    provider::dialect::commit(tx).await?;
    Ok(Some(MailboxClaim {
        config: c,
        run,
        lease_until: clock + 60,
        frequency,
        failures,
    }))
}
