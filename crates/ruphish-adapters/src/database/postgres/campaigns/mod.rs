//! PostgreSQL campaigns; see `database::shared::campaigns`.

mod directory;
mod drafts;
mod queue;

use crate::database::postgres as provider;
crate::database::shared::campaigns::repository!();
