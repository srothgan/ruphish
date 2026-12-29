//! PostgreSQL sessions; see `database::shared::sessions`.
use crate::database::postgres as provider;
crate::database::shared::sessions::repository!();
