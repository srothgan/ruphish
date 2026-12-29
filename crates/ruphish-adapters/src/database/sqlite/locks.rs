//! One write transaction owns the whole database, so narrower locks have nothing left to do.
use super::dialect::{Connection, Pool, Transaction};

pub(super) async fn write(pool: &Pool) -> Result<Transaction<'static>, sqlx::Error> {
    pool.begin_with("BEGIN IMMEDIATE").await
}
pub(super) async fn snapshot(pool: &Pool) -> Result<Transaction<'static>, sqlx::Error> {
    pool.begin().await
}
pub(super) async fn exclusive_policy(pool: &Pool) -> Result<Transaction<'static>, sqlx::Error> {
    write(pool).await
}
pub(super) async fn guard(_: &mut Connection, _: &str) -> Result<(), sqlx::Error> {
    Ok(())
}
pub(super) async fn owner(_: &mut Connection, _: i64) -> Result<(), sqlx::Error> {
    Ok(())
}
pub(super) async fn observation(
    _: &mut Connection,
    _: ruphish_application::reporting::Participant,
) -> Result<bool, sqlx::Error> {
    Ok(true)
}
pub(super) async fn campaign(
    c: &mut Connection,
    id: i64,
    _exclusive: bool,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM campaigns WHERE id=?)")
        .bind(id)
        .fetch_one(c)
        .await
}
pub(super) async fn row(_: &mut Connection, _: &'static str, _: i64) -> Result<(), sqlx::Error> {
    Ok(())
}
pub(super) async fn webhook_jobs(_: &mut Connection, _: i64) -> Result<(), sqlx::Error> {
    Ok(())
}
