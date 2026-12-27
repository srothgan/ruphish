//! Separate user list and form routes; account APIs remain the authorization boundary.
use crate::account::pages::navigate;
use crate::api::client::Api;
use crate::management_queries::ManagementQueries;
use crate::shared::components::*;
use crate::shared::feedback::Message;
use crate::tr;
use crate::trs;
use leptos::{prelude::*, task::spawn_local_scoped_with_cancellation as spawn_local};
use ruphish_contracts::auth::{User, UserEdit};
use ruphish_domain::reporting::SortDirection;

#[derive(Clone, Copy)]
pub(super) enum Screen {
    List,
    New,
    Edit,
}
#[derive(Clone, Copy)]
pub(super) struct Notice(pub RwSignal<Option<String>>);

pub(super) fn page(api: Api, current_user: i64, token: String, screen: Screen) -> impl IntoView {
    match screen {
        Screen::List => list(api, current_user, token).into_any(),
        Screen::New => form(api, token, None).into_any(),
        Screen::Edit => {
            let params = leptos_router::hooks::use_params_map();
            view! {
                <For
                    each=move || vec![params.with(|p| p.get("id")).unwrap_or_default()]
                    key=|id| id.clone()
                    children=move |id| {
                        if let Ok(id) = id.parse::<i64>() && id > 0 {
                            form(api, token.clone(), Some(id)).into_any()
                        } else {
                            view! {
                                <NotFoundPage
                                    back_href="/users"
                                    back_label=trs!(ui.back_to_users)
                                />
                            }
                                .into_any()
                        }
                    }
                />
            }
            .into_any()
        }
    }
}

