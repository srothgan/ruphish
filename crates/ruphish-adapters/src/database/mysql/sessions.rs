//! MySQL sessions; see `database::shared::sessions`.
use crate::database::mysql as provider;
crate::database::shared::sessions::repository!();
