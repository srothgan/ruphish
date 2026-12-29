//! What differs from the other databases in the shared repositories.
use ruphish_application::resources::Error;

pub(super) type Connection = sqlx::SqliteConnection;
pub(super) type Pool = sqlx::SqlitePool;
pub(super) type Row = sqlx::sqlite::SqliteRow;
pub(super) type Transaction<'c> = sqlx::Transaction<'c, sqlx::Sqlite>;

/// A statement of a shared repository, with its parameters as this database expects them.
pub(super) fn sql(statement: impl Into<String>) -> sqlx::AssertSqlSafe<String> {
    sqlx::AssertSqlSafe(crate::sql::placeholders(statement, false))
}
/// The UTC second of a stored time.
pub(super) fn epoch(column: &str) -> String {
    format!("unixepoch({column})")
}
/// A local commit either happened or failed; there is no lost acknowledgement.
pub(super) async fn commit(tx: Transaction<'_>) -> Result<(), ruphish_application::storage::Error> {
    tx.commit().await.map_err(super::storage_error)
}
/// Text columns have no length limit here.
pub(super) fn bounded_resource(_: &ruphish_application::resources::Input) -> Result<(), Error> {
    Ok(())
}
pub(super) fn bounded(_: &ruphish_application::delivery::MessageInput) -> Result<(), Error> {
    Ok(())
}
/// Matches the IDs that [`ids`] binds.
pub(super) const AMONG_IDS: &str = "IN (SELECT value FROM json_each(?))";
pub(super) fn ids(ids: &[i64]) -> Result<String, Error> {
    serde_json::to_string(ids).map_err(|_| Error::Internal)
}
/// An insert whose generated ID [`inserted`] returns.
pub(super) fn insert(statement: &str) -> sqlx::AssertSqlSafe<String> {
    sql(statement)
}
pub(super) async fn inserted(
    query: sqlx::query::Query<'_, sqlx::Sqlite, sqlx::sqlite::SqliteArguments>,
    c: &mut Connection,
) -> Result<i64, sqlx::Error> {
    Ok(query.execute(c).await?.last_insert_rowid())
}
/// Whether parameters are numbered.
pub(super) const POSTGRES: bool = false;
/// Name of this database for the shared sorting and reporting expressions.
pub(super) const NAME: &str = "sqlite";
/// Name of the 64-bit type in a cast.
pub(super) const BIGINT: &str = "BIGINT";
/// The write transaction already owns every row.
pub(super) const FOR_UPDATE: &str = "";
/// The text at a dotted path of a stored JSON object.
pub(super) fn json_text(column: &str, path: &str) -> String {
    format!("json_extract({column},'$.{path}')")
}
/// The current time as an application timestamp.
pub(super) const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ','now')";
/// Smallest and largest of several values in one row.
pub(super) const LEAST: &str = "min";
pub(super) const GREATEST: &str = "max";
/// How this database counts the uses of a resource.
pub(super) const SUMMARIES: crate::resources::summaries::Dialect =
    crate::resources::summaries::Dialect::Sqlite;
/// The write transaction already owns every row.
pub(super) const FOR_SHARE: &str = "";
/// The column `key`.
pub(super) const KEY: &str = "key";
/// Text columns have no length limit here.
pub(super) fn bounded_name(_: &str) -> Result<(), Error> {
    Ok(())
}
