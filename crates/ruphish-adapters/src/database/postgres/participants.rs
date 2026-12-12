//! PostgreSQL participant allocation and removal; see `database::participants`.
use crate::database::participants::{CAMPAIGN_REMOVAL, PARTICIPANT, RECIPIENT, allocation};
use crate::database::postgres::resource_error;
use ruphish_application::resources::Error;
use sqlx::PgConnection;

/// Allocate one participant per audience row in the caller's launch transaction.
pub(super) async fn allocate(
    c: &mut PgConnection,
    campaign: i64,
    results: &[i64],
) -> Result<(), Error> {
    let participant = crate::sql::placeholders(PARTICIPANT, true);
    let recipient = crate::sql::placeholders(RECIPIENT, true);
    for (result, reference) in allocation(results)? {
        sqlx::query(sqlx::AssertSqlSafe(participant.as_str()))
            .bind(campaign)
            .bind(reference.as_str())
            .execute(&mut *c)
            .await
            .map_err(resource_error)?;
        let linked = sqlx::query(sqlx::AssertSqlSafe(recipient.as_str()))
            .bind(result)
            .bind(campaign)
            .bind(reference.as_str())
            .execute(&mut *c)
            .await
            .map_err(resource_error)?;
        if linked.rows_affected() != 1 {
            return Err(Error::Internal);
        }
    }
    Ok(())
}

/// Remove a campaign's participants and their recipient associations.
pub(super) async fn remove_campaign(
    c: &mut PgConnection,
    campaign: i64,
) -> Result<(), sqlx::Error> {
    for statement in CAMPAIGN_REMOVAL {
        sqlx::query(sqlx::AssertSqlSafe(crate::sql::placeholders(
            statement, true,
        )))
        .bind(campaign)
        .execute(&mut *c)
        .await?;
    }
    Ok(())
}
