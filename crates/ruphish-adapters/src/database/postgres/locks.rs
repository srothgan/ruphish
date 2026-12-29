//! PostgreSQL ownership for multi-row invariants, scoped to the current transaction.
use sqlx::PgConnection;

pub(super) async fn write(
    pool: &sqlx::PgPool,
) -> Result<sqlx::Transaction<'static, sqlx::Postgres>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SELECT id FROM ruphish_settings WHERE id=1 FOR SHARE")
        .fetch_one(&mut *tx)
        .await?;
    Ok(tx)
}

pub(super) async fn snapshot(
    pool: &sqlx::PgPool,
) -> Result<sqlx::Transaction<'static, sqlx::Postgres>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Serialize one invariant, including the first writer, without an application mutex.
pub(super) async fn guard(c: &mut PgConnection, scope: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO ruphish_write_guards(scope) VALUES($1) ON CONFLICT (scope) DO NOTHING",
    )
    .bind(scope)
    .execute(&mut *c)
    .await?;
    sqlx::query("SELECT scope FROM ruphish_write_guards WHERE scope=$1 FOR UPDATE")
        .bind(scope)
        .fetch_one(c)
        .await?;
    Ok(())
}

/// Account rows fence authorization changes and deletion against authenticated writes.
pub(super) async fn owner(c: &mut PgConnection, id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT id FROM users WHERE id=$1 FOR UPDATE")
        .bind(id)
        .fetch_optional(c)
        .await?;
    Ok(())
}

pub(super) async fn campaign(
    c: &mut PgConnection,
    id: i64,
    exclusive: bool,
) -> Result<bool, sqlx::Error> {
    let query = if exclusive {
        "SELECT id FROM campaigns WHERE id=$1 FOR UPDATE"
    } else {
        "SELECT id FROM campaigns WHERE id=$1 FOR SHARE"
    };
    Ok(sqlx::query(query)
        .bind(id)
        .fetch_optional(c)
        .await?
        .is_some())
}

/// Exclusive installation boundary, acquired before any account or resource locks.
pub(super) async fn exclusive_policy(
    pool: &sqlx::PgPool,
) -> Result<sqlx::Transaction<'static, sqlx::Postgres>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SELECT id FROM ruphish_settings WHERE id=1 FOR UPDATE")
        .fetch_one(&mut *tx)
        .await?;
    Ok(tx)
}

/// Serialize the observations of one participant against each other, for receipt deduplication, and
/// against completing the campaign or disabling its domain. False once the campaign is gone.
pub(super) async fn observation(
    c: &mut PgConnection,
    participant: ruphish_application::reporting::Participant,
) -> Result<bool, sqlx::Error> {
    let id = participant.campaign().get();
    if !campaign(c, id, false).await? {
        return Ok(false);
    }
    sqlx::query("SELECT c.id,d.id FROM campaigns c JOIN ruphish_campaign_domains cd ON cd.campaign_id=c.id JOIN ruphish_domains d ON d.id=cd.domain_id WHERE c.id=$1 FOR SHARE")
        .bind(id)
        .fetch_optional(&mut *c)
        .await?;
    sqlx::query("SELECT id FROM ruphish_participants WHERE id=$1 FOR UPDATE")
        .bind(participant.id().get())
        .fetch_optional(c)
        .await?;
    Ok(true)
}

/// Keep one record as it is until the transaction ends.
pub(super) async fn row(
    c: &mut PgConnection,
    table: &'static str,
    id: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT id FROM {table} WHERE id=$1 FOR UPDATE"
    )))
    .bind(id)
    .fetch_optional(c)
    .await?;
    Ok(())
}
/// Delivery completion locks jobs before attempts; deletion must use that order too.
pub(super) async fn webhook_jobs(c: &mut PgConnection, webhook: i64) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT id FROM ruphish_webhook_jobs WHERE webhook_id=$1 ORDER BY id FOR UPDATE")
        .bind(webhook)
        .fetch_all(c)
        .await?;
    Ok(())
}