fn form(api: Api, token: String, id: Option<i64>) -> impl IntoView {
    let i18n = crate::localization::use_i18n();

    let token = StoredValue::new(token);
    let username = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let role = RwSignal::new("user".to_owned());
    let locked = RwSignal::new(false);
    let reset = RwSignal::new(true);
    let baseline = RwSignal::new((String::new(), "user".to_owned(), false, true));
    let loaded = RwSignal::new(id.is_none());
    let load_error = RwSignal::new(None::<crate::api::error::ApiError>);
    let loading = RwSignal::new(id.is_some());
    let busy = RwSignal::new(false);
    let message = Message::new(String::new());
    let notice = use_context::<Notice>();
    let query_client = expect_context::<leptos_fetch::QueryClient>();
    let navigate = leptos_router::hooks::use_navigate();
    let cancel_navigation = navigate.clone();
    let dirty = Signal::derive(move || {
        loaded.get()
            && (!password.get().is_empty()
                || baseline.get() != (username.get(), role.get(), locked.get(), reset.get()))
    });
    crate::shared::navigation::protect_draft(move || busy.get() || dirty.get());
    let reload = RwSignal::new(0u64);
    if let Some(id) = id {
        Effect::new(move |_| {
            reload.get();
            loading.set(true);
            message.clear();
            spawn_local(async move {
                match api
                    .get(&format!("/api/users/{id}"))
                    .await
                    .and_then(|value| {
                        let user: User =
                            serde_json::from_value(value).map_err(|_| api.invalid_read_err())?;
                        if user.id != id {
                            return Err(api.invalid_read_err());
                        }
                        Ok(user)
                    }) {
                    Ok(user) => {
                        load_error.set(None);
                        baseline.set((
                            user.username.clone(),
                            user.role.slug.clone(),
                            user.account_locked,
                            user.password_change_required,
                        ));
                        username.set(user.username);
                        role.set(user.role.slug);
                        locked.set(user.account_locked);
                        reset.set(user.password_change_required);
                        loaded.set(true);
                    }
                    Err(error) => load_error.set(Some(error)),
                }
                loading.set(false);
            });
        });
    }
    let validation = FormValidation::new(move || {
        let mut report = ruphish_domain::account::validation(&username.get(), &role.get());
        if id.is_none() || !password.get().is_empty() {
            report.extend(ruphish_domain::account::password::validation(
                &password.get(),
                "password",
            ));
        }
        report
    });
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if busy.get_untracked() || !loaded.get_untracked() {
            return;
        }
        if !validation.check() {
            return;
        }
        let ticket = validation.ticket();
        busy.set(true);
        message.clear();
        let navigate = navigate.clone();
        spawn_local(async move {
            let value = UserEdit {
                username: username.get_untracked(),
                password: password.get_untracked(),
                role: role.get_untracked(),
                password_change_required: reset.get_untracked(),
                account_locked: locked.get_untracked(),
            };
            let path = id
                .map(|id| format!("/api/users/{id}"))
                .unwrap_or_else(|| "/api/users/".into());
            let result = api
                .resource_response(
                    if id.is_some() { "PUT" } else { "POST" },
                    &path,
                    &token.get_value(),
                    Some(&serde_json::json!(value)),
                    None,
                )
                .await
                .and_then(|(value, _)| {
                    let user: User =
                        serde_json::from_value(value).map_err(|_| api.invalid_read_err())?;
                    if user.id <= 0 || id.is_some_and(|id| id != user.id) {
                        return Err(api.invalid_read_err());
                    }
                    Ok(())
                });
            password.set(String::new());
            busy.set(false);
            match result {
                Ok(_) => {
                    // Resource DTOs embed names; invalidate cached responses after account changes.
                    query_client.invalidate_all_queries();
                    #[cfg(feature = "demo")]
                    api.notifications.show(if id.is_none() {
                        DemoNotice::Created
                    } else {
                        DemoNotice::Saved
                    });
                    baseline.set((
                        username.get_untracked(),
                        role.get_untracked(),
                        locked.get_untracked(),
                        reset.get_untracked(),
                    ));
                    if let Some(notice) = notice {
                        notice.0.set(Some(
                            if id.is_some() {
                                leptos_i18n::t_string!(i18n, ui.user_saved)
                            } else {
                                leptos_i18n::t_string!(i18n, ui.user_created)
                            }
                            .into(),
                        ));
                    }
                    navigate(
                        "/users",
                        leptos_router::NavigateOptions {
                            replace: true,
                            ..Default::default()
                        },
                    );
                }
                Err(error) => {
                    validation.server(ticket, &error);
                    message.error(error.message);
                }
            }
        });
    };
    let content = view! {
        <ManagementPage>
            <BackLink href="/users">{tr!(ui.back_to_users)}</BackLink>
            <PageHeader
                title=Signal::derive(move || {
                    (if id.is_some() {
                        leptos_i18n::t_string!(i18n, ui.edit_user).to_owned()
                    } else {
                        leptos_i18n::t_string!(i18n, ui.new_user).to_owned()
                    })
                        .to_owned()
                })
                status=true
                subtitle=Signal::derive(move || {
                    if busy.get() {
                        leptos_i18n::t_string!(i18n, ui.saving)
                    } else if loading.get() {
                        leptos_i18n::t_string!(i18n, ui.loading_user)
                    } else if !loaded.get() {
                        leptos_i18n::t_string!(i18n, ui.user_could_not_be_loaded)
                    } else if dirty.get() {
                        leptos_i18n::t_string!(i18n, ui.unsaved_changes)
                    } else if id.is_none() {
                        leptos_i18n::t_string!(i18n, ui.not_saved_yet)
                    } else {
                        leptos_i18n::t_string!(i18n, ui.no_unsaved_changes)
                    }
                        .to_owned()
                })
            >
                <SaveButton
                    kind="submit"
                    form="user-form"
                    disabled=Signal::derive(move || busy.get() || !loaded.get())
                    label=Signal::derive(move || {
                        if busy.get() {
                            leptos_i18n::t_string!(i18n, ui.saving)
                        } else if id.is_some() {
                            leptos_i18n::t_string!(i18n, ui.save_changes)
                        } else {
                            leptos_i18n::t_string!(i18n, ui.create_user)
                        }
                            .to_owned()
                    })
                />
            </PageHeader>
            <QueryBoundary
                fetching=loading.into()
                has_data=Signal::derive(move || loaded.get())
                error=Signal::derive(move || load_error.get().map(|e| e.message))
                noun=trs!(ui.user)
                refresh=Callback::new(move |_| reload.update(|n| *n += 1))
            >
                {message.view()}
                <form id="user-form" novalidate on:submit=submit>
                    <ValidationSummary form=validation />
                    <FormFields disabled=Signal::derive(move || busy.get() || !loaded.get())>
                        <Field label=trs!(ui.username)>
                            <TextInput
                                autocomplete="off"
                                required=true
                                validation_field="username"
                                value=Signal::derive(move || username.get())
                                on_input=move |e| username.set(event_target_value(&e))
                            />
                        </Field>
                        <Field label=Signal::derive(move || {
                            (if id.is_some() {
                                leptos_i18n::t_string!(
                                    i18n, ui.new_password_leave_empty_to_keep_current
                                )
                            } else {
                                leptos_i18n::t_string!(i18n, ui.temporary_password)
                            })
                                .to_owned()
                        })>
                            <TextInput
                                input_type="password"
                                autocomplete="new-password"
                                required=id.is_none()
                                validation_field="password"
                                value=Signal::derive(move || password.get())
                                on_input=move |e| password.set(event_target_value(&e))
                            />
                        </Field>
                        <Select
                            validation_field="role"
                            label=trs!(ui.role)
                            value=role
                            on_change=Callback::new(move |v| role.set(v))
                        >
                            <option value="viewer">{tr!(ui.viewer)}</option>
                            <option value="user">{tr!(ui.user)}</option>
                            <option value="admin">{tr!(ui.administrator_2)}</option>
                            {move || {
                                let slug = role.get();
                                (!matches!(slug.as_str(), "viewer" | "user" | "admin"))
                                    .then(|| {
                                        view! { <option value=slug.clone()>{slug.clone()}</option> }
                                    })
                            }}
                        </Select>
                        <Checkbox
                            label=trs!(ui.require_password_change)
                            checked=reset
                            on_toggle=Callback::new(move |v| reset.set(v))
                        />
                        <Checkbox
                            label=trs!(ui.lock_account)
                            checked=locked
                            on_toggle=Callback::new(move |v| locked.set(v))
                        />
                    </FormFields>
                    <FormFooter>
                        <ActionButton
                            kind="button"
                            style=ButtonStyle::Ghost
                            disabled=Signal::derive(move || busy.get())
                            on_click=move |_| {
                                password.set(String::new());
                                loaded.set(false);
                                cancel_navigation("/users", Default::default());
                            }
                        >
                            {tr!(ui.cancel_changes)}
                        </ActionButton>
                    </FormFooter>
                </form>
            </QueryBoundary>
        </ManagementPage>
    };
    view! {
        <ReadBoundary
            failure=load_error
            has_data=Signal::derive(move || loaded.get())
            fetching=loading
            retry=Callback::new(move |()| reload.update(|n| *n += 1))
            back_href="/users"
            back_label=trs!(ui.back_to_users)
        >
            {content}
        </ReadBoundary>
    }
}

