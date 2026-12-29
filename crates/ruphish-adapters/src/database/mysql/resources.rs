//! MySQL groups, content and sending profiles; see `database::shared::resources`.
use crate::database::mysql as provider;
crate::database::shared::resources::repository!();

/// Starts at the members, as `members` does when it removes them.
const MEMBERS: &str = "SELECT t.* FROM group_targets g FORCE INDEX (group_targets_0) STRAIGHT_JOIN targets t FORCE INDEX (PRIMARY) ON t.id=g.target_id WHERE g.group_id=? ORDER BY t.id";
mod members {
    crate::resources::members::repository!(
        sqlx::MySqlConnection,
        false,
        // Always start at the members of this group: with outdated statistics MySQL otherwise reads
        // every person and searches the whole group for each of them.
        "DELETE t FROM group_targets own FORCE INDEX (group_targets_0) STRAIGHT_JOIN targets t FORCE INDEX (PRIMARY) ON t.id=own.target_id LEFT JOIN group_targets other FORCE INDEX (group_targets_1) ON other.target_id=own.target_id AND COALESCE(other.group_id,0)<>own.group_id WHERE own.group_id=? AND other.target_id IS NULL"
    );
}

fn table(kind: Kind) -> &'static str {
    match kind {
        Kind::Group => "`groups`",
        Kind::Template => "templates",
        Kind::Page => "pages",
        Kind::LearningPage => "ruphish_learning_pages",
        Kind::Profile => "smtp",
    }
}
