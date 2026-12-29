//! PostgreSQL campaign drafts; see `database::shared::drafts`.
use crate::database::postgres as provider;
crate::database::shared::drafts::repository!();
