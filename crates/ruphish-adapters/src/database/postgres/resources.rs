//! PostgreSQL groups, content and sending profiles; see `database::shared::resources`.
use crate::database::postgres as provider;
crate::database::shared::resources::repository!();

const MEMBERS: &str = "SELECT t.* FROM targets t JOIN group_targets g ON g.target_id=t.id WHERE g.group_id=? ORDER BY t.id";
mod members {
    crate::resources::members::repository!(
        sqlx::PgConnection,
        true,
        "DELETE FROM targets WHERE id IN (SELECT target_id FROM group_targets WHERE group_id=$1) AND NOT EXISTS (SELECT 1 FROM group_targets other WHERE other.target_id=targets.id AND COALESCE(other.group_id,0)<>$1)"
    );
}

fn table(kind: Kind) -> &'static str {
    match kind {
        Kind::Group => "groups",
        Kind::Template => "templates",
        Kind::Page => "pages",
        Kind::LearningPage => "ruphish_learning_pages",
        Kind::Profile => "smtp",
    }
}
