//! SQLite delivery claims; see `database::shared::queue`.
use crate::database::sqlite as provider;
crate::database::shared::queue::repository!();

const COOL_DOWN: &str = "INSERT INTO ruphish_profile_cooldown VALUES(?,?,?,?) ON CONFLICT(profile_id) DO UPDATE SET until_time=max(until_time,excluded.until_time),revision=excluded.revision,blocked=excluded.blocked";

/// The next eligible delivery with the latest turn among its competitors, in the transaction that
/// will claim it.
async fn choose(
    pool: &dialect::Pool,
    now: i64,
    waiting: &[i64],
) -> Result<Option<(dialect::Transaction<'static>, dialect::Row, i64)>, Error> {
    let mut tx = provider::locks::write(pool).await.map_err(storage)?;
    sqlx::query(provider::worker_sql::DELIVERY_PREPARING)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
    sqlx::query(dialect::sql("UPDATE ruphish_delivery SET state='ready',lease_until=0 WHERE state='preparing' AND lease_until<=?")).bind(now).execute(&mut *tx).await.map_err(storage)?;
    sqlx::query(provider::worker_sql::DELIVERY_SUBMITTING)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
    let lost: Vec<(i64, i64)> = sqlx::query_as(dialect::sql("SELECT campaign_id,result_id FROM ruphish_delivery WHERE state='submitting' AND lease_until<=? ORDER BY result_id")).bind(now).fetch_all(&mut *tx).await.map_err(storage)?;
    let time = stamp(now)?;
    for (campaign, result) in lost {
        let subject = provider::participants::subject(
            &mut tx,
            ruphish_domain::reporting::CampaignId::new(campaign),
            ruphish_domain::reporting::RecipientId::new(result),
        )
        .await
        .map_err(storage)?;
        events::record(&mut tx, &NewEvent::outcome_unknown(subject, &time))
            .await
            .map_err(storage)?;
    }
    sqlx::query(dialect::sql("UPDATE ruphish_delivery SET state='unknown',code='delivery_outcome_unknown' WHERE state='submitting' AND lease_until<=?")).bind(now).execute(&mut *tx).await.map_err(storage)?;
    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ruphish_delivery WHERE state IN ('preparing','submitting')",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(storage)?;
    if active >= 4 {
        dialect::commit(tx).await?;
        return Ok(None);
    }
    let hours = sqlx::query_as(provider::worker_sql::WORKING_HOURS)
        .bind(now)
        .fetch_all(&mut *tx)
        .await
        .map_err(storage)?;
    let closed = working_hours::closed(hours, now)?;
    let row = sqlx::query(provider::worker_sql::CANDIDATE)
        .bind(now)
        .bind(serde_json::to_string(&closed).map_err(|_| Error::Internal)?)
        .bind(serde_json::to_string(waiting).map_err(|_| Error::Internal)?)
        .bind(now)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(storage)?;
    let Some(row) = row else {
        dialect::commit(tx).await?;
        return Ok(None);
    };
    let latest = row.try_get("latest_claim").map_err(storage)?;
    Ok(Some((tx, row, latest)))
}
