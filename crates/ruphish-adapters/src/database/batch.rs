//! Inserts of many rows with few statements, on every provider.
use sqlx::{Connection, Database, Executor, IntoArguments, QueryBuilder, query_builder::Separated};

/// Rows per statement. The widest row binds seven values; SQLite accepts 32,766 for one
/// statement, MySQL and PostgreSQL 65,535.
const ROWS: usize = 1000;

/// Insert `rows` in their order.
pub(crate) async fn insert<C: Connection, T>(
    c: &mut C,
    into: &str,
    rows: &[T],
    mut bind: impl FnMut(&mut Separated<'_, C::Database, &'static str>, &T),
) -> Result<(), sqlx::Error>
where
    <C::Database as Database>::Arguments: IntoArguments<C::Database>,
    for<'c> &'c mut C: Executor<'c, Database = C::Database>,
{
    for batch in rows.chunks(ROWS) {
        let mut statement = QueryBuilder::<C::Database>::new(into);
        statement.push_values(batch, |mut row, value| bind(&mut row, value));
        statement.build().execute(&mut *c).await?;
    }
    Ok(())
}