fn list(api: Api, current_user: i64, token: String) -> impl IntoView {
    let i18n = crate::localization::use_i18n();

    let token = StoredValue::new(token);
    let tasks = crate::shared::tasks::ViewTasks::default();
    let queries = expect_context::<ManagementQueries>();
    let query_client = expect_context::<leptos_fetch::QueryClient>();
    let list = queries.users.observe(|| ());
    let confirmed = Signal::derive(move || list.data.with(Option::is_some));
    let search = RwSignal::new(String::new());
    let message = Message::new(String::new());
    if let Some(notice) = use_context::<Notice>() {
        let mut saved = None;
        notice.0.update(|value| saved = value.take());
        if let Some(saved) = saved {
            message.status(saved);
        }
    }
    let busy = RwSignal::new(false);
    let deleting = RwSignal::new(None::<(i64, String)>);
    let remove = move |_| {
        if busy.get_untracked() {
            return;
        }
        if let Some((id, _)) = deleting.get_untracked() {
            busy.set(true);
            tasks.spawn(async move {
                match api
                    .command(
                        "DELETE",
                        &format!("/api/users/{id}"),
                        &token.get_value(),
                        None,
                        None,
                    )
                    .await
                {
                    Ok(_) => {
                        queries
                            .users
                            .confirmed((), |rows| rows.retain(|user| user.id != id));
                        deleting.set(None);
                        query_client.invalidate_all_queries();
                        message.status(
                            leptos_i18n::t_string!(i18n, ui.user_and_owned_data_deleted).to_owned(),
                        );
                    }
                    Err(error) => message.error(error),
                }
                busy.set(false);
            });
        }
    };
    let visible = Signal::derive(move || {
        let needle = search.get().to_lowercase();
        list.data
            .get()
            .unwrap_or_default()
            .into_iter()
            .filter(|user| user.username.to_lowercase().contains(&needle))
            .collect::<Vec<_>>()
    });
    let sorting = TableSorting::new("users", "username", SortDirection::Asc);
    view! {
        <ManagementPage>
            <PageHeader
                title=trs!(ui.users)
                subtitle=trs!(ui.manage_access_roles_and_account_status)
            >
                <RefreshButton fetching=list.fetching on_refresh=list.refresh />
                <ActionLink style=ButtonStyle::Primary href="/users/new">
                    {tr!(ui.create_user)}
                </ActionLink>
            </PageHeader>
            {message.view()}
            <QueryBoundary
                fetching=list.fetching
                has_data=confirmed
                error=list.error
                noun=trs!(ui.users_2)
                refresh=list.refresh
            >
                <QueryControls slot:controls>
                    <ListToolbar
                        search=search
                        count=Signal::derive(move || visible.with(Vec::len))
                        count_known=confirmed
                        label=trs!(ui.search_by_username)
                        noun=trs!(ui.users_2)
                    />
                </QueryControls>
                <DataTable
                    sorting=sorting
                    columns=vec!["username", "role", "status", ""]
                    label=trs!(ui.users)
                    empty=Signal::derive(move || visible.with(Vec::is_empty))
                    headers=vec![trs!(ui.user), trs!(ui.role), trs!(ui.status), trs!(ui.actions)]
                >
                    <TableEmpty slot:empty_content>
                        <ListEmptyState
                            ready=Signal::derive(move || {
                                confirmed.get() && list.error.get().is_none()
                            })
                            count=Signal::derive(move || visible.with(Vec::len))
                            search=search
                            title=trs!(ui.no_users_found)
                            guidance=trs!(ui.create_a_user_to_get_started)
                            can_create=true
                        />
                    </TableEmpty>

                    {move || {
                        sorting
                            .rows(
                                visible.get(),
                                |row, key| match key {
                                    "role" => {
                                        crate::localization::role_label(i18n, &row.role).into()
                                    }
                                    "status" => {
                                        (if row.account_locked {
                                            "locked"
                                        } else if row.password_change_required {
                                            "password_setup"
                                        } else {
                                            "active"
                                        })
                                            .into()
                                    }
                                    _ => row.username.clone().into(),
                                },
                                |row| row.id.into(),
                            )
                            .into_iter()
                            .map(|user| {
                                let id = user.id;
                                let delete_name = user.username.clone();
                                let impersonate_name = user.username.clone();
                                let own_account = id == current_user;
                                let can_impersonate = !user.account_locked
                                    && !user.password_change_required;
                                view! {
                                    <tr>
                                        <th scope="row">
                                            <a href=format!("/users/{id}/edit")>{user.username}</a>
                                        </th>
                                        <td>{crate::localization::role_label(i18n, &user.role)}</td>
                                        <td>
                                            {move || {
                                                if user.account_locked {
                                                    leptos_i18n::t_string!(i18n, ui.locked)
                                                } else if user.password_change_required {
                                                    leptos_i18n::t_string!(i18n, ui.password_setup)
                                                } else {
                                                    leptos_i18n::t_string!(i18n, ui.active)
                                                }
                                            }}
                                        </td>
                                        <td>
                                            <div class="row-actions">
                                                <a href=format!("/users/{id}/edit")>{tr!(ui.edit)}</a>
                                                <ActionButton
                                                    disabled=Signal::derive(move || {
                                                        !can_impersonate || busy.get()
                                                    })
                                                    on_click=move |_| {
                                                        if busy.get_untracked() {
                                                            return;
                                                        }
                                                        busy.set(true);
                                                        let name = impersonate_name.clone();
                                                        tasks
                                                            .spawn(async move {
                                                                match api
                                                                    .form(
                                                                        "/auth/impersonate",
                                                                        &token.get_value(),
                                                                        &[("username", name)],
                                                                    )
                                                                    .await
                                                                {
                                                                    Ok(_) => navigate("/"),
                                                                    Err(error) => message.error(error),
                                                                }
                                                                busy.set(false);
                                                            });
                                                    }
                                                >
                                                    {tr!(ui.view_as)}
                                                </ActionButton>
                                                <ActionButton
                                                    style=ButtonStyle::Ghost
                                                    size=ControlSize::Small
                                                    disabled=Signal::derive(move || own_account || busy.get())
                                                    title=Signal::derive(move || {
                                                        (if own_account {
                                                            leptos_i18n::t_string!(
                                                                i18n, ui.you_cannot_delete_your_own_account
                                                            )
                                                        } else {
                                                            leptos_i18n::t_string!(i18n, ui.delete_this_user)
                                                        })
                                                            .to_owned()
                                                    })
                                                    on_click=move |_| {
                                                        message.clear();
                                                        deleting.set(Some((id, delete_name.clone())))
                                                    }
                                                >
                                                    {tr!(ui.delete)}
                                                </ActionButton>
                                            </div>
                                        </td>
                                    </tr>
                                }
                            })
                            .collect_view()
                    }}
                </DataTable>

                {move || {
                    deleting
                        .get()
                        .map(|(_, name)| {
                            view! {
                                <DeleteConfirmation
                                    title=leptos_i18n::t_string!(
                                        i18n, messages.delete_arg0, arg0 = (name).to_string()
                                    )
                                    description=trs!(
                                        ui.this_permanently_removes_the_account_and_its_owned_campaigns_templates_and_other
                                    )
                                    confirm_label=trs!(ui.delete_user_and_data)
                                    busy=busy
                                    on_confirm=Callback::new(remove)
                                    on_cancel=Callback::new(move |()| deleting.set(None))
                                    message=message
                                />
                            }
                        })
                }}
            </QueryBoundary>
        </ManagementPage>
    }
}
