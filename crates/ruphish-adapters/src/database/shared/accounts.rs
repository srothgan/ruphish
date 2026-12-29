//! Account transactions over the preserved Gophish schema.
//! The invoking module supplies the `ADVANCE_EPOCH` and `SAVE_PREFERENCES` upserts.

macro_rules! repository {
    () => {
        use provider::dialect;
        use ruphish_application::auth::{
            Account, DisplayIdentity, Error, Identity, Repository, Role, Write,
        };
        use ruphish_domain::account::{Permission, preserve_administrator};
        use sqlx::Row;

        /// SQLx account repository; authorization is rechecked within every write transaction.
        #[derive(Clone)]
        pub struct Accounts {
            pool: dialect::Pool,
        }
        impl Accounts {
            /// Compose with the startup-owned pool.
            pub fn new(pool: dialect::Pool) -> Self {
                Self { pool }
            }
        }

        fn storage(error: sqlx::Error) -> Error {
            if error
                .as_database_error()
                .is_some_and(|e| e.is_unique_violation())
            {
                Error::Conflict
            } else {
                Error::Storage(provider::storage_error(error))
            }
        }

        pub(super) async fn account(
            connection: &mut dialect::Connection,
            id: i64,
        ) -> Result<Account, Error> {
            let row = sqlx::query(dialect::sql("SELECT u.*,COALESCE(a.epoch,0) AS epoch,p.language,p.format_locale,p.time_zone,p.show_utc_offset FROM users u LEFT JOIN ruphish_auth_state a ON a.user_id=u.id LEFT JOIN ruphish_user_preferences p ON p.user_id=u.id WHERE u.id=?"))
                .bind(id).fetch_optional(&mut *connection).await.map_err(storage)?.ok_or(Error::NotFound)?;
            let role_id: i64 = row.try_get("role_id").map_err(storage)?;
            let role_row = sqlx::query(dialect::sql(
                "SELECT id,slug,name,description FROM roles WHERE id=?",
            ))
            .bind(role_id)
            .fetch_optional(&mut *connection)
            .await
            .map_err(storage)?
            .ok_or(Error::RoleNotFound)?;
            let permissions = sqlx::query_scalar(dialect::sql("SELECT p.slug FROM permissions p JOIN role_permissions rp ON rp.permission_id=p.id WHERE rp.role_id=? ORDER BY p.slug")).bind(role_id).fetch_all(&mut *connection).await.map_err(storage)?;
            decode_account(row, role(role_row, permissions)?)
        }
        fn decode_account(row: dialect::Row, role: Role) -> Result<Account, Error> {
            let text = |name: &str| -> Result<String, Error> {
                Ok(row
                    .try_get::<Option<String>, _>(name)
                    .map_err(storage)?
                    .unwrap_or_default())
            };
            Ok(Account {
                preferences: ruphish_application::auth::Preferences {
                    language: row.try_get("language").map_err(storage)?,
                    format_locale: row.try_get("format_locale").map_err(storage)?,
                    time_zone: row.try_get("time_zone").map_err(storage)?,
                    show_utc_offset: row
                        .try_get::<Option<bool>, _>("show_utc_offset")
                        .map_err(storage)?
                        .unwrap_or(true),
                },
                identity: Identity {
                    id: row.try_get("id").map_err(storage)?,
                    epoch: row.try_get("epoch").map_err(storage)?,
                },
                username: text("username")?,
                hash: text("hash")?,
                api_key: text("api_key")?,
                role,
                password_change_required: row
                    .try_get::<Option<bool>, _>("password_change_required")
                    .map_err(storage)?
                    .unwrap_or(false),
                account_locked: row
                    .try_get::<Option<bool>, _>("account_locked")
                    .map_err(storage)?
                    .unwrap_or(false),
                last_login: text("last_login")?,
            })
        }
        fn role(row: dialect::Row, permissions: Vec<String>) -> Result<Role, Error> {
            Ok(Role {
                id: row.try_get("id").map_err(storage)?,
                slug: row.try_get("slug").map_err(storage)?,
                name: row.try_get("name").map_err(storage)?,
                description: row.try_get("description").map_err(storage)?,
                permissions,
            })
        }
        async fn bump(connection: &mut dialect::Connection, id: i64) -> Result<(), Error> {
            sqlx::query(dialect::sql(ADVANCE_EPOCH))
                .bind(id)
                .execute(connection)
                .await
                .map_err(storage)?;
            Ok(())
        }
        /// Count unlocked accounts whose role grants administration, whatever the role is called.
        async fn administrators(connection: &mut dialect::Connection) -> Result<i64, Error> {
            sqlx::query_scalar(dialect::sql("SELECT count(*) FROM users u WHERE COALESCE(u.account_locked,FALSE)=FALSE AND EXISTS(SELECT 1 FROM role_permissions rp JOIN permissions p ON p.id=rp.permission_id WHERE rp.role_id=u.role_id AND p.slug=?)"))
                .bind(Permission::Administer.slug())
                .fetch_one(connection)
                .await
                .map_err(storage)
        }
        fn random_key() -> Result<String, Error> {
            let mut bytes = [0; 32];
            getrandom::fill(&mut bytes).map_err(|_| Error::Internal)?;
            Ok(hex::encode(bytes))
        }

        #[async_trait::async_trait]
        impl Repository for Accounts {
            async fn display_identities(&self, ids: &[i64]) -> Result<Vec<DisplayIdentity>, Error> {
                if ids.is_empty() {
                    return Ok(Vec::new());
                }
                let mut connection = self.pool.acquire().await.map_err(storage)?;
                display_identities(&mut connection, ids).await
            }
            async fn by_id(&self, id: i64) -> Result<Account, Error> {
                let mut tx = provider::locks::snapshot(&self.pool)
                    .await
                    .map_err(storage)?;
                let result = account(&mut tx, id).await?;
                dialect::commit(tx).await?;
                Ok(result)
            }
            async fn by_name(&self, name: &str) -> Result<Account, Error> {
                let mut connection = provider::locks::snapshot(&self.pool)
                    .await
                    .map_err(storage)?;
                let id = sqlx::query_scalar(dialect::sql("SELECT id FROM users WHERE username=?"))
                    .bind(name)
                    .fetch_optional(&mut *connection)
                    .await
                    .map_err(storage)?
                    .ok_or(Error::NotFound)?;
                let result = account(&mut connection, id).await?;
                dialect::commit(connection).await?;
                Ok(result)
            }
            async fn by_key(&self, key: &str) -> Result<Account, Error> {
                if key.is_empty() {
                    return Err(Error::InvalidCredentials);
                }
                let mut connection = provider::locks::snapshot(&self.pool)
                    .await
                    .map_err(storage)?;
                let id = sqlx::query_scalar(dialect::sql("SELECT id FROM users WHERE api_key=?"))
                    .bind(key)
                    .fetch_optional(&mut *connection)
                    .await
                    .map_err(storage)?
                    .ok_or(Error::InvalidCredentials)?;
                let result = account(&mut connection, id).await?;
                dialect::commit(connection).await?;
                Ok(result)
            }
            async fn list(&self, caller: Identity) -> Result<Vec<Account>, Error> {
                let mut tx = provider::locks::snapshot(&self.pool)
                    .await
                    .map_err(storage)?;
                let actor = account(&mut tx, caller.id).await?;
                actor.authenticate(caller)?;
                actor.require(Permission::Administer)?;
                let rows = sqlx::query("SELECT u.*,COALESCE(a.epoch,0) AS epoch,p.language,p.format_locale,p.time_zone,p.show_utc_offset FROM users u LEFT JOIN ruphish_auth_state a ON a.user_id=u.id LEFT JOIN ruphish_user_preferences p ON p.user_id=u.id ORDER BY u.id")
                    .fetch_all(&mut *tx).await.map_err(storage)?;
                let role_rows = sqlx::query("SELECT id,slug,name,description FROM roles WHERE EXISTS(SELECT 1 FROM users WHERE users.role_id=roles.id)")
                    .fetch_all(&mut *tx).await.map_err(storage)?;
                let permission_rows = sqlx::query("SELECT rp.role_id,p.slug FROM permissions p JOIN role_permissions rp ON rp.permission_id=p.id WHERE EXISTS(SELECT 1 FROM users WHERE users.role_id=rp.role_id) ORDER BY p.slug")
                    .fetch_all(&mut *tx).await.map_err(storage)?;
                let mut permissions = std::collections::BTreeMap::<i64, Vec<String>>::new();
                for row in permission_rows {
                    permissions
                        .entry(row.try_get("role_id").map_err(storage)?)
                        .or_default()
                        .push(row.try_get("slug").map_err(storage)?);
                }
                let mut roles = std::collections::BTreeMap::new();
                for row in role_rows {
                    let id: i64 = row.try_get("id").map_err(storage)?;
                    roles.insert(id, role(row, permissions.remove(&id).unwrap_or_default())?);
                }
                let mut users = Vec::with_capacity(rows.len());
                for row in rows {
                    let role_id: i64 = row.try_get("role_id").map_err(storage)?;
                    let role = roles.get(&role_id).ok_or(Error::RoleNotFound)?.clone();
                    users.push(decode_account(row, role)?);
                }
                dialect::commit(tx).await?;
                Ok(users)
            }
            async fn write(
                &self,
                caller: Identity,
                write: Write,
            ) -> Result<Option<Account>, Error> {
                let mut tx = provider::locks::write(&self.pool).await.map_err(storage)?;
                if matches!(&write, Write::Save { .. } | Write::Delete(_)) {
                    provider::locks::guard(&mut tx, "accounts")
                        .await
                        .map_err(storage)?;
                }
                let target = match &write {
                    Write::Save {
                        target: Some(target),
                        ..
                    } => target.id,
                    Write::Delete(id) => *id,
                    _ => caller.id,
                };
                provider::locks::guard(&mut tx, "shared-resources")
                    .await
                    .map_err(storage)?;
                for id in [caller.id.min(target), caller.id.max(target)] {
                    provider::locks::owner(&mut tx, id).await.map_err(storage)?;
                }
                let actor = account(&mut tx, caller.id).await?;
                actor.authenticate(caller)?;
                let result_id = match write {
                    Write::Preferences(preferences) => {
                        actor.require_setup()?;
                        preferences.validation().finish()?;
                        sqlx::query(dialect::sql(SAVE_PREFERENCES))
                            .bind(caller.id)
                            .bind(preferences.language)
                            .bind(preferences.format_locale)
                            .bind(preferences.time_zone)
                            .bind(preferences.show_utc_offset)
                            .execute(&mut *tx)
                            .await
                            .map_err(storage)?;
                        Some(caller.id)
                    }
                    Write::Login => {
                        sqlx::query(dialect::sql("UPDATE users SET last_login=? WHERE id=?"))
                            .bind(ruphish_application::datetime::utc(
                                ruphish_application::datetime::now(),
                            ))
                            .bind(caller.id)
                            .execute(&mut *tx)
                            .await
                            .map_err(storage)?;
                        Some(caller.id)
                    }
                    Write::Password {
                        expected_hash,
                        hash,
                    } => {
                        if actor.hash != expected_hash {
                            return Err(Error::Changed);
                        }
                        sqlx::query(dialect::sql(
                            "UPDATE users SET hash=?,password_change_required=FALSE WHERE id=?",
                        ))
                        .bind(hash)
                        .bind(caller.id)
                        .execute(&mut *tx)
                        .await
                        .map_err(storage)?;
                        bump(&mut tx, caller.id).await?;
                        Some(caller.id)
                    }
                    Write::RotateKey => {
                        actor.require_setup()?;
                        sqlx::query(dialect::sql("UPDATE users SET api_key=? WHERE id=?"))
                            .bind(random_key()?)
                            .bind(caller.id)
                            .execute(&mut *tx)
                            .await
                            .map_err(storage)?;
                        Some(caller.id)
                    }
                    Write::Save { target, edit, hash } => {
                        let existing = if let Some(target) = target {
                            actor.access_account(target.id, true)?;
                            let existing = account(&mut tx, target.id).await?;
                            if existing.identity != target {
                                return Err(Error::Changed);
                            }
                            actor.authorize_edit(&existing, &edit)?;
                            Some(existing)
                        } else {
                            actor.require(Permission::Administer)?;
                            None
                        };
                        let role_id: i64 =
                            sqlx::query_scalar(dialect::sql("SELECT id FROM roles WHERE slug=?"))
                                .bind(&edit.role)
                                .fetch_optional(&mut *tx)
                                .await
                                .map_err(storage)?
                                .ok_or(Error::RoleNotFound)?;
                        let id = if let Some(existing) = existing {
                            let administered = existing.administers();
                            sqlx::query(dialect::sql("UPDATE users SET username=?,role_id=?,hash=?,password_change_required=?,account_locked=? WHERE id=?"))
                                .bind(edit.username).bind(role_id).bind(hash.unwrap_or(existing.hash)).bind(edit.password_change_required).bind(edit.account_locked).bind(existing.identity.id).execute(&mut *tx).await.map_err(storage)?;
                            preserve_administrator(administered, administrators(&mut tx).await?)?;
                            bump(&mut tx, existing.identity.id).await?;
                            existing.identity.id
                        } else {
                            let insert = sqlx::query(dialect::insert("INSERT INTO users(username,hash,api_key,role_id,password_change_required,last_login,account_locked) VALUES(?,?,?,?,?,'0001-01-01T00:00:00Z',?)"))
                                .bind(edit.username).bind(hash.ok_or(Error::Internal)?).bind(random_key()?).bind(role_id).bind(edit.password_change_required).bind(edit.account_locked);
                            dialect::inserted(insert, &mut tx).await.map_err(storage)?
                        };
                        Some(id)
                    }
                    Write::Delete(id) => {
                        // Keep the generation tombstone so SQLite identifier reuse cannot revive an old session.
                        actor.delete_account(id)?;
                        let target = account(&mut tx, id).await?;
                        sqlx::query(dialect::sql("INSERT INTO ruphish_deleted_accounts(id,username) SELECT id,username FROM users WHERE id=?"))
                            .bind(id).execute(&mut *tx).await.map_err(storage)?;
                        for statement in [
                            "DELETE FROM email_requests WHERE user_id=?",
                            "DELETE FROM ruphish_user_preferences WHERE user_id=?",
                            "DELETE FROM users WHERE id=?",
                        ] {
                            sqlx::query(dialect::sql(statement))
                                .bind(id)
                                .execute(&mut *tx)
                                .await
                                .map_err(storage)?;
                        }
                        preserve_administrator(
                            target.administers(),
                            administrators(&mut tx).await?,
                        )?;
                        bump(&mut tx, id).await?;
                        None
                    }
                };
                let result = if let Some(id) = result_id {
                    Some(account(&mut tx, id).await?)
                } else {
                    None
                };
                dialect::commit(tx).await?;
                Ok(result)
            }
        }

        pub(super) async fn display_identities(
            c: &mut dialect::Connection,
            ids: &[i64],
        ) -> Result<Vec<DisplayIdentity>, Error> {
            if ids.is_empty() {
                return Ok(Vec::new());
            }
            let requested = dialect::ids(ids).map_err(|_| Error::Internal)?;
            let among = dialect::AMONG_IDS;
            let rows = sqlx::query(dialect::sql(format!("SELECT id,username,FALSE AS deleted FROM users WHERE id {among} UNION ALL SELECT id,username,TRUE AS deleted FROM ruphish_deleted_accounts WHERE id {among} ORDER BY id")))
                .bind(&requested)
                .bind(&requested)
                .fetch_all(&mut *c)
                .await
                .map_err(storage)?;
            rows.into_iter()
                .map(|r| {
                    Ok(DisplayIdentity {
                        id: r.try_get("id").map_err(storage)?,
                        username: r.try_get("username").map_err(storage)?,
                        deleted: r.try_get("deleted").map_err(storage)?,
                    })
                })
                .collect()
        }
    };
}
pub(crate) use repository;
