//! Shared resource transactions over the preserved legacy tables.
//! The invoking module supplies `table`, the name of each kind's table, the `MEMBERS` of a group
//! in their order, and `members`, which adds and removes them.

macro_rules! repository {
    () => {
        use provider::dialect;
        use ruphish_application::datetime;
        use ruphish_application::{
            auth::{Identity, Permission},
            resources::*,
        };
        use sqlx::Row;

        #[derive(Clone)]
        /// Resource repository over the startup-owned MySQL pool.
        pub struct Resources {
            pool: dialect::Pool,
        }
        impl Resources {
            /// Compose the concrete dependencies for this boundary.
            pub fn new(pool: dialect::Pool) -> Self {
                Self { pool }
            }
        }
        fn storage(error: sqlx::Error) -> Error {
            provider::resource_error(error)
        }
        pub(super) async fn authorize(
            c: &mut dialect::Connection,
            caller: Identity,
            permission: Permission,
        ) -> Result<ruphish_application::auth::Account, Error> {
            authorize_with_lock(c, caller, permission, permission != Permission::View).await
        }
        /// Review needs modify permission but is a consistent read, not a write transaction.
        pub(super) async fn authorize_review(
            c: &mut dialect::Connection,
            caller: Identity,
        ) -> Result<ruphish_application::auth::Account, Error> {
            authorize_with_lock(c, caller, Permission::Modify, false).await
        }
        async fn authorize_with_lock(
            c: &mut dialect::Connection,
            caller: Identity,
            permission: Permission,
            lock: bool,
        ) -> Result<ruphish_application::auth::Account, Error> {
            if lock {
                provider::locks::guard(c, "shared-resources")
                    .await
                    .map_err(storage)?;
                provider::locks::owner(c, caller.id)
                    .await
                    .map_err(storage)?;
            }
            let user = provider::accounts::account(c, caller.id)
                .await
                .map_err(Error::from)?;
            user.authenticate(caller)?;
            user.require(permission)?;
            Ok(user)
        }
        fn text(row: &dialect::Row, field: &str) -> Result<String, Error> {
            Ok(row
                .try_get::<Option<String>, _>(field)
                .map_err(storage)?
                .unwrap_or_default())
        }
        fn boolean(row: &dialect::Row, field: &str) -> Result<bool, Error> {
            Ok(row
                .try_get::<Option<bool>, _>(field)
                .map_err(storage)?
                .unwrap_or_default())
        }
        fn timestamp(row: &dialect::Row) -> Result<String, Error> {
            let value = text(row, "modified_date")?;
            if value.is_empty() {
                return Ok("0001-01-01T00:00:00Z".into());
            }
            datetime::parse_stored(&value)
                .map(datetime::utc)
                .map_err(|_| Error::Internal)
        }
        pub(super) async fn load(
            c: &mut dialect::Connection,
            kind: Kind,
            id: i64,
        ) -> Result<Resource, Error> {
            let row = sqlx::query(dialect::sql(format!(
                "SELECT * FROM {} WHERE id=? ",
                table(kind)
            )))
            .bind(id)
            .fetch_optional(&mut *c)
            .await
            .map_err(storage)?
            .ok_or(Error::NotFound(kind.label()))?;
            let content = match kind {
                Kind::Group => {
                    let rows = sqlx::query(dialect::sql(MEMBERS))
                        .bind(id)
                        .fetch_all(&mut *c)
                        .await
                        .map_err(storage)?;
                    Content::Group(
                        rows.iter()
                            .map(|r| {
                                Ok(Recipient {
                                    email: text(r, "email")?,
                                    first_name: text(r, "first_name")?,
                                    last_name: text(r, "last_name")?,
                                    position: text(r, "position")?,
                                })
                            })
                            .collect::<Result<_, Error>>()?,
                    )
                }
                Kind::Template => {
                    let rows = sqlx::query(dialect::sql(
                        "SELECT * FROM attachments WHERE template_id=? ORDER BY id",
                    ))
                    .bind(id)
                    .fetch_all(&mut *c)
                    .await
                    .map_err(storage)?;
                    Content::Template(Template {
                        subject: text(&row, "subject")?,
                        text: text(&row, "text")?,
                        html: text(&row, "html")?,
                        envelope_sender: text(&row, "envelope_sender")?,
                        attachments: rows
                            .iter()
                            .map(|r| {
                                Ok(Attachment {
                                    name: text(r, "name")?,
                                    mime_type: text(r, "type")?,
                                    content: text(r, "content")?,
                                })
                            })
                            .collect::<Result<_, Error>>()?,
                    })
                }
                Kind::LearningPage => Content::LearningPage(LearningPage {
                    html: text(&row, "html")?,
                    public_id: text(&row, "public_id")?,
                }),
                Kind::Page => Content::Page(Page {
                    html: text(&row, "html")?,
                    redirect_url: text(&row, "redirect_url")?,
                }),
                Kind::Profile => {
                    let rows = sqlx::query(dialect::sql(
                        "SELECT * FROM headers WHERE smtp_id=? ORDER BY id",
                    ))
                    .bind(id)
                    .fetch_all(&mut *c)
                    .await
                    .map_err(storage)?;
                    Content::Profile(Profile {
                        interface_type: text(&row, "interface_type")?,
                        host: text(&row, "host")?,
                        username: text(&row, "username")?,
                        password: text(&row, "password")?,
                        from_address: text(&row, "from_address")?,
                        ignore_cert_errors: boolean(&row, "ignore_cert_errors")?,
                        headers: rows
                            .iter()
                            .map(|r| {
                                Ok(Header {
                                    key: text(r, "key")?,
                                    value: text(r, "value")?,
                                })
                            })
                            .collect::<Result<_, Error>>()?,
                    })
                }
            };
            Ok(Resource {
                id,
                name: text(&row, "name")?,
                modified_date: timestamp(&row)?,
                content,
                attribution: provider::attribution::read(&row, "user_id")?,
                revision: row.try_get("revision").map_err(storage)?,
            })
        }
        async fn usage(c: &mut dialect::Connection, kind: Kind, id: i64) -> Result<i64, Error> {
            if kind == Kind::LearningPage {
                return sqlx::query_scalar(dialect::sql("SELECT count(*) FROM campaigns c JOIN ruphish_campaign_policy p ON p.campaign_id=c.id WHERE p.learning_page_id=? AND COALESCE(c.status,'') != 'Completed'"))
                    .bind(id).fetch_one(c).await.map_err(storage);
            }
            let column = match kind {
                Kind::Group | Kind::LearningPage => return Ok(0),
                Kind::Template => "template_id",
                Kind::Page => "page_id",
                Kind::Profile => "smtp_id",
            };
            sqlx::query_scalar(dialect::sql(format!(
                "SELECT count(*) FROM campaigns WHERE {column}=? AND COALESCE(status,'') != 'Completed'"
            )))
            .bind(id)
            .fetch_one(c)
            .await
            .map_err(storage)
        }
        fn condition(old: &Resource, expected: Option<&str>) -> Result<(), Error> {
            require_revision(old.revision, parse_revision(expected)?)
        }
        async fn clear_children(
            c: &mut dialect::Connection,
            kind: Kind,
            id: i64,
        ) -> Result<(), Error> {
            match kind {
                Kind::Group => {
                    members::remove(c, id).await.map_err(storage)?;
                }
                Kind::Template => {
                    sqlx::query(dialect::sql("DELETE FROM attachments WHERE template_id=?"))
                        .bind(id)
                        .execute(c)
                        .await
                        .map_err(storage)?;
                }
                Kind::Profile => {
                    sqlx::query(dialect::sql("DELETE FROM headers WHERE smtp_id=?"))
                        .bind(id)
                        .execute(c)
                        .await
                        .map_err(storage)?;
                }
                Kind::Page | Kind::LearningPage => {}
            }
            Ok(())
        }
        #[async_trait::async_trait]
        impl Repository for Resources {
            async fn list(&self, caller: Identity, kind: Kind) -> Result<Vec<Resource>, Error> {
                let mut tx = provider::locks::snapshot(&self.pool)
                    .await
                    .map_err(storage)?;
                authorize(&mut tx, caller, Permission::View).await?;
                let ids: Vec<i64> = sqlx::query_scalar(dialect::sql(format!(
                    "SELECT id FROM {}  ORDER BY id",
                    table(kind)
                )))
                .fetch_all(&mut *tx)
                .await
                .map_err(storage)?;
                let mut result = Vec::with_capacity(ids.len());
                for id in ids {
                    result.push(load(&mut tx, kind, id).await?);
                }
                dialect::commit(tx).await?;
                Ok(result)
            }
            async fn summaries(
                &self,
                caller: Identity,
                kind: Kind,
                id: Option<i64>,
            ) -> Result<Vec<Summary>, Error> {
                let mut tx = provider::locks::snapshot(&self.pool)
                    .await
                    .map_err(storage)?;
                authorize(&mut tx, caller, Permission::View).await?;
                let rows = sqlx::query(dialect::sql(crate::resources::summaries::query(
                    kind,
                    table(kind),
                    dialect::SUMMARIES,
                )))
                .bind(id)
                .bind(id)
                .fetch_all(&mut *tx)
                .await
                .map_err(storage)?;
                let result = rows
                    .iter()
                    .map(|row| {
                        let total = row.try_get("total").map_err(storage)?;
                        Ok(Summary {
                            attribution: provider::attribution::read(row, "user_id")?,
                            revision: row.try_get("revision").map_err(storage)?,
                            id: row.try_get("id").map_err(storage)?,
                            name: text(row, "name")?,
                            modified_date: timestamp(row)?,
                            num_targets: if kind == Kind::Group { total } else { 0 },
                            active_campaigns: if kind == Kind::Group { 0 } else { total },
                        })
                    })
                    .collect::<Result<Vec<_>, Error>>()?;
                dialect::commit(tx).await?;
                Ok(result)
            }
            async fn get(&self, caller: Identity, kind: Kind, id: i64) -> Result<Resource, Error> {
                let mut tx = provider::locks::snapshot(&self.pool)
                    .await
                    .map_err(storage)?;
                authorize(&mut tx, caller, Permission::View).await?;
                let result = load(&mut tx, kind, id).await?;
                dialect::commit(tx).await?;
                Ok(result)
            }
            async fn get_by_name(
                &self,
                caller: Identity,
                kind: Kind,
                name: &str,
            ) -> Result<Resource, Error> {
                let mut tx = provider::locks::snapshot(&self.pool)
                    .await
                    .map_err(storage)?;
                authorize(&mut tx, caller, Permission::View).await?;
                let ids: Vec<i64> = sqlx::query_scalar(dialect::sql(format!(
                    "SELECT id FROM {} WHERE name=? ORDER BY id LIMIT 2",
                    table(kind)
                )))
                .bind(name)
                .fetch_all(&mut *tx)
                .await
                .map_err(storage)?;
                let id = match ids.as_slice() {
                    [id] => *id,
                    [] => return Err(Error::NotFound(kind.label())),
                    _ => {
                        return Err(Error::Invalid(
                            "Resource name is ambiguous; select by ID".into(),
                        ));
                    }
                };
                let result = load(&mut tx, kind, id).await?;
                dialect::commit(tx).await?;
                Ok(result)
            }
            async fn save(
                &self,
                caller: Identity,
                value: Input,
                existing: Option<i64>,
                expected: Option<String>,
            ) -> Result<ruphish_application::attribution::Saved<Resource>, Error> {
                let mut tx = provider::locks::write(&self.pool).await.map_err(storage)?;
                authorize(&mut tx, caller, Permission::Modify).await?;
                dialect::bounded_resource(&value)?;
                let kind = value.kind();
                let old = if let Some(id) = existing {
                    let old = load(&mut tx, kind, id).await?;
                    condition(&old, expected.as_deref())?;
                    Some(old)
                } else {
                    if expected.is_some() {
                        return Err(Error::Changed);
                    }
                    None
                };
                let mut value = Resource {
                    name: value.name.clone(),
                    content: value.resolve_content(old.as_ref())?,
                    id: existing.unwrap_or_default(),
                    revision: 0,
                    modified_date: String::new(),
                    attribution: Default::default(),
                };
                if old.as_ref().is_none_or(|o| o.name != value.name) {
                    let duplicate: bool = sqlx::query_scalar(dialect::sql(format!(
                        "SELECT EXISTS(SELECT 1 FROM {} WHERE name=?)",
                        table(kind)
                    )))
                    .bind(&value.name)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(storage)?;
                    if duplicate {
                        return Err(Error::Conflict(kind.label()));
                    }
                }
                value.revision = next_revision(old.as_ref().map_or(0, |old| old.revision))?;
                value.modified_date = datetime::next_revision(
                    old.as_ref().map(|old| old.modified_date.as_str()),
                    datetime::now(),
                )
                .map_err(|_| Error::Internal)?;
                value.id = if let Some(id) = existing {
                    sqlx::query(dialect::sql(format!(
                        "UPDATE {} SET revision=revision+1,name=?,modified_date=? WHERE id=? ",
                        table(kind)
                    )))
                    .bind(&value.name)
                    .bind(&value.modified_date)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
                    clear_children(&mut tx, kind, id).await?;
                    id
                } else {
                    let insert = sqlx::query(dialect::insert(&format!(
                        "INSERT INTO {}(user_id,name,modified_date,created_at) VALUES(?,?,?,?)",
                        table(kind)
                    )))
                    .bind(caller.id)
                    .bind(&value.name)
                    .bind(&value.modified_date)
                    .bind(&value.modified_date);
                    dialect::inserted(insert, &mut tx).await.map_err(storage)?
                };
                if old.is_none()
                    && let Content::LearningPage(page) = &mut value.content
                {
                    let mut bytes = [0; 16];
                    getrandom::fill(&mut bytes).map_err(|_| Error::Internal)?;
                    page.public_id = hex::encode(bytes);
                }
                let id = value.id;
                if kind == Kind::Profile
                    && old.as_ref().is_some_and(|old| old.content != value.content)
                {
                    sqlx::query(dialect::sql(
                        "UPDATE smtp SET test_generation=test_generation+1 WHERE id=?",
                    ))
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
                }
                match &value.content {
                    Content::Group(targets) => {
                        members::add(&mut tx, id, targets).await.map_err(storage)?;
                    }
                    Content::Template(t) => {
                        sqlx::query(dialect::sql("UPDATE templates SET subject=?,text=?,html=?,envelope_sender=? WHERE id=?"))
                        .bind(&t.subject)
                        .bind(&t.text)
                        .bind(&t.html)
                        .bind(&t.envelope_sender)
                        .bind(id)
                        .execute(&mut *tx)
                        .await
                        .map_err(storage)?;
                        for a in &t.attachments {
                            sqlx::query(dialect::sql("INSERT INTO attachments(template_id,name,type,content) VALUES(?,?,?,?)"))
                            .bind(id)
                            .bind(&a.name)
                            .bind(&a.mime_type)
                            .bind(&a.content)
                            .execute(&mut *tx)
                            .await
                            .map_err(storage)?;
                        }
                    }
                    Content::LearningPage(p) => {
                        sqlx::query(dialect::sql(
                            "UPDATE ruphish_learning_pages SET html=?,public_id=? WHERE id=?",
                        ))
                        .bind(&p.html)
                        .bind(&p.public_id)
                        .bind(id)
                        .execute(&mut *tx)
                        .await
                        .map_err(storage)?;
                    }
                    Content::Page(p) => {
                        sqlx::query(dialect::sql(
                            "UPDATE pages SET html=?,redirect_url=? WHERE id=?",
                        ))
                        .bind(&p.html)
                        .bind(&p.redirect_url)
                        .bind(id)
                        .execute(&mut *tx)
                        .await
                        .map_err(storage)?;
                    }
                    Content::Profile(p) => {
                        sqlx::query(dialect::sql("UPDATE smtp SET interface_type=?,host=?,username=?,password=?,from_address=?,ignore_cert_errors=? WHERE id=?")).bind(&p.interface_type).bind(&p.host).bind(&p.username).bind(&p.password).bind(&p.from_address).bind(p.ignore_cert_errors).bind(id).execute(&mut *tx).await.map_err(storage)?;
                        for h in &p.headers {
                            sqlx::query(dialect::sql(format!(
                                "INSERT INTO headers(smtp_id,{},value) VALUES(?,?,?)",
                                dialect::KEY
                            )))
                            .bind(id)
                            .bind(&h.key)
                            .bind(&h.value)
                            .execute(&mut *tx)
                            .await
                            .map_err(storage)?;
                        }
                    }
                }
                provider::attribution::edit(
                    &mut tx,
                    table(kind),
                    value.id,
                    caller.id,
                    &value.modified_date,
                )
                .await?;
                value.attribution = ruphish_domain::attribution::Attribution {
                    created_at: old.as_ref().map_or_else(
                        || Some(value.modified_date.clone()),
                        |r| r.attribution.created_at.clone(),
                    ),
                    created_by: old
                        .as_ref()
                        .map_or(Some(caller.id), |r| r.attribution.created_by),
                    edited_by: Some(caller.id),
                    edited_at: Some(value.modified_date.clone()),
                };
                let value = provider::attribution::saved(&mut tx, value).await?;
                dialect::commit(tx).await?;
                Ok(value)
            }
            async fn delete(
                &self,
                caller: Identity,
                kind: Kind,
                id: i64,
                expected: Option<String>,
            ) -> Result<(), Error> {
                let mut tx = provider::locks::write(&self.pool).await.map_err(storage)?;
                authorize(&mut tx, caller, Permission::Modify).await?;
                let old = load(&mut tx, kind, id).await?;
                condition(&old, expected.as_deref())?;
                if usage(&mut tx, kind, id).await? > 0 {
                    return Err(Error::InUse);
                }
                if kind == Kind::Profile {
                    sqlx::query(dialect::sql(
                        "DELETE FROM ruphish_profile_tests WHERE profile_id=?",
                    ))
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
                }
                clear_children(&mut tx, kind, id).await?;
                sqlx::query(dialect::sql(format!(
                    "DELETE FROM {} WHERE id=? ",
                    table(kind)
                )))
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
                dialect::commit(tx).await?;
                Ok(())
            }
        }
    };
}
pub(crate) use repository;
