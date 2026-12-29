//! SQLite domains; see `database::shared::domains`.
use crate::database::sqlite as provider;
crate::database::shared::domains::repository!();

/// The write transaction already owns every domain.
const NEXT_DUE_LOCK: &str = "";
