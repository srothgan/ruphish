//! PostgreSQL delivery claims; see `database::shared::queue`.
use crate::database::postgres as provider;
crate::database::shared::queue::repository!();

const COOL_DOWN: &str = "INSERT INTO ruphish_profile_cooldown VALUES(?,?,?,?) ON CONFLICT (profile_id) DO UPDATE SET until_time=GREATEST(ruphish_profile_cooldown.until_time,excluded.until_time),revision=excluded.revision,blocked=excluded.blocked";

/// The next eligible delivery with the latest turn among its competitors, in the transaction that
/// will claim it.
async fn choose(
    pool: &dialect::Pool,
    now: i64,
    waiting: &[i64],
) -> Result<Option<(dialect::Transaction<'static>, dialect::Row, i64)>, Error> {
    recover(pool, now).await?;
    let mut tx = provider::locks::write(pool).await.map_err(storage)?;
    provider::locks::guard(&mut tx, "delivery-claims")
        .await
        .map_err(storage)?;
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
    let row = candidate(&mut tx, now, (&closed, waiting), None).await?;
    let Some(row) = row else {
        dialect::commit(tx).await?;
        return Ok(None);
    };
    let candidate_id: i64 = row.try_get("result_id").map_err(storage)?;
    let latest = row.try_get("latest_claim").map_err(storage)?;
    let campaign_id: i64 = row.try_get("campaign_id").map_err(storage)?;
    if !provider::locks::campaign(&mut tx, campaign_id, true)
        .await
        .map_err(storage)?
    {
        return Ok(None);
    }
    let Some(row) = candidate(&mut tx, now, (&closed, waiting), Some(candidate_id)).await? else {
        return Ok(None);
    };
    Ok(Some((tx, row, latest)))
}

async fn recover(pool: &dialect::Pool, now: i64) -> Result<(), Error> {
    let campaigns:Vec<i64>=sqlx::query_scalar("SELECT DISTINCT campaign_id FROM ruphish_delivery WHERE state IN ('preparing','submitting') AND lease_until<=$1 ORDER BY campaign_id LIMIT 100").bind(now).fetch_all(pool).await.map_err(storage)?;
    for campaign in campaigns {
        let mut tx = provider::locks::write(pool).await.map_err(storage)?;
        if !provider::locks::campaign(&mut tx, campaign, true)
            .await
            .map_err(storage)?
        {
            continue;
        }
        // A renewal that arrives now waits for this recovery and then finds its claim lost, instead
        // of extending a claim whose attempt already ended.
        sqlx::query("SELECT result_id FROM ruphish_delivery WHERE state IN ('preparing','submitting') AND lease_until<=$1 AND campaign_id=$2 FOR UPDATE").bind(now).bind(campaign).fetch_all(&mut *tx).await.map_err(storage)?;
        sqlx::query(provider::worker_sql::DELIVERY_PREPARING)
            .bind(now)
            .bind(now)
            .bind(campaign)
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
        sqlx::query("UPDATE ruphish_delivery SET state='ready',lease_until=0 WHERE state='preparing' AND lease_until<=$1 AND campaign_id=$2").bind(now).bind(campaign).execute(&mut *tx).await.map_err(storage)?;
        sqlx::query(provider::worker_sql::DELIVERY_SUBMITTING)
            .bind(now)
            .bind(now)
            .bind(campaign)
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
        let lost: Vec<i64> = sqlx::query_scalar("SELECT result_id FROM ruphish_delivery WHERE state='submitting' AND lease_until<=$1 AND campaign_id=$2 ORDER BY result_id").bind(now).bind(campaign).fetch_all(&mut *tx).await.map_err(storage)?;
        let time = stamp(now)?;
        for result in lost {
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
        sqlx::query("UPDATE ruphish_delivery SET state='unknown',code='delivery_outcome_unknown' WHERE state='submitting' AND lease_until<=$1 AND campaign_id=$2").bind(now).bind(campaign).execute(&mut *tx).await.map_err(storage)?;
        dialect::commit(tx).await?;
    }
    Ok(())
}

async fn candidate(
    c: &mut dialect::Connection,
    now: i64,
    (closed, waiting): (&[i64], &[i64]),
    id: Option<i64>,
) -> Result<Option<dialect::Row>, Error> {
    let statement = if id.is_some() {
        provider::worker_sql::RECHECK
    } else {
        provider::worker_sql::CANDIDATE
    };
    let query = sqlx::query(statement)
        .bind(now)
        .bind(closed)
        .bind(waiting)
        .bind(now)
        .bind(now);
    match id {
        Some(id) => query.bind(id),
        None => query,
    }
    .fetch_optional(c)
    .await
    .map_err(storage)
}
