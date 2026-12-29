//! SQLite campaigns; see `database::shared::campaigns`.

mod directory;
mod drafts;
mod queue;

use crate::database::sqlite as provider;
crate::database::shared::campaigns::repository!();

use ruphish_application::resources::{Page, Profile, Template};

/// Preserve the content available at conversion; upstream did not retain launch-time copies.
pub(super) async fn freeze_imported(c: &mut provider::dialect::Connection) -> Result<(), Error> {
    let rows = sqlx::query("SELECT id,user_id,template_id,page_id,smtp_id FROM campaigns WHERE frozen_content IS NULL ORDER BY id").fetch_all(&mut *c).await.map_err(storage)?;
    for row in rows {
        let mut resources = Vec::new();
        for (kind, field) in [
            (Kind::Template, "template_id"),
            (Kind::Page, "page_id"),
            (Kind::Profile, "smtp_id"),
        ] {
            resources.push(
                missing_resource(
                    c,
                    kind,
                    row.try_get::<Option<i64>, _>(field)
                        .map_err(storage)?
                        .unwrap_or(0),
                )
                .await?,
            );
        }
        let frozen = crate::campaigns::snapshot::Snapshot::capture(
            &resources[0],
            &resources[1],
            &resources[2],
            None,
        )?;
        sqlx::query(provider::dialect::sql(
            "UPDATE campaigns SET frozen_content=? WHERE id=? AND frozen_content IS NULL",
        ))
        .bind(frozen.encode()?)
        .bind(row.try_get::<i64, _>("id").map_err(storage)?)
        .execute(&mut *c)
        .await
        .map_err(storage)?;
    }
    Ok(())
}
async fn missing_resource(
    c: &mut provider::dialect::Connection,
    kind: Kind,
    id: i64,
) -> Result<Resource, Error> {
    match provider::resources::load(c, kind, id).await {
        Ok(r) => Ok(r),
        Err(Error::NotFound(_)) => Ok(Resource {
            attribution: Default::default(),
            revision: 0,
            id: 0,
            name: "[Deleted]".into(),
            modified_date: ZERO.into(),
            content: match kind {
                Kind::Template => Content::Template(Template::default()),
                Kind::Page => Content::Page(Page::default()),
                Kind::LearningPage => Content::LearningPage(Default::default()),
                Kind::Profile => Content::Profile(Profile::default()),
                Kind::Group => Content::Group(vec![]),
            },
        }),
        Err(e) => Err(e),
    }
}
