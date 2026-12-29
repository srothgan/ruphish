//! Transactional integration resources; secrets stay inside adapter-owned records.

macro_rules! repository {
    () => {
        use crate::outbound::Policy;
        use provider::dialect;
        use ruphish_application::{
            auth::{Identity, Permission},
            integrations::*,
            resources::Error,
        };
        use sqlx::Row;

        #[derive(Clone)]
        /// Integration configuration and bounded external operations.
        pub struct Integrations {
            pub(super) pool: dialect::Pool,
            pub(super) policy: Policy,
        }
        impl Integrations {
            /// Attach the startup pool and shared destination policy.
            pub fn new(pool: dialect::Pool, policy: Policy) -> Self {
                Self { pool, policy }
            }
        }
        pub(super) fn db(error: sqlx::Error) -> Error {
            provider::resource_error(error)
        }
        pub(super) fn invalid(code: &str) -> Error {
            Error::Invalid(code.into())
        }
        pub(super) fn now() -> i64 {
            ruphish_application::datetime::now().as_second()
        }
        pub(super) fn text(r: &dialect::Row, key: &str) -> Result<String, Error> {
            Ok(r.try_get::<Option<String>, _>(key)
                .map_err(db)?
                .unwrap_or_default())
        }
        fn webhook_row(r: dialect::Row) -> Result<Webhook, Error> {
            Ok(Webhook {
                attribution: provider::attribution::read(&r, "owner_id")?,
                id: r.try_get("id").map_err(db)?,
                name: text(&r, "name")?,
                url: text(&r, "url")?,
                active: r.try_get("is_active").map_err(db)?,
                revision: r.try_get("revision").map_err(db)?,
                has_secret: !text(&r, "secret")?.is_empty(),
                history: vec![],
            })
        }
        fn mailbox_row(r: dialect::Row) -> Result<Mailbox, Error> {
            Ok(Mailbox {
                attribution: provider::attribution::read(&r, "owner_id")?,
                id: r.try_get("id").map_err(db)?,
                name: text(&r, "name")?,
                enabled: r.try_get("enabled").map_err(db)?,
                host: text(&r, "host")?,
                port: r.try_get::<i64, _>("port").map_err(db)? as u16,
                username: text(&r, "username")?,
                has_password: !text(&r, "password")?.is_empty(),
                tls: r.try_get("tls").map_err(db)?,
                ignore_cert_errors: r.try_get("ignore_cert_errors").map_err(db)?,
                folder: text(&r, "folder")?,
                restrict_domain: text(&r, "restrict_domain")?,
                delete_reported: r.try_get("delete_reported").map_err(db)?,
                frequency: r.try_get::<i64, _>("frequency").map_err(db)? as u32,
                revision: r.try_get("revision").map_err(db)?,
                last_check: r.try_get("last_check").map_err(db)?,
                last_success: r.try_get("last_success").map_err(db)?,
                modified_date: text(&r, "modified_date")?.replacen(' ', "T", 1),
                last_login: text(&r, "last_login")?.replacen(' ', "T", 1),
                next_check: r.try_get("next_check").map_err(db)?,
                reset_required: r.try_get("reset_required").map_err(db)?,
                running: r.try_get::<i64, _>("lease").map_err(db)? > now(),
                code: text(&r, "code")?,
                history: vec![],
            })
        }
        #[async_trait::async_trait]
        impl Repository for Integrations {
            async fn webhooks(&self, who: Identity) -> Result<Vec<Webhook>, Error> {
                let mut tx = provider::locks::snapshot(&self.pool).await.map_err(db)?;
                provider::resources::authorize(&mut tx, who, Permission::View).await?;
                sqlx::query(
                    r#"
                        SELECT w.*,s.revision,s.owner_id,s.created_at,s.edited_by,s.edited_at
                        FROM webhooks w
                        JOIN ruphish_webhook_state s ON s.webhook_id=w.id

                        ORDER BY w.name,w.id
                    "#,
                )
                .fetch_all(&mut *tx)
                .await
                .map_err(db)?
                .into_iter()
                .map(webhook_row)
                .collect()
            }
            async fn webhook(&self, who: Identity, id: i64) -> Result<Webhook, Error> {
                let mut tx = provider::locks::snapshot(&self.pool).await.map_err(db)?;
                provider::resources::authorize(&mut tx, who, Permission::View).await?;
                load_webhook(&mut tx, id).await
            }
            async fn save_webhook(
                &self,
                who: Identity,
                id: Option<i64>,
                e: WebhookEdit,
            ) -> Result<ruphish_application::attribution::Saved<Webhook>, Error> {
                e.validation().finish().map_err(Error::Validation)?;
                let mut tx = provider::locks::write(&self.pool).await.map_err(db)?;
                provider::resources::authorize(&mut tx, who, Permission::Modify).await?;
                provider::settings::require_integration(&mut tx, false).await?;
                let id = if let Some(id) = id {
                    let r = sqlx::query(dialect::sql(format!(
                        r#"
                        SELECT secret,revision
                        FROM webhooks w
                        JOIN ruphish_webhook_state s ON s.webhook_id=w.id
                        WHERE w.id=?{}
                    "#,
                        dialect::FOR_UPDATE
                    )))
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db)?
                    .ok_or(Error::NotFound("Webhook"))?;
                    ruphish_application::resources::require_revision(
                        r.try_get("revision").map_err(db)?,
                        e.revision,
                    )?;
                    let secret = e.secret.unwrap_or(text(&r, "secret")?);
                    if secret.is_empty() {
                        return Err(invalid("webhook_secret_required"));
                    }
                    sqlx::query(dialect::sql(
                        "UPDATE webhooks SET name=?,url=?,secret=?,is_active=? WHERE id=?",
                    ))
                    .bind(&e.name)
                    .bind(&e.url)
                    .bind(secret)
                    .bind(e.active)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(db)?;
                    sqlx::query(dialect::sql(
                        "UPDATE ruphish_webhook_state SET revision=revision+1 WHERE webhook_id=?",
                    ))
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(db)?;
                    sqlx::query(dialect::sql(
                        r#"
                        UPDATE ruphish_webhook_jobs
                        SET state='cancelled',code='configuration_changed'
                        WHERE webhook_id=?
                        AND state IN ('queued','retry','running')
                    "#,
                    ))
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(db)?;
                    id
                } else {
                    let secret = e.secret.ok_or_else(|| invalid("webhook_secret_required"))?;
                    let id = {
                        let insert = sqlx::query(dialect::insert(
                            "INSERT INTO webhooks(name,url,secret,is_active) VALUES(?,?,?,?)",
                        ))
                        .bind(&e.name)
                        .bind(&e.url)
                        .bind(secret)
                        .bind(e.active);
                        dialect::inserted(insert, &mut tx).await.map_err(db)?
                    };
                    sqlx::query(dialect::sql("INSERT INTO ruphish_webhook_state(webhook_id,revision,owner_id,created_at) VALUES(?,1,?,?)"))
                    .bind(id)
                    .bind(who.id)
                    .bind(ruphish_application::datetime::utc(ruphish_application::datetime::now()))
                    .execute(&mut *tx)
                    .await
                    .map_err(db)?;
                    id
                };
                sqlx::query(dialect::sql(
                    "UPDATE ruphish_webhook_state SET edited_by=?,edited_at=? WHERE webhook_id=?",
                ))
                .bind(who.id)
                .bind(ruphish_application::datetime::utc(
                    ruphish_application::datetime::now(),
                ))
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
                let saved = load_webhook(&mut tx, id).await?;
                let saved = provider::attribution::saved(&mut tx, saved).await?;
                dialect::commit(tx).await?;
                Ok(saved)
            }
            async fn delete_webhook(
                &self,
                who: Identity,
                id: i64,
                revision: Option<i64>,
            ) -> Result<(), Error> {
                let mut tx = provider::locks::write(&self.pool).await.map_err(db)?;
                provider::resources::authorize(&mut tx, who, Permission::Modify).await?;
                provider::locks::row(&mut tx, "webhooks", id)
                    .await
                    .map_err(db)?;
                let current: i64 = sqlx::query_scalar(dialect::sql(format!("SELECT s.revision FROM webhooks w JOIN ruphish_webhook_state s ON s.webhook_id=w.id WHERE w.id=?{}", dialect::FOR_UPDATE)))
                    .bind(id).fetch_optional(&mut *tx).await.map_err(db)?
                    .ok_or(Error::NotFound("Webhook"))?;
                ruphish_application::resources::require_revision(current, revision)?;
                remove_webhook(&mut tx, id).await.map_err(db)?;
                Ok(dialect::commit(tx).await?)
            }
            async fn validate_webhook(&self, who: Identity, id: i64) -> Result<(), Error> {
                let mut tx = provider::locks::write(&self.pool).await.map_err(db)?;
                provider::resources::authorize(&mut tx, who, Permission::Modify).await?;
                provider::settings::require_integration(&mut tx, false).await?;
                let r = sqlx::query(dialect::sql("SELECT w.url,w.secret FROM webhooks w JOIN ruphish_webhook_state s ON s.webhook_id=w.id WHERE w.id=? "))
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db)?
                    .ok_or(Error::NotFound("Webhook"))?;
                let url = text(&r, "url")?;
                let secret = text(&r, "secret")?;
                dialect::commit(tx).await?;
                crate::integrations::validate_webhook(&self.policy, &url, &secret).await
            }

            async fn mailboxes(&self, who: Identity) -> Result<Vec<Mailbox>, Error> {
                let mut tx = provider::locks::snapshot(&self.pool).await.map_err(db)?;
                provider::resources::authorize(&mut tx, who, Permission::View).await?;
                sqlx::query("SELECT * FROM ruphish_mailboxes  ORDER BY name,id")
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(db)?
                    .into_iter()
                    .map(mailbox_row)
                    .collect()
            }
            async fn mailbox(&self, who: Identity, id: i64) -> Result<Mailbox, Error> {
                let mut tx = provider::locks::snapshot(&self.pool).await.map_err(db)?;
                provider::resources::authorize(&mut tx, who, Permission::View).await?;
                load_mailbox(&mut tx, id).await
            }
            async fn save_mailbox(
                &self,
                who: Identity,
                id: Option<i64>,
                e: MailboxEdit,
            ) -> Result<ruphish_application::attribution::Saved<Mailbox>, Error> {
                e.validation().finish().map_err(Error::Validation)?;
                let mut tx = provider::locks::write(&self.pool).await.map_err(db)?;
                provider::resources::authorize(&mut tx, who, Permission::Modify).await?;
                provider::settings::require_integration(&mut tx, true).await?;
                let duplicate: bool = sqlx::query_scalar(dialect::sql(
                    "SELECT EXISTS(SELECT 1 FROM ruphish_mailboxes WHERE name=? AND id!=?)",
                ))
                .bind(&e.name)
                .bind(id.unwrap_or(0))
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
                if duplicate {
                    return Err(invalid("mailbox_name_exists"));
                }
                let id = if let Some(id) = id {
                    let r = sqlx::query(dialect::sql(format!(
                        "SELECT * FROM ruphish_mailboxes WHERE id=?{}",
                        dialect::FOR_UPDATE
                    )))
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db)?
                    .ok_or(Error::NotFound("Reporting mailbox"))?;
                    ruphish_application::resources::require_revision(
                        r.try_get("revision").map_err(db)?,
                        e.revision,
                    )?;
                    let changed = e.resets_checkpoint(
                        &text(&r, "host")?,
                        r.try_get("port").map_err(db)?,
                        &text(&r, "username")?,
                        &text(&r, "folder")?,
                    );
                    let password = e.resolve_password(
                        ruphish_domain::mail_credentials::Connection {
                            host: &text(&r, "host")?,
                            port: r.try_get::<i64, _>("port").map_err(db)? as u16,
                            username: &text(&r, "username")?,
                            implicit_tls: r.try_get("tls").map_err(db)?,
                            ignore_cert_errors: r.try_get("ignore_cert_errors").map_err(db)?,
                        },
                        &text(&r, "password")?,
                    )?;
                    if password.is_empty() {
                        return Err(invalid("mailbox_password_required"));
                    }
                    sqlx::query(dialect::sql(format!(r#"
                        UPDATE ruphish_mailboxes
                        SET name=?,enabled=?,host=?,port=?,username=?,password=?,tls=?,ignore_cert_errors=?,folder=?,
                            restrict_domain=?,delete_reported=?,frequency=?,revision=revision+1,
                            lease=0,next_check=0,failures=0,code='',modified_date={},
                            reset_required=CASE WHEN ? THEN FALSE ELSE reset_required END,
                            initial_since=CASE WHEN ? THEN NULL ELSE initial_since END,
                            initialized=CASE WHEN ? THEN FALSE ELSE initialized END,
                            uidvalidity=CASE WHEN ? THEN 0 ELSE uidvalidity END,
                            last_uid=CASE WHEN ? THEN 0 ELSE last_uid END
                        WHERE id=?
                    "#, dialect::NOW)))
                    .bind(&e.name)
                    .bind(e.enabled)
                    .bind(&e.host)
                    .bind(i64::from(e.port))
                    .bind(&e.username)
                    .bind(password)
                    .bind(e.tls)
                    .bind(e.ignore_cert_errors)
                    .bind(&e.folder)
                    .bind(&e.restrict_domain)
                    .bind(e.delete_reported)
                    .bind(i64::from(e.frequency))
                    .bind(changed)
                    .bind(changed)
                    .bind(changed)
                    .bind(changed)
                    .bind(changed)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(db)?;
                    if changed {
                        sqlx::query(dialect::sql(
                            "DELETE FROM ruphish_mailbox_messages WHERE mailbox_id=?",
                        ))
                        .bind(id)
                        .execute(&mut *tx)
                        .await
                        .map_err(db)?;
                    }
                    id
                } else {
                    let password = e
                        .password
                        .ok_or_else(|| invalid("mailbox_password_required"))?;
                    let initial_since: Option<String> = sqlx::query_scalar(dialect::sql(
                        crate::integrations::initial_mailbox_boundary_sql(dialect::NAME),
                    ))
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db)?;
                    {
                        let insert = sqlx::query(dialect::insert(r#"
                        INSERT INTO ruphish_mailboxes(owner_id,name,enabled,host,port,username,password,tls,folder,restrict_domain,delete_reported,frequency,ignore_cert_errors,initial_since,created_at)
                        VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
                    "#))
        .bind(who.id)
        .bind(&e.name)
        .bind(e.enabled)
        .bind(&e.host)
        .bind(i64::from(e.port))
        .bind(&e.username)
        .bind(password)
        .bind(e.tls)
        .bind(&e.folder)
        .bind(&e.restrict_domain)
        .bind(e.delete_reported)
        .bind(i64::from(e.frequency))
        .bind(e.ignore_cert_errors)
        .bind(initial_since.map(|stamp| format!("{stamp}Z")))
        .bind(ruphish_application::datetime::utc(ruphish_application::datetime::now()))
        ;
                        dialect::inserted(insert, &mut tx).await.map_err(db)?
                    }
                };
                provider::attribution::edit(
                    &mut tx,
                    "ruphish_mailboxes",
                    id,
                    who.id,
                    &ruphish_application::datetime::utc(ruphish_application::datetime::now()),
                )
                .await?;
                let saved = load_mailbox(&mut tx, id).await?;
                let saved = provider::attribution::saved(&mut tx, saved).await?;
                dialect::commit(tx).await?;
                Ok(saved)
            }
            async fn delete_mailbox(
                &self,
                who: Identity,
                id: i64,
                revision: Option<i64>,
            ) -> Result<(), Error> {
                let mut tx = provider::locks::write(&self.pool).await.map_err(db)?;
                provider::resources::authorize(&mut tx, who, Permission::Modify).await?;
                let current = sqlx::query_scalar::<_, i64>(dialect::sql(
                    "SELECT revision FROM ruphish_mailboxes WHERE id=? ",
                ))
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?
                .ok_or(Error::NotFound("Reporting mailbox"))?;
                ruphish_application::resources::require_revision(current, revision)?;
                let revision = current;
                if sqlx::query(dialect::sql(
                    "DELETE FROM ruphish_mailboxes WHERE id=?  AND revision=?",
                ))
                .bind(id)
                .bind(revision)
                .execute(&mut *tx)
                .await
                .map_err(db)?
                .rows_affected()
                    != 1
                {
                    let exists: bool = sqlx::query_scalar(dialect::sql(
                        "SELECT EXISTS(SELECT 1 FROM ruphish_mailboxes WHERE id=? )",
                    ))
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db)?;
                    return Err(if exists {
                        Error::Changed
                    } else {
                        Error::NotFound("Reporting mailbox")
                    });
                }
                for table in ["ruphish_mailbox_messages", "ruphish_mailbox_runs"] {
                    sqlx::query(dialect::sql(format!(
                        "DELETE FROM {table} WHERE mailbox_id=?"
                    )))
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(db)?;
                }
                Ok(dialect::commit(tx).await?)
            }
            async fn validate_mailbox(&self, who: Identity, id: i64) -> Result<(), Error> {
                let mut tx = provider::locks::write(&self.pool).await.map_err(db)?;
                provider::resources::authorize(&mut tx, who, Permission::Modify).await?;
                provider::settings::require_integration(&mut tx, true).await?;
                let r = sqlx::query(dialect::sql(format!(
                    "SELECT * FROM ruphish_mailboxes WHERE id=?{}",
                    dialect::FOR_UPDATE
                )))
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?
                .ok_or(Error::NotFound("Reporting mailbox"))?;
                let config = provider::integrations::mailbox::config(&r)?;
                dialect::commit(tx).await?;
                crate::integrations::validate_mailbox(&self.policy, &config).await
            }
            async fn resume_mailbox(
                &self,
                who: Identity,
                id: i64,
                revision: i64,
            ) -> Result<ruphish_application::attribution::Saved<Mailbox>, Error> {
                let mut tx = provider::locks::write(&self.pool).await.map_err(db)?;
                provider::resources::authorize(&mut tx, who, Permission::Modify).await?;
                provider::settings::require_integration(&mut tx, true).await?;
                let changed = sqlx::query(dialect::sql(r#"
                        UPDATE ruphish_mailboxes
                        SET reset_required=FALSE,initial_since=NULL,initialized=FALSE,uidvalidity=0,last_uid=0,next_check=0,lease=0,revision=revision+1,code=''
                        WHERE id=?

                        AND revision=?
                        AND reset_required=TRUE
                    "#))
                    .bind(id).bind(revision).execute(&mut *tx).await.map_err(db)?.rows_affected();
                if changed != 1 {
                    return Err(Error::Changed);
                }
                sqlx::query(dialect::sql(
                    "DELETE FROM ruphish_mailbox_messages WHERE mailbox_id=?",
                ))
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
                let record = load_mailbox(&mut tx, id).await?;
                let saved = provider::attribution::saved(&mut tx, record).await?;
                dialect::commit(tx).await?;
                Ok(saved)
            }
            async fn check_mailbox(
                &self,
                who: Identity,
                id: i64,
            ) -> Result<ruphish_application::attribution::Saved<Mailbox>, Error> {
                let mut tx = provider::locks::write(&self.pool).await.map_err(db)?;
                provider::resources::authorize(&mut tx, who, Permission::Modify).await?;
                provider::settings::require_integration(&mut tx, true).await?;
                let row = sqlx::query(dialect::sql(
                    "SELECT enabled FROM ruphish_mailboxes WHERE id=? ",
                ))
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?
                .ok_or(Error::NotFound("Reporting mailbox"))?;
                if !row.try_get::<bool, _>("enabled").map_err(db)? {
                    return Err(invalid("mailbox_disabled"));
                }
                sqlx::query(dialect::sql(
                    "UPDATE ruphish_mailboxes SET next_check=0 WHERE id=? AND lease<=?",
                ))
                .bind(id)
                .bind(now())
                .execute(&mut *tx)
                .await
                .map_err(db)?;
                let record = load_mailbox(&mut tx, id).await?;
                let saved = provider::attribution::saved(&mut tx, record).await?;
                dialect::commit(tx).await?;
                Ok(saved)
            }
        }

        /// Remove an endpoint and its work after the caller has authorized and locked it.
        pub(super) async fn remove_webhook(
            c: &mut dialect::Connection,
            id: i64,
        ) -> Result<(), sqlx::Error> {
            provider::locks::webhook_jobs(&mut *c, id).await?;
            for statement in [
                "DELETE FROM ruphish_webhook_attempts WHERE job_id IN (SELECT id FROM ruphish_webhook_jobs WHERE webhook_id=?)",
                "DELETE FROM ruphish_webhook_jobs WHERE webhook_id=?",
                "DELETE FROM ruphish_webhook_state WHERE webhook_id=?",
                "DELETE FROM webhooks WHERE id=?",
            ] {
                sqlx::query(dialect::sql(statement))
                    .bind(id)
                    .execute(&mut *c)
                    .await?;
            }
            Ok(())
        }

        async fn load_webhook(
            tx: &mut dialect::Transaction<'_>,
            id: i64,
        ) -> Result<Webhook, Error> {
            let mut value = webhook_row(
                sqlx::query(dialect::sql(
                    r#"
                        SELECT w.*,s.revision,s.owner_id,s.created_at,s.edited_by,s.edited_at
                        FROM webhooks w
                        JOIN ruphish_webhook_state s ON s.webhook_id=w.id
                        WHERE w.id=?
                    "#,
                ))
                .bind(id)
                .fetch_optional(&mut **tx)
                .await
                .map_err(db)?
                .ok_or(Error::NotFound("Webhook"))?,
            )?;
            for r in sqlx::query(dialect::sql(
                r#"
                        SELECT a.*,j.event_id
                        FROM ruphish_webhook_attempts a
                        JOIN ruphish_webhook_jobs j ON j.id=a.job_id
                        WHERE j.webhook_id=?
                        ORDER BY a.id DESC LIMIT 30
                    "#,
            ))
            .bind(id)
            .fetch_all(&mut **tx)
            .await
            .map_err(db)?
            {
                value.history.push(Run {
                    event_id: r.try_get("event_id").map_err(db)?,
                    attempt: r.try_get("attempt").map_err(db)?,
                    id: r.try_get("id").map_err(db)?,
                    started: r.try_get("started").map_err(db)?,
                    finished: r.try_get("finished").map_err(db)?,
                    status: r.try_get("status").map_err(db)?,
                    code: text(&r, "code")?,
                    matched: 0,
                    rejected: 0,
                });
            }
            Ok(value)
        }

        async fn load_mailbox(
            tx: &mut dialect::Transaction<'_>,
            id: i64,
        ) -> Result<Mailbox, Error> {
            let mut value = mailbox_row(
                sqlx::query(dialect::sql("SELECT * FROM ruphish_mailboxes WHERE id=? "))
                    .bind(id)
                    .fetch_optional(&mut **tx)
                    .await
                    .map_err(db)?
                    .ok_or(Error::NotFound("Reporting mailbox"))?,
            )?;
            for r in sqlx::query(provider::worker_sql::MAILBOX_HISTORY)
                .bind(id)
                .fetch_all(&mut **tx)
                .await
                .map_err(db)?
            {
                value.history.push(Run {
                    event_id: None,
                    attempt: None,
                    id: r.try_get("id").map_err(db)?,
                    started: r.try_get("started").map_err(db)?,
                    finished: r.try_get("finished").map_err(db)?,
                    status: None,
                    code: text(&r, "code")?,
                    matched: r.try_get("matched").map_err(db)?,
                    rejected: r.try_get("rejected").map_err(db)?,
                });
            }
            Ok(value)
        }
    };
}
pub(crate) use repository;
