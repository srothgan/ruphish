//! The people of one recipient group, stored and removed with a fixed number of statements.
//! Every provider runs the one `repository!` implementation with its own connection type and its
//! own statement for removing people, which binds the group once.

/// `$remove_unshared` deletes the people of a group that no other group contains.
macro_rules! repository {
    ($connection:ty, $postgres:expr, $remove_unshared:expr) => {
        async fn execute(
            c: &mut $connection,
            statement: &str,
            values: &[i64],
        ) -> Result<(), sqlx::Error> {
            let mut query = sqlx::query(sqlx::AssertSqlSafe(crate::sql::placeholders(
                statement, $postgres,
            )));
            for value in values {
                query = query.bind(*value);
            }
            query.execute(c).await.map(|_| ())
        }
        /// Add `members` to an empty group. IDs ascend in this order, which is the order in which
        /// a group is shown. Groups are written one at a time, so the new IDs are all the group's.
        pub(super) async fn add(
            c: &mut $connection,
            group: i64,
            members: &[ruphish_application::resources::Recipient],
        ) -> Result<(), sqlx::Error> {
            let last: i64 = sqlx::query_scalar("SELECT COALESCE(max(id),0) FROM targets")
                .fetch_one(&mut *c)
                .await?;
            crate::database::batch::insert(
                &mut *c,
                "INSERT INTO targets(email,first_name,last_name,position) ",
                members,
                |row, member| {
                    row.push_bind(member.email.clone())
                        .push_bind(member.first_name.clone())
                        .push_bind(member.last_name.clone())
                        .push_bind(member.position.clone());
                },
            )
            .await?;
            execute(
                c,
                "INSERT INTO group_targets(group_id,target_id) SELECT ?,id FROM targets WHERE id>? ORDER BY id",
                &[group, last],
            )
            .await
        }
        /// Empty a group, keeping the people another group still contains.
        pub(super) async fn remove(c: &mut $connection, group: i64) -> Result<(), sqlx::Error> {
            sqlx::query($remove_unshared)
                .bind(group)
                .execute(&mut *c)
                .await?;
            execute(c, "DELETE FROM group_targets WHERE group_id=?", &[group]).await
        }
    };
}
pub(crate) use repository;
