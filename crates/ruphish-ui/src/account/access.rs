//! What the signed-in account may do, provided once per session to every page.
use leptos::prelude::*;
use ruphish_contracts::auth::BrowserUser;
use ruphish_domain::account::Permission;

#[derive(Clone)]
struct Access(Option<BrowserUser>);

/// Make the current account's permissions available to the pages below.
pub(crate) fn provide(user: Option<BrowserUser>) {
    provide_context(Access(user));
}

/// Whether to offer an action. The server authorizes every request independently.
pub(crate) fn permits(permission: Permission) -> bool {
    use_context::<Access>()
        .and_then(|access| access.0)
        .is_some_and(|user| user.permits(permission))
}

/// Whether to offer changes to shared work.
pub(crate) fn can_modify() -> bool {
    permits(Permission::Modify)
}
