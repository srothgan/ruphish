//! PostgreSQL domains; see `database::shared::domains`.
use crate::database::postgres as provider;
crate::database::shared::domains::repository!();

/// Concurrent verifiers pass over a domain another one is taking.
const NEXT_DUE_LOCK: &str = " FOR UPDATE OF d SKIP LOCKED";
