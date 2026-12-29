//! MySQL integrations; see `database::shared::integrations`.

pub(crate) mod mailbox;
pub(crate) mod webhook;

use crate::database::mysql as provider;
crate::database::shared::integrations::repository!();
