//! MySQL domains; see `database::shared::domains`.
use crate::database::mysql as provider;
crate::database::shared::domains::repository!();

/// Concurrent verifiers pass over a domain another one is taking.
const NEXT_DUE_LOCK: &str = " FOR UPDATE SKIP LOCKED";
