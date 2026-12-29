//! What differs from the other databases in the shared repositories.
use ruphish_application::resources::Error;

pub(super) type Connection = sqlx::MySqlConnection;
pub(super) type Pool = sqlx::MySqlPool;
pub(super) type Row = sqlx::mysql::MySqlRow;
pub(super) type Transaction<'c> = sqlx::Transaction<'c, sqlx::MySql>;

/// A statement of a shared repository, with its parameters as this database expects them.
pub(super) fn sql(statement: impl Into<String>) -> sqlx::AssertSqlSafe<String> {
    sqlx::AssertSqlSafe(crate::sql::placeholders(statement, false))
}
/// The UTC second of a stored time; none before the year 1000, which marks an unset time.
pub(super) fn epoch(column: &str) -> String {
    format!(
        "(CASE WHEN {column}>='1000' THEN TIMESTAMPDIFF(SECOND,'1970-01-01 00:00:00',CAST(REPLACE(LEFT({column},19),'T',' ') AS DATETIME)) END)"
    )
}
/// Losing the acknowledgement of a commit is not a rollback.
pub(super) async fn commit(tx: Transaction<'_>) -> Result<(), ruphish_application::storage::Error> {
    tx.commit().await.map_err(super::commit_error)
}
/// Reject text that the column would shorten or refuse.
pub(super) fn bounded_resource(value: &ruphish_application::resources::Input) -> Result<(), Error> {
    crate::database::text::resource(value)
}
pub(super) fn bounded(message: &ruphish_application::delivery::MessageInput) -> Result<(), Error> {
    crate::database::text::preview(message)
}
/// Matches the IDs that [`ids`] binds.
pub(super) const AMONG_IDS: &str =
    "IN (SELECT id FROM JSON_TABLE(?, '$[*]' COLUMNS(id BIGINT PATH '$')) requested)";
pub(super) fn ids(ids: &[i64]) -> Result<String, Error> {
    serde_json::to_string(ids).map_err(|_| Error::Internal)
}
/// An insert whose generated ID [`inserted`] returns.
pub(super) fn insert(statement: &str) -> sqlx::AssertSqlSafe<String> {
    sql(statement)
}
pub(super) async fn inserted(
    query: sqlx::query::Query<'_, sqlx::MySql, sqlx::mysql::MySqlArguments>,
    c: &mut Connection,
) -> Result<i64, sqlx::Error> {
    use super::InsertId;
    query.execute(c).await?.insert_id()
}
/// Whether parameters are numbered.
pub(super) const POSTGRES: bool = false;
/// Name of this database for the shared sorting and reporting expressions.
pub(super) const NAME: &str = "mysql";
/// Name of the 64-bit type in a cast.
pub(super) const BIGINT: &str = "SIGNED";
/// Locks the selected rows until the transaction ends.
pub(super) const FOR_UPDATE: &str = " FOR UPDATE";
/// The text at a dotted path of a stored JSON object.
pub(super) fn json_text(column: &str, path: &str) -> String {
    format!("JSON_UNQUOTE(JSON_EXTRACT({column},'$.{path}')) COLLATE utf8mb4_0900_bin")
}
/// The current time as an application timestamp.
pub(super) const NOW: &str = "DATE_FORMAT(UTC_TIMESTAMP(6),'%Y-%m-%dT%H:%i:%s.%fZ')";
/// Smallest and largest of several values in one row.
pub(super) const LEAST: &str = "least";
pub(super) const GREATEST: &str = "greatest";
/// How this database counts the uses of a resource.
pub(super) const SUMMARIES: crate::resources::summaries::Dialect =
    crate::resources::summaries::Dialect::Mysql;
/// Keeps the selected rows unchanged until the transaction ends.
pub(super) const FOR_SHARE: &str = " FOR SHARE";
/// The column `key`, a reserved word here.
pub(super) const KEY: &str = "`key`";
/// Reject a name that the column would shorten or refuse.
pub(super) fn bounded_name(name: &str) -> Result<(), Error> {
    crate::database::text::bounded(name, 255)
}
