//! Atomic session persistence; framework behavior lives in the bridge of `database::sessions`.

macro_rules! repository {
    () => {
        use provider::dialect;
        use provider::storage_error;
        use ruphish_application::storage::{Error, SessionRecord, Sessions as Repository};
        use sqlx::Row;

        pub struct Sessions {
            pool: dialect::Pool,
        }
        impl Sessions {
            pub fn new(pool: dialect::Pool) -> Self {
                Self { pool }
            }
        }
        #[async_trait::async_trait]
        impl Repository for Sessions {
            async fn cleanup(&self, now: i64) -> Result<(), Error> {
                sqlx::query(dialect::sql(
                    "DELETE FROM ruphish_sessions WHERE expires<=?",
                ))
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(storage_error)?;
                Ok(())
            }
            /// Load/create a persistent cookie-protection key atomically, without logging it.
            async fn cookie_key(&self) -> Result<[u8; 64], Error> {
                let mut tx = provider::locks::write(&self.pool)
                    .await
                    .map_err(storage_error)?;
                provider::locks::guard(&mut tx, "cookie-key")
                    .await
                    .map_err(storage_error)?;
                let stored: Option<Vec<u8>> =
                    sqlx::query_scalar("SELECT value FROM ruphish_secrets WHERE name='cookie-key'")
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(storage_error)?;
                let key = if let Some(key) = stored {
                    if key.len() != 64 {
                        return Err(Error::Invalid("Invalid stored cookie key".into()));
                    }
                    key
                } else {
                    let mut key = vec![0; 64];
                    getrandom::fill(&mut key)
                        .map_err(|_| Error::Invalid("OS randomness unavailable".into()))?;
                    sqlx::query(dialect::sql(
                        "INSERT INTO ruphish_secrets(name,value) VALUES('cookie-key',?)",
                    ))
                    .bind(&key)
                    .execute(&mut *tx)
                    .await
                    .map_err(storage_error)?;
                    key
                };
                dialect::commit(tx).await?;
                key.try_into()
                    .map_err(|_| Error::Invalid("Invalid stored cookie key".into()))
            }
            async fn create(&self, record: &SessionRecord) -> Result<bool, Error> {
                match sqlx::query(dialect::sql(
                    "INSERT INTO ruphish_sessions(id,data,expires) VALUES(?,?,?)",
                ))
                .bind(&record.id)
                .bind(&record.data)
                .bind(record.expires)
                .execute(&self.pool)
                .await
                {
                    Ok(_) => Ok(true),
                    Err(sqlx::Error::Database(error)) if error.is_unique_violation() => Ok(false),
                    Err(error) => Err(storage_error(error)),
                }
            }

            async fn save(&self, record: &SessionRecord, now: i64) -> Result<bool, Error> {
                let changed = sqlx::query(dialect::sql(
                    "UPDATE ruphish_sessions SET data=?,expires=? WHERE id=? AND expires>?",
                ))
                .bind(&record.data)
                .bind(record.expires)
                .bind(&record.id)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(storage_error)?;
                Ok(changed.rows_affected() == 1)
            }
            async fn load(&self, id: &str, now: i64) -> Result<Option<SessionRecord>, Error> {
                let row = sqlx::query(dialect::sql(
                    "SELECT data,expires FROM ruphish_sessions WHERE id=? AND expires>?",
                ))
                .bind(id)
                .bind(now)
                .fetch_optional(&self.pool)
                .await
                .map_err(storage_error)?;
                row.map(|row| {
                    Ok(SessionRecord {
                        id: id.to_owned(),
                        data: row.try_get("data").map_err(storage_error)?,
                        expires: row.try_get("expires").map_err(storage_error)?,
                    })
                })
                .transpose()
            }
            async fn delete(&self, id: &str) -> Result<(), Error> {
                sqlx::query(dialect::sql("DELETE FROM ruphish_sessions WHERE id=?"))
                    .bind(id)
                    .execute(&self.pool)
                    .await
                    .map_err(storage_error)?;
                Ok(())
            }
        }
    };
}
pub(crate) use repository;
