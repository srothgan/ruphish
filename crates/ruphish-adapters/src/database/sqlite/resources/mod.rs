//! SQLite groups, content and sending profiles; see `database::shared::resources`.

#[cfg(test)]
mod tests;

use crate::database::sqlite as provider;
crate::database::shared::resources::repository!();

const MEMBERS: &str = "SELECT t.* FROM targets t JOIN group_targets g ON g.target_id=t.id WHERE g.group_id=? ORDER BY t.id";
mod members {
    crate::resources::members::repository!(
        sqlx::SqliteConnection,
        false,
        // `group_targets` has no index by person here: read it once instead of once for each member.
        "DELETE FROM targets WHERE id IN (SELECT target_id FROM group_targets WHERE group_id=?1) AND id NOT IN (SELECT target_id FROM group_targets WHERE target_id IS NOT NULL AND COALESCE(group_id,0)<>?1)"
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
