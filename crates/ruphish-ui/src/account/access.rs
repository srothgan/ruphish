//! What the signed-in account may do, provided once per session to every page.
use crate::shared::components::{ActionLink, StatusPage};
use crate::{tr, trs};
use leptos::prelude::*;
use leptos_router::{NavigateOptions, components::Redirect};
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

/// Open a form that changes shared work, so the form itself needs no read-only state.
///
/// Accounts that cannot modify shared work see the saved `record` at its read-only address
/// instead. Without a record there is nothing to show, and the page explains why.
pub(crate) fn editor(record: Option<String>, form: impl FnOnce() -> AnyView) -> AnyView {
    if can_modify() {
        return form();
    }
    match record {
        Some(path) => view! {
            <Redirect
                path=path
                options=NavigateOptions {
                    replace: true,
                    ..Default::default()
                }
            />
        }
        .into_any(),
        None => view! {
            <StatusPage
                title=trs!(ui.access_denied)
                message=trs!(ui.changes_require_permissions)
                status=Some(403)
            >
                <ActionLink href="/">{tr!(ui.go_to_dashboard)}</ActionLink>
            </StatusPage>
        }
        .into_any(),
    }
}
