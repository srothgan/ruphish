//! Attribution is written only by authenticated management transactions.

macro_rules! repository {
    () => {
        use provider::dialect;
        use ruphish_application::resources::Error;
        use ruphish_domain::attribution::Attribution;
        use sqlx::Row;

        pub(super) fn read(row: &dialect::Row, creator: &str) -> Result<Attribution, Error> {
            read_at(
                row,
                creator,
                row.try_get("created_at")
                    .map_err(provider::resource_error)?,
            )
        }

        pub(super) fn read_at(
            row: &dialect::Row,
            creator: &str,
            created_at: Option<String>,
        ) -> Result<Attribution, Error> {
            Ok(Attribution {
                created_at,
                created_by: row.try_get(creator).map_err(provider::resource_error)?,
                edited_by: row.try_get("edited_by").map_err(provider::resource_error)?,
                edited_at: row.try_get("edited_at").map_err(provider::resource_error)?,
            })
        }

        pub(super) async fn edit(
            c: &mut dialect::Connection,
            table: &'static str,
            id: i64,
            actor: i64,
            at: &str,
        ) -> Result<(), Error> {
            sqlx::query(dialect::sql(format!(
                "UPDATE {table} SET edited_by=?,edited_at=? WHERE id=?"
            )))
            .bind(actor)
            .bind(at)
            .bind(id)
            .execute(c)
            .await
            .map_err(provider::resource_error)?;
            Ok(())
        }

        /// Capture every display dependency before a management transaction commits.
        pub(super) async fn saved<T: ruphish_application::attribution::Attributed>(
            c: &mut dialect::Connection,
            record: T,
        ) -> Result<ruphish_application::attribution::Saved<T>, Error> {
            let ids = ruphish_application::attribution::identity_ids(record.attributions());
            let identities = provider::accounts::display_identities(c, &ids).await?;
            Ok(ruphish_application::attribution::Saved { record, identities })
        }
    };
}
pub(crate) use repository;
