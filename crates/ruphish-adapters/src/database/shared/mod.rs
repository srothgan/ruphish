//! Repositories that every database runs with the same statements.
//!
//! A provider module writes `use crate::database::<provider> as provider;` and invokes the
//! `repository!` of a module here, which then runs with the provider's own driver types. Everything
//! that really differs between the databases stays in the provider's modules under the same names:
//! its `dialect` (types, transactions, generated IDs, dates), its `locks`, and the statements whose
//! plan or syntax is its own.
//!
//! Statements are written with `?` and TRUE/FALSE; `dialect::sql` numbers the parameters for
//! PostgreSQL.

pub(crate) mod accounts;
pub(crate) mod attribution;
pub(crate) mod campaigns;
pub(crate) mod directory;
pub(crate) mod domains;
pub(crate) mod drafts;
pub(crate) mod engagement;
pub(crate) mod integrations;
pub(crate) mod interactions;
pub(crate) mod mailbox;
pub(crate) mod overview;
pub(crate) mod previews;
pub(crate) mod queue;
pub(crate) mod reporting;
pub(crate) mod resources;
pub(crate) mod sessions;
pub(crate) mod settings;
pub(crate) mod webhook;
