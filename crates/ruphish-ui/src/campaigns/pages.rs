//! Campaign preparation and operational delivery views within the shared shell.
use crate::account::access::can_modify;
use crate::api::client::Api;
use crate::campaigns::completion::{self, Editor};
use crate::campaigns::delivery::rows::{Action, Decision};
use crate::campaigns::editor::CampaignEditor;
use crate::campaigns::queries::CampaignQueries;
use crate::campaigns::working_hours::view::{self as working_hours, WorkingHoursDetails};
use crate::shared::components::*;
use crate::shared::feedback::Message;
use crate::tr;
use crate::trs;
use leptos::prelude::*;
use leptos_router::hooks::{use_navigate, use_params_map, use_query_map};
use ruphish_contracts::campaign::reads;
use ruphish_domain::{
    campaign::{CampaignStatus, DeliveryState, DirectoryState},
    reporting::{Mode, ParticipantReference, SortDirection},
};
use serde_json::json;
use std::sync::Arc;
use wasm_bindgen::prelude::*;

use crate::shared::datetime::display::instant;
use crate::shared::datetime::display::zone_name as local_zone;
#[wasm_bindgen(inline_js = "export function campaignKey(){return crypto.randomUUID()}")]
extern "C" {
    #[wasm_bindgen(catch,js_name=campaignKey)]
    pub(crate) fn random_key() -> Result<String, JsValue>;
}

/// Mark a pseudonymous campaign beside its name. Identified campaigns stay unmarked.
pub(crate) fn reporting_badge(mode: Mode) -> Option<impl IntoView> {
    (mode == Mode::Pseudonymous).then(|| {
        view! {
            " "
            <StatusBadge tone=StatusTone::Neutral>{tr!(ui.pseudonymous)}</StatusBadge>
        }
    })
}

/// Whether results are pseudonymized, worded like the other campaign choices.
pub(crate) fn pseudonymize_state(mode: Mode) -> impl IntoView {
    match mode {
        Mode::Identified => tr!(ui.disabled).into_any(),
        Mode::Pseudonymous => tr!(ui.enabled).into_any(),
    }
}

pub(crate) fn list(api: Api, token: String) -> impl IntoView {
    let i18n = crate::localization::use_i18n();
    let token = StoredValue::new(token);
    let query = use_query_map();
    let filter = RwSignal::new(
        query
            .with(|q| q.get("filter"))
            .filter(|f| matches!(f.as_str(), "drafts" | "active" | "completed"))
            .unwrap_or_else(|| "all".into()),
    );
    let queries = expect_context::<CampaignQueries>();
    let cursors = RwSignal::new(vec![String::new()]);
    let preference = TableSorting::new("campaign-directory", "recent", SortDirection::Desc);
    let sorting = TableSorting {
        current: preference.current,
        change: Callback::new(move |column: crate::shared::table_sort::Sort| {
            batch(move || {
                cursors.set(vec![String::new()]);
                preference.change.run(column);
            })
        }),
    };
    let after = Memo::new(move |_| cursors.with(|v| v.last().cloned().unwrap_or_default()));
    let selection = Memo::new(move |_| {
        (
            filter.get(),
            after.get(),
            sorting.current.get().column,
            sorting.order(),
        )
    });
    let read = queries.directory.observe(move || selection.get());
    let presentation = read.presentation(move || selection.get());
    let rows = Signal::derive(move || {
        presentation
            .data
            .get()
            .map(|page| page.items)
            .unwrap_or_default()
    });
    let next = Signal::derive(move || {
        read.data
            .get()
            .and_then(|page| page.next_after)
            .filter(|next| *next != after.get())
    });
    let busy = read.fetching;
    let loaded = Signal::derive(move || presentation.data.with(Option::is_some));
    let delete_message = Message::new(String::new());
    let delete_error = RwSignal::new(None::<crate::api::error::ApiError>);
    let needs_review = Signal::derive(move || {
        delete_error.with(|e| {
            e.as_ref()
                .is_some_and(crate::api::error::ApiError::needs_write_recovery)
        })
    });
    let can_edit = can_modify();
    let deleting = RwSignal::new(None::<reads::DirectoryRow>);
    let mutating = RwSignal::new(false);
    let tasks = crate::shared::tasks::ViewTasks::default();
    let confirm = Callback::new(move |()| {
        let Some(target) = deleting.get_untracked() else {
            return;
        };
        if mutating.get_untracked() || needs_review.get_untracked() {
            return;
        }
        mutating.set(true);
        delete_message.clear();
        tasks.spawn(async move {
            let id = target.id;
            let (kind, path) = match (target.state, target.revision) {
                (DirectoryState::Draft(_), Some(revision)) => (
                    "draft",
                    format!("/api/campaign-drafts/{id}?revision={revision}"),
                ),
                (DirectoryState::Draft(_), None) => {
                    delete_message.error(api.invalid_read());
                    mutating.set(false);
                    return;
                }
                (DirectoryState::Campaign(_), _) => ("campaign", format!("/api/campaigns/{id}")),
            };
            match api
                .command_response("DELETE", &path, &token.get_value(), None, None)
                .await
            {
                Ok(_) => {
                    queries.deleted(kind, &id);
                    deleting.set(None);
                    // Deleting the last row on a later page returns to the previous page.
                    batch(move || {
                        if rows.with_untracked(Vec::is_empty)
                            && cursors.with_untracked(|c| c.len() > 1)
                        {
                            cursors.update(|c| {
                                c.pop();
                            });
                        }
                    });
                }
                Err(e) => {
                    delete_message.error(e.message.clone());
                    delete_error.set(Some(e));
                }
            }
            mutating.set(false);
        });
    });
    view! {
        <ManagementPage>
            <PageHeader
                title=trs!(ui.campaigns)
                subtitle=trs!(ui.prepare_a_simulation_and_follow_its_delivery_progress)
            >
                <RefreshButton
                    fetching=read.fetching
                    on_refresh=read.refresh
                    disabled=Signal::derive(move || busy.get() || mutating.get())
                />
                <ActionLink style=ButtonStyle::Primary hidden={!can_edit} href="/campaigns/new">
                    {tr!(ui.create_campaign)}
                </ActionLink>
            </PageHeader>
            <QueryBoundary
                fetching=busy
                has_data=loaded
                error=read.error
                noun=trs!(ui.campaigns)
                refresh=read.refresh
            >
                <QueryControls slot:controls>
                    <TableToolbar title=trs!(ui.campaigns)>
                        <Select
                            label=trs!(ui.campaign_filter)
                            value=Signal::derive(move || filter.get())
                            on_change=Callback::new(move |v: String| batch(move || {
                                cursors.set(vec![String::new()]);
                                filter.set(v);
                            }))
                        >
                            <option value="all">{tr!(ui.all_campaigns)}</option>
                            <option value="drafts">{tr!(ui.drafts)}</option>
                            <option value="active">{tr!(ui.active_campaigns_filter)}</option>
                            <option value="completed">{tr!(ui.completed_campaigns_filter)}</option>
                        </Select>
                    </TableToolbar>
                </QueryControls>
                <DataTable
                    sorting=sorting
                    columns=vec!["name", "status", "total", "launch", ""]
                    label=trs!(ui.campaigns)
                    empty=Signal::derive(move || rows.get().is_empty())
                    headers=vec![
                        trs!(ui.campaign),
                        trs!(ui.lifecycle),
                        trs!(ui.recipients),
                        trs!(ui.launch),
                        trs!(ui.actions),
                    ]
                >
                    <TableEmpty slot:empty_content>
                        <Show when=move || {
                            loaded.get() && !busy.get() && read.error.get().is_none()
                                && rows.get().is_empty()
                        }>
                            <EmptyState title=Signal::derive(move || {
                                if filter.get() == "drafts" {
                                    leptos_i18n::t_string!(i18n,ui.no_drafts).to_owned()
                                } else {
                                    leptos_i18n::t_string!(i18n,ui.no_campaigns_on_this_page)
                                        .to_owned()
                                }
                            })>
                                {can_edit
                                    .then(|| {
                                        view! {
                                            <p>
                                                {tr!(
                                                    ui.create_a_campaign_to_select_an_audience_review_content_and_choose_a_schedule
                                                )}
                                            </p>
                                        }
                                    })}
                            </EmptyState>
                        </Show>
                    </TableEmpty>

                    {move || {
                        rows.get()
                            .into_iter()
                            .map(|r| {
                                let id = r.id.clone();
                                let (href, status) = match r.state {
                                    DirectoryState::Draft(_) => {
                                        (format!("/campaigns/drafts/{id}"), None)
                                    }
                                    DirectoryState::Campaign(status) => {
                                        let section = Section::landing(status).path();
                                        (format!("/campaigns/{id}/{section}"), Some(status))
                                    }
                                };
                                let draft = status.is_none();
                                let view_href = href.clone();
                                let name = r.name.clone();
                                let target = r.clone();
                                view! {
                                    <tr>
                                        <th scope="row">
                                            <a href=view_href
                                                .clone()>
                                                {if name.is_empty() {
                                                    leptos_i18n::t_string!(i18n, ui.untitled_campaign)
                                                        .to_owned()
                                                } else {
                                                    name
                                                }}
                                            </a>
                                            {reporting_badge(r.reporting_mode)}
                                        </th>
                                        <td>
                                            {match status {
                                                None => {
                                                    view! {
                                                        <StatusBadge tone=StatusTone::Warning>
                                                            {tr!(ui.draft)}
                                                        </StatusBadge>
                                                    }
                                                        .into_any()
                                                }
                                                Some(status) => {
                                                    crate::localization::event_label(i18n, status.as_str())
                                                        .into_any()
                                                }
                                            }}
                                        </td>
                                        <td>
                                            {r
                                                .total
                                                .map(|n| n.to_string())
                                                .unwrap_or_else(|| {
                                                    leptos_i18n::t_string!(i18n,ui.not_set).to_owned()
                                                })}
                                        </td>
                                        <td>
                                            {if draft {
                                                leptos_i18n::t_string!(i18n,ui.not_scheduled).to_owned()
                                            } else {
                                                instant(&r.launch_date.clone().into())
                                            }}
                                        </td>
                                        <td>
                                            <ResourceActions
                                                view_href=view_href
                                                edit_href=format!("{href}/edit")
                                                can_edit=can_edit
                                                hide_edit=!draft
                                                disabled=Signal::derive(move || mutating.get())
                                                on_delete=Callback::new(move |()| {
                                                    delete_message.clear();
                                                    delete_error.set(None);
                                                    deleting.set(Some(target.clone()));
                                                })
                                            ></ResourceActions>
                                        </td>
                                    </tr>
                                }
                            })
                            .collect_view()
                    }}
                </DataTable>
                <PaginationControls
                    disabled=Signal::derive(move || busy.get() || mutating.get())
                    has_previous=Signal::derive(move || cursors.with(|c| c.len() > 1))
                    has_next=Signal::derive(move || next.get().is_some())
                    on_previous=Callback::new(move |()| {
                        cursors
                            .update(|c| {
                                c.pop();
                            })
                    })
                    on_next=Callback::new(move |()| {
                        if let Some(cursor) = next.get_untracked() {
                            cursors.update(|c| c.push(cursor));
                        }
                    })
                />
                {move || {
                    deleting
                        .get()
                        .map(|target| {
                            let draft = matches!(target.state, DirectoryState::Draft(_));
                            view! {
                                <DeleteConfirmation
                                    title=if draft {
                                        trs!(ui.delete_draft)
                                    } else {
                                        trs!(ui.delete_campaign)
                                    }
                                    description=if draft {
                                        trs!(ui.delete_draft_description)
                                    } else {
                                        trs!(
                                            ui.campaign_history_will_be_removed_already_submitted_mail_cannot_be_recalled
                                        )
                                    }
                                    confirm_label=trs!(ui.delete)
                                    busy=Signal::derive(move || mutating.get())
                                    message=delete_message
                                    confirm_disabled=needs_review
                                    on_confirm=confirm
                                    on_cancel=Callback::new(move |()| deleting.set(None))
                                >
                                    <DeleteRecovery
                                        error=delete_error
                                        saved_href=Signal::derive(move || {
                                            deleting
                                                .get()
                                                .map(|target| match target.state {
                                                    DirectoryState::Draft(_) => {
                                                        format!("/campaigns/drafts/{}", target.id)
                                                    }
                                                    DirectoryState::Campaign(_) => {
                                                        format!("/campaigns/{}", target.id)
                                                    }
                                                })
                                                .unwrap_or_default()
                                        })
                                    />
                                </DeleteConfirmation>
                            }
                        })
                }}
            </QueryBoundary>
        </ManagementPage>
    }
}
/// Resolve the campaign entry URL before mounting a section. Results has one route owner.
pub(crate) fn entry() -> impl IntoView {
    let params = use_params_map();
    view! {
        <For
            each=move || vec![params.with(|p| p.get("id")).unwrap_or_default()]
            key=|id| id.clone()
            children=move |id| {
                if id.parse::<i64>().ok().is_some_and(|id| id > 0) {
                    entry_redirect(id).into_any()
                } else {
                    view! {
                        <NotFoundPage
                            back_href="/campaigns"
                            back_label=trs!(ui.back_to_campaigns)
                        />
                    }
                        .into_any()
                }
            }
        />
    }
}

fn entry_redirect(id: String) -> impl IntoView {
    let id = StoredValue::new(id);
    let location = leptos_router::hooks::use_location();
    let read = expect_context::<CampaignQueries>()
        .context
        .observe(move || id.get_value());
    let loaded = Signal::derive(move || read.data.with(Option::is_some));
    view! {
        <ReadBoundary
            failure=read.failure
            has_data=loaded
            fetching=read.fetching
            retry=read.refresh
            back_href="/campaigns"
            back_label=trs!(ui.back_to_campaigns)
        >
            <QueryBoundary
                fetching=read.fetching
                has_data=loaded
                error=read.error
                noun=trs!(ui.campaign)
                refresh=read.refresh
            >
                {move || {
                    read.data
                        .get()
                        .map(|campaign| {
                            let mut target = format!(
                                "/campaigns/{}/{}",
                                id.get_value(),
                                Section::landing(campaign.status).path(),
                            );
                            let search = location.search.get_untracked();
                            if !search.is_empty() {
                                target.push('?');
                                target.push_str(search.trim_start_matches('?'));
                            }
                            let hash = location.hash.get_untracked();
                            if !hash.is_empty() {
                                target.push('#');
                                target.push_str(hash.trim_start_matches('#'));
                            }
                            view! {
                                <leptos_router::components::Redirect
                                    path=target
                                    options=leptos_router::NavigateOptions {
                                        replace: true,
                                        scroll: false,
                                        ..Default::default()
                                    }
                                />
                            }
                        })
                }}
            </QueryBoundary>
        </ReadBoundary>
    }
}

pub(crate) fn new(api: Api, token: String) -> impl IntoView {
    crate::account::access::editor(None, || create(api, token).into_any())
}

fn create(api: Api, token: String) -> impl IntoView {
    let query = use_query_map();
    let drafts = use_context::<crate::resources::imports::drafts::ImportDrafts>();
    let key = query.with(|q| q.get("draft"));
    let initial = key
        .as_ref()
        .and_then(|key| drafts.and_then(|store| store.get("campaigns", key)))
        .and_then(|stored| {
            stored
                .draft
                .with_untracked(|draft| serde_json::from_value(draft.value().clone()).ok())
        });
    if let Some(key) = key {
        on_cleanup(move || {
            if let Some(store) = drafts {
                store.remove(&key);
            }
        });
        if initial.is_none() {
            return view! {
                <ManagementPage>
                    <h1>{tr!(ui.draft_unavailable)}</h1>
                    <a href="/campaigns">{tr!(ui.return_to_campaigns)}</a>
                </ManagementPage>
            }
            .into_any();
        }
    }
    view! { <CampaignEditor api=api token=token initial=initial saved=None /> }.into_any()
}

pub(crate) fn detail(api: Api, token: String, section: Section) -> impl IntoView {
    let params = use_params_map();
    let token = StoredValue::new(token);
    view! {
        <For
            each=move || vec![params.with(|p| p.get("id").unwrap_or_default())]
            key=|id| id.clone()
            children=move |id| {
                if id.parse::<i64>().ok().is_some_and(|id| id > 0) {
                    show(api, token.get_value(), id, section).into_any()
                } else {
                    view! {
                        <NotFoundPage
                            back_href="/campaigns"
                            back_label=trs!(ui.back_to_campaigns)
                        />
                    }
                        .into_any()
                }
            }
        />
    }
}

fn show(api: Api, token: String, id: String, section: Section) -> impl IntoView {
    let i18n = crate::localization::use_i18n();

    let id = StoredValue::new(id);
    let drafts = use_context::<crate::resources::imports::drafts::ImportDrafts>();
    let duplicate_navigate = use_navigate();
    let token = StoredValue::new(token);
    let navigate = use_navigate();
    let can_edit = can_modify();
    let refresh_state = crate::campaigns::queries::RefreshState::provide();
    let query_params = leptos_router::hooks::use_query_map();
    let selected_recipient = Memo::new(move |_| {
        query_params
            .with(|q| q.get("recipient"))
            .and_then(|v| ParticipantReference::parse(&v))
    });
    let queries = expect_context::<CampaignQueries>();
    let cursors = RwSignal::new(Vec::<String>::new());
    let preference = TableSorting::new("campaign-delivery", "priority", SortDirection::Asc);
    let sorting = TableSorting {
        current: preference.current,
        change: Callback::new(move |column: crate::shared::table_sort::Sort| {
            batch(move || {
                cursors.set(Vec::new());
                preference.change.run(column);
            })
        }),
    };
    let after = Memo::new(move |_| cursors.with(|v| v.last().cloned().unwrap_or_default()));
    let busy = RwSignal::new(false);
    let visible = crate::api::query::document_visible();
    let context = queries
        .context
        .observe_polling(move || id.get_value(), visible);
    let delivery_key = Memo::new(move |_| {
        let recipient = selected_recipient.get();
        CampaignQueries::delivery_key(
            id.get_value(),
            recipient.as_ref().map(ParticipantReference::as_str),
            &after.get(),
            &sorting.current.get().column,
            &sorting.order(),
        )
    });
    let read = if section == Section::Delivery {
        queries.delivery.observe_polling(
            move || delivery_key.get(),
            Signal::derive(move || visible.get() && !busy.get() && section == Section::Delivery),
        )
    } else {
        crate::api::query::QueryView {
            data: Signal::derive(|| None),
            error: Signal::derive(|| None),
            failure: Signal::derive(|| None),
            fetching: false.into(),
            refresh: Callback::new(|_| {}),
        }
    };
    let delivery = read.presentation(move || delivery_key.get());
    let data = delivery.data;
    let positions = Memo::new(move |_| {
        data.with(|page| {
            page.as_ref()
                .map(|page| {
                    crate::shared::table_sort::row_positions(
                        page.items
                            .iter()
                            .filter_map(|row| row.participant.reference.clone()),
                    )
                })
                .unwrap_or_default()
        })
    });
    let confirmed = Signal::derive(move || context.data.with(Option::is_some));
    let next = Signal::derive(move || {
        data.with(|page| page.as_ref().and_then(|page| page.next_cursor.clone()))
            .filter(|next| *next != after.get())
    });
    crate::campaigns::queries::RefreshState::register(context.fetching);
    crate::campaigns::queries::RefreshState::register(read.fetching);
    let header_loading = refresh_state.fetching();
    let content_ready = refresh_state.ready();
    let loading = read.fetching;
    let tasks = crate::shared::tasks::ViewTasks::default();
    let message = Message::new(String::new());
    let action = RwSignal::new(None::<Action>);
    let deadline = RwSignal::new(None::<Editor>);
    let completed = Signal::derive(move || {
        context.data.with(|c| {
            c.as_ref()
                .is_some_and(|c| c.status == CampaignStatus::Completed)
        })
    });
    let duplicate = Callback::new(move |_| {
        if busy.get_untracked() {
            return;
        }
        let navigate = duplicate_navigate.clone();
        busy.set(true);
        tasks.spawn(async move {
            match api
                .get(&format!("/api/campaigns/{}/draft", id.get_value()))
                .await
                .map_err(|e| e.message)
                .and_then(|value| {
                    serde_json::from_value::<ruphish_contracts::campaign::workflow::Duplicate>(
                        value,
                    )
                    .map_err(|_| api.invalid_read())
                }) {
                Ok(value) => {
                    let inserted = drafts
                        .ok_or_else(|| {
                            leptos_i18n::t_string!(i18n, ui.draft_store_unavailable).to_owned()
                        })
                        .and_then(|store| {
                            store
                                .insert(
                                    "campaigns",
                                    crate::resources::draft::ResourceDraft::new(json!(value)),
                                    crate::resources::imports::preparation::ImportReview {
                                        notes: vec![],
                                        rejected_rows: vec![],
                                        requires_acknowledgement: false,
                                        acknowledged: true,
                                    },
                                )
                                .map_err(|e| crate::localization::import_error(i18n, &e))
                        });
                    match inserted {
                        Ok(key) => {
                            navigate(&format!("/campaigns/new?draft={key}"), Default::default())
                        }
                        Err(e) => message.error(e),
                    }
                }
                Err(e) => message.error(e),
            }
            busy.set(false);
        });
    });
    let confirm = Callback::new(move |()| {
        let Some(chosen) = action.get_untracked() else {
            return;
        };
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        let navigate = navigate.clone();
        tasks.spawn(async move {
            let id = id.get_value();
            let (method, path, body) = match &chosen {
                Action::Delete => ("DELETE", format!("/api/campaigns/{id}"), None),
                Action::Complete => ("POST", format!("/api/campaigns/{id}/complete"), None),
                Action::Deliver(Decision {
                    action,
                    participant,
                    generation,
                }) => (
                    "POST",
                    format!("/api/campaigns/{id}/delivery/{participant}"),
                    Some(json!({"action":action,"generation":generation})),
                ),
            };
            match api
                .command(method, &path, &token.get_value(), body.as_ref(), None)
                .await
            {
                Ok(_) => {
                    action.set(None);
                    message.status(leptos_i18n::t_string!(i18n, ui.campaign_updated).to_owned());
                    if matches!(chosen, Action::Delete) {
                        queries.deleted("campaign", &id);
                        navigate("/campaigns", Default::default());
                    } else {
                        queries.changed(&id);
                    }
                }
                Err(e) => message.error(e),
            }
            busy.set(false);
        });
    });
    let content = view! {
        <ManagementPage>
            <BackLink href="/campaigns">{tr!(ui.back_to_campaigns)}</BackLink>
            <PageHeader
                title=Signal::derive(move || {
                    if confirmed.get() {
                        context
                            .data
                            .with(|c| c.as_ref().map(|c| c.name.clone()).unwrap_or_default())
                    } else {
                        leptos_i18n::t_string!(i18n,ui.campaign).to_owned()
                    }
                })
                badge=Signal::derive(move || crate::localization::event_label(
                    i18n,
                    context.data.with(|c| c.as_ref().map(|c| c.status.as_str()).unwrap_or_default()),
                ))
                mark=Signal::derive(move || {
                    if context
                        .data
                        .with(|c| {
                            c.as_ref().is_some_and(|c| c.reporting_mode == Mode::Pseudonymous)
                        })
                    {
                        leptos_i18n::t_string!(i18n, ui.pseudonymous).to_owned()
                    } else {
                        String::new()
                    }
                })
            >
                <RefreshButton
                    fetching=header_loading
                    disabled=busy
                    on_refresh=Callback::new(move |_| queries.changed(&id.get_value()))
                />
                <Show when=move || section == Section::Results>
                    <crate::campaigns::results::page::ExportMenu
                        api=api
                        campaign=id
                        filter=Signal::derive({
                            let filters = crate::campaigns::results::page::filters();
                            move || filters.get()
                        })
                        ready=Signal::derive(move || confirmed.get() && content_ready.get())
                        message=message
                    />
                </Show>
                <Show when=move || can_edit>
                    <ActionMenu
                        label=trs!(ui.actions)
                        disabled=Signal::derive(move || busy.get() || !confirmed.get())
                    >
                        <ActionButton
                            hidden=!can_edit
                            disabled=Signal::derive(move || busy.get() || !confirmed.get())
                            on_click=duplicate
                        >
                            {tr!(ui.duplicate)}
                        </ActionButton>
                        <ActionButton
                            hidden=!can_edit
                            disabled=Signal::derive(move || {
                                busy.get() || !confirmed.get() || completed.get()
                            })
                            on_click=move |_| {
                                deadline
                                    .set(
                                        context
                                            .data
                                            .with_untracked(|c| {
                                                c.as_ref()
                                                    .map(|c| Editor::open(
                                                        c,
                                                        &crate::shared::datetime::display::zone(),
                                                    ))
                                            }),
                                    )
                            }
                        >
                            {tr!(completion.set)}
                        </ActionButton>
                        <ActionButton
                            hidden=!can_edit
                            disabled=Signal::derive(move || {
                                busy.get() || !confirmed.get() || completed.get()
                            })
                            on_click=move |_| {
                                action.set(Some(Action::Complete));
                            }
                        >
                            {tr!(ui.complete_campaign)}
                        </ActionButton>
                        <ActionButton
                            style=ButtonStyle::Ghost
                            hidden=!can_edit
                            disabled=Signal::derive(move || busy.get() || !confirmed.get())
                            on_click=move |_| {
                                action.set(Some(Action::Delete));
                            }
                        >
                            {tr!(ui.delete)}
                        </ActionButton>
                    </ActionMenu>
                </Show>
            </PageHeader>
            <nav class="campaign-sections" aria-label=move || trs!(ui.campaign).get()>
                {[
                    (Section::Setup, trs!(ui.setup)),
                    (Section::Delivery, trs!(ui.delivery)),
                    (Section::Results, trs!(ui.results)),
                    (Section::Connections, trs!(ui.resources)),
                ]
                    .into_iter()
                    .map(|(item, label)| {
                        view! {
                            <a
                                href=format!("/campaigns/{}/{}", id.get_value(), item.path())
                                aria-current=if section == item { Some("page") } else { None }
                            >
                                {move || label.get()}
                            </a>
                        }
                    })
                    .collect_view()}
            </nav>
            <QueryBoundary
                fetching=context.fetching
                has_data=confirmed
                error=context.error
                noun=trs!(ui.campaign)
                refresh=context.refresh
            >

                {message.view()}
                {match section {
                    Section::Delivery => {
                        view! {
                            <section>
                                <QueryBoundary
                                    fetching=loading
                                    has_data=Signal::derive(move || {
                                        delivery.data.with(Option::is_some)
                                    })
                                    error=read.error
                                    noun=trs!(ui.campaign_delivery)
                                    refresh=read.refresh
                                >
                                    <Show when=move || {
                                        data.with(|page| {
                                            page.as_ref().is_some_and(|page| !page.mailer_enabled)
                                        })
                                    }>
                                        <p class="form-message error">
                                            {tr!(ui.delivery_processing_is_disabled_in_this_process)}
                                        </p>
                                    </Show>
                                    <Show when=move || { confirmed.get() }>
                                        <Show when=move || selected_recipient.get().is_some()>
                                            <BackLink href=format!(
                                                "/campaigns/{}/delivery",
                                                id.get_value(),
                                            )>{tr!(ui.recipients)}</BackLink>
                                        </Show>
                                        {working_hours::closed_notice(data)}
                                        {delivery_progress(data)}
                                        <DataTable
                                            empty=Signal::derive(move || {
                                                data.with(|p| p.as_ref().is_none_or(|p| p.items.is_empty()))
                                            })
                                            sorting=sorting
                                            columns=vec![
                                                "",
                                                "participant",
                                                "state",
                                                "due",
                                                "attempt_count",
                                            ]
                                            label=trs!(ui.campaign_delivery)
                                            headers=vec![
                                                trs!(ui.history),
                                                trs!(ui.recipient),
                                                trs!(ui.delivery),
                                                trs!(ui.next_last_due),
                                                trs!(ui.attempts_and_actions),
                                            ]
                                        >
                                            <TableEmpty slot:empty_content>
                                                <p>{tr!(ui.no_matching_recipients)}</p>
                                            </TableEmpty>

                                            <For
                                                each=move || {
                                                    data.with(|page| {
                                                        page.as_ref()
                                                            .map(|page| {
                                                                page.items
                                                                    .iter()
                                                                    .filter_map(|row| row.participant.reference.clone())
                                                                    .collect::<Vec<_>>()
                                                            })
                                                            .unwrap_or_default()
                                                    })
                                                }
                                                key=|reference| reference.clone()
                                                children=move |reference| {
                                                    let key = reference.clone();
                                                    crate::campaigns::delivery::rows::recipient_row(
                                                        api,
                                                        id,
                                                        reference,
                                                        Signal::derive(move || {
                                                            let index = positions
                                                                .with(|positions| positions.get(&key).copied());
                                                            data.with(|page| {
                                                                page.as_ref()
                                                                    .and_then(|page| {
                                                                        index.and_then(|index| page.items.get(index))
                                                                    })
                                                                    .cloned()
                                                            })
                                                        }),
                                                        crate::campaigns::delivery::rows::Controls {
                                                            busy,
                                                            can_edit,
                                                            action,
                                                        },
                                                    )
                                                }
                                            />
                                        </DataTable>
                                    </Show>
                                    <PaginationControls
                                        disabled=Signal::derive(move || loading.get() || busy.get())
                                        has_previous=Signal::derive(move || {
                                            !cursors.with(Vec::is_empty)
                                        })
                                        has_next=Signal::derive(move || next.get().is_some())
                                        on_previous=Callback::new(move |()| {
                                            cursors
                                                .update(|v| {
                                                    v.pop();
                                                })
                                        })
                                        on_next=Callback::new(move |()| {
                                            if let Some(next) = next.get_untracked() {
                                                cursors.update(|v| v.push(next));
                                            }
                                        })
                                    />

                                </QueryBoundary>
                            </section>
                        }
                            .into_any()
                    }
                    Section::Results => crate::campaigns::results::page::page(api).into_any(),
                    Section::Setup => {
                        view! { {move || context.data.with(|c| c.as_ref().map(campaign_setup))} }
                            .into_any()
                    }
                    Section::Connections => {
                        view! { {move || context.data.with(|c| c.as_ref().map(campaign_context))} }
                            .into_any()
                    }
                }}
                {completion::view::dialog(api, token, id, context.data, deadline, message)}
                {move || {
                    action
                        .get()
                        .map(|chosen| {
                            let (title, description, label) = match &chosen {
                                Action::Delete => {
                                    (
                                        leptos_i18n::t_string!(i18n, ui.delete_campaign),
                                        leptos_i18n::t_string!(
                                            i18n, ui.campaign_history_will_be_removed_already_submitted_mail_cannot_be_recalled
                                        ),
                                        leptos_i18n::t_string!(i18n, ui.delete_campaign_2),
                                    )
                                }
                                Action::Complete => {
                                    (
                                        leptos_i18n::t_string!(i18n, ui.complete_campaign_2),
                                        leptos_i18n::t_string!(
                                            i18n, ui.pending_delivery_will_stop_already_armed_or_in_flight_submissions_may_still_fini
                                        ),
                                        leptos_i18n::t_string!(i18n, ui.complete_campaign),
                                    )
                                }
                                Action::Deliver(Decision { action: "resend_unknown", .. }) => {
                                    (
                                        leptos_i18n::t_string!(
                                            i18n, ui.resend_despite_an_unknown_outcome
                                        ),
                                        leptos_i18n::t_string!(
                                            i18n, ui.check_your_mail_server_first_the_earlier_attempt_may_have_been_accepted_resendin
                                        ),
                                        leptos_i18n::t_string!(i18n, ui.resend),
                                    )
                                }
                                Action::Deliver(Decision { action: "confirm_accepted", .. }) => {
                                    (
                                        leptos_i18n::t_string!(i18n, ui.confirm_smtp_acceptance),
                                        if context
                                            .data
                                            .with_untracked(|c| {
                                                c.as_ref()
                                                    .is_some_and(|c| c.reporting_mode == Mode::Pseudonymous)
                                            })
                                        {
                                            leptos_i18n::t_string!(
                                                i18n, ui.pseudonymous_confirm_acceptance
                                            )
                                        } else {
                                            leptos_i18n::t_string!(
                                                i18n, ui.use_the_attempt_message_id_to_verify_acceptance_in_your_mail_server_before_recor
                                            )
                                        },
                                        leptos_i18n::t_string!(i18n, ui.confirm_accepted),
                                    )
                                }
                                Action::Deliver(_) => {
                                    (
                                        leptos_i18n::t_string!(i18n, ui.retry_this_delivery),
                                        leptos_i18n::t_string!(
                                            i18n, ui.correct_the_reported_content_account_or_sending_profile_problem_before_retrying
                                        ),
                                        leptos_i18n::t_string!(i18n, ui.retry),
                                    )
                                }
                            };
                            let counts = data
                                .with_untracked(|page| {
                                    page.as_ref()
                                        .map(|page| page.counts.clone())
                                        .unwrap_or_default()
                                });
                            let description = if !matches!(chosen, Action::Deliver(_)) {
                                leptos_i18n::t_string!(
                                    i18n, messages.arg0_pending_arg1_preparing_arg2_submitting_arg3, arg0 = (description).to_string(), arg1 = ([DeliveryState::Ready,DeliveryState::Retry,DeliveryState::Blocked].iter().map(|k|counts.get(k).copied().unwrap_or(0)).sum::<i64>()).to_string(), arg2 = (counts.get(&DeliveryState::Preparing).copied().unwrap_or(0)).to_string(), arg3 = (counts.get(&DeliveryState::Submitting).copied().unwrap_or(0)).to_string()
                                )
                            } else {
                                description.to_owned()
                            };
                            view! {
                                <DeleteConfirmation
                                    title=title
                                    description=description
                                    confirm_label=label
                                    busy=Signal::derive(move || busy.get())
                                    on_confirm=confirm
                                    on_cancel=Callback::new(move |()| action.set(None))
                                    message=message
                                />
                            }
                        })
                }}
            </QueryBoundary>
        </ManagementPage>
    };
    view! {
        <ReadBoundary
            failure=context.failure
            has_data=Signal::derive(move || context.data.with(Option::is_some))
            fetching=context.fetching
            retry=context.refresh
            back_href="/campaigns"
            back_label=trs!(ui.back_to_campaigns)
        >
            {content}
        </ReadBoundary>
    }
}

fn delivery_progress(data: Signal<Option<Arc<reads::Delivery>>>) -> impl IntoView {
    let i18n = crate::localization::use_i18n();
    let states = [
        (
            DeliveryState::Ready,
            "neutral",
            trs!(ui.queued_waiting_for_its_scheduled_time_or_an_available_worker),
        ),
        (
            DeliveryState::Preparing,
            "active",
            trs!(
                ui.a_worker_claimed_this_recipient_and_is_preparing_the_sending_attempt_after_a_cra
            ),
        ),
        (
            DeliveryState::Submitting,
            "active",
            trs!(
                ui.submission_has_been_authorized_but_smtp_acceptance_is_not_yet_recorded_after_a_c
            ),
        ),
        (
            DeliveryState::Retry,
            "warning",
            trs!(ui.a_retryable_failure_was_recorded_another_attempt_is_scheduled_with_a_delay),
        ),
        (
            DeliveryState::Accepted,
            "success",
            trs!(
                ui.smtp_acceptance_was_recorded_or_explicitly_confirmed_by_an_operator_using_mail_s
            ),
        ),
        (
            DeliveryState::Failed,
            "failure",
            trs!(
                ui.content_preparation_failed_the_message_was_permanently_rejected_or_the_retry_lim
            ),
        ),
        (
            DeliveryState::Blocked,
            "warning",
            trs!(
                ui.an_account_resource_or_smtp_configuration_problem_prevents_automatic_progress_co
            ),
        ),
        (
            DeliveryState::Unknown,
            "warning",
            trs!(
                ui.the_message_may_have_been_accepted_but_its_outcome_could_not_be_confirmed_check
            ),
        ),
        (
            DeliveryState::Cancelled,
            "neutral",
            trs!(ui.pending_work_was_cancelled_messages_already_submitted_cannot_be_recalled),
        ),
    ];
    view! {
        <Card class="resource-read-panel delivery-progress" label=trs!(ui.delivery_progress)>
            <h2>{tr!(ui.delivery_progress)}</h2>
            <div class="delivery-chart-layout">
                {crate::campaigns::results::chart::delivery_donut(data)}
                <dl class="delivery-metrics">
                    {states
                        .into_iter()
                        .map(move |(state, tone, explanation)| {
                            let label = Signal::derive(move || crate::localization::delivery_label(
                                i18n,
                                state.as_str(),
                            ));
                            view! {
                                <div
                                    class=format!("delivery-metric {tone}")
                                    class:has-count={move || {
                                        data
                                            .with(|page| {
                                                page.as_ref()
                                                    .and_then(|page| page.counts.get(&state).copied())
                                                    .unwrap_or(0)
                                            }) > 0
                                    }}
                                >
                                    <dt>
                                        <span>{move || label.get()}</span>
                                        <InfoPopover
                                            id=format!("delivery-help-{}", state.as_str())
                                            label=label
                                            explanation=explanation
                                        />
                                    </dt>
                                    <dd>
                                        {move || {
                                            data.with(|page| {
                                                page.as_ref()
                                                    .and_then(|page| page.counts.get(&state).copied())
                                                    .unwrap_or(0)
                                            })
                                        }}
                                    </dd>
                                </div>
                            }
                        })
                        .collect_view()}
                </dl>
            </div>
        </Card>
    }
}

fn campaign_context(c: &reads::Header) -> impl IntoView + use<> {
    let i18n = crate::localization::use_i18n();

    let resource = |resource: &reads::Resource, label: Signal<String>, route: &str| {
        let id = resource.id;
        let name = resource.name.clone();
        view! {
            <div>
                <dt>{move || label.get()}</dt>
                <dd>
                    {match name {
                        Some(name) => {
                            view! { <a href=format!("/{route}/{id}")>{name}</a> }.into_any()
                        }
                        None => {
                            view! {
                                <span>
                                    {move || {
                                        if id == 0 {
                                            leptos_i18n::t_string!(i18n, ui.not_selected).into()
                                        } else {
                                            leptos_i18n::t_string!(
                                                i18n, messages.unavailable_id_arg0, arg0 = (id).to_string()
                                            )
                                        }
                                    }}
                                </span>
                            }
                                .into_any()
                        }
                    }}
                </dd>
            </div>
        }
    };
    let resources = view! {
        {resource(&c.template, trs!(ui.email_template), "templates")}
        {resource(&c.page, trs!(ui.landing_page), "pages")}
        {resource(&c.smtp, trs!(ui.sending_profile), "smtp")}
    };
    let c = c.clone();
    let template_sender = c.template_sender.clone().unwrap_or_default();
    let destination = c.policy.clone();
    let track_opens = c.policy.as_ref().is_none_or(|policy| policy.track_opens);
    view! {
        <Card class="resource-read-panel campaign-context" label=trs!(ui.campaign_details)>
            <h2>{tr!(ui.campaign_details)}</h2>
            <dl class="resource-facts">
                {resources} <div>
                    <dt>{tr!(ui.track_email_opens)}</dt>
                    <dd>
                        {if track_opens {
                            tr!(ui.enabled).into_any()
                        } else {
                            tr!(ui.not_tracked).into_any()
                        }}
                    </dd>
                </div> <div>
                    <dt>{tr!(ui.redirect_destination)}</dt>
                    <dd>
                        {match destination.as_ref().and_then(|policy| policy.learning_page_id) {
                            Some(id) => {
                                view! {
                                    <a href=format!(
                                        "/learning-pages/{id}",
                                    )>{tr!(ui.learning_page)}" #"{id}</a>
                                }
                                    .into_any()
                            }
                            None => {
                                destination
                                    .map(|policy| policy.redirect_url)
                                    .unwrap_or_default()
                                    .into_any()
                            }
                        }}
                    </dd>
                </div> <div>
                    <dt>{tr!(ui.email_subject_template)}</dt>
                    <dd>
                        {c
                            .subject
                            .as_deref()
                            .map(|s| {
                                if s.is_empty() {
                                    leptos_i18n::t_string!(i18n, ui.no_subject)
                                } else {
                                    s
                                }
                            })
                            .unwrap_or(leptos_i18n::t_string!(i18n, ui.unavailable))
                            .to_owned()}
                    </dd>
                </div> <div>
                    <dt>{tr!(ui.sending_profile_from_address)}</dt>
                    <dd>
                        {c
                            .profile_sender
                            .as_deref()
                            .unwrap_or(leptos_i18n::t_string!(i18n, ui.unavailable))
                            .to_owned()}
                    </dd>
                </div> <div>
                    <dt>{tr!(ui.template_from_override)}</dt>
                    <dd>
                        {move || {
                            if template_sender.is_empty() {
                                leptos_i18n::t_string!(i18n, ui.use_sending_profile_address).into()
                            } else {
                                template_sender.clone()
                            }
                        }}
                    </dd>
                </div>
            </dl>
            <p class="resource-usage">
                {leptos_i18n::t!(
                    i18n, messages.times_shown_in_arg0_template_and_sending_profile_details_reflect_the_current_sav, arg0 = (local_zone()).to_string()
                )}
            </p>
        </Card>
    }
}

fn campaign_setup(c: &reads::Header) -> impl IntoView + use<> {
    let c = c.clone();
    let i18n = crate::localization::use_i18n();
    view! {
        <Card class="resource-read-panel" label=trs!(ui.setup)>
            <h2>{tr!(ui.setup)}</h2>
            <dl class="resource-facts">
                <div>
                    <dt>{tr!(ui.recipients)}</dt>
                    <dd>{c.total}</dd>
                </div>
                <div>
                    <dt>{tr!(ui.pseudonymize_results)}</dt>
                    <dd>{pseudonymize_state(c.reporting_mode)}</dd>
                </div>
                <div>
                    <dt>{tr!(ui.scheduled_launch)}</dt>
                    <dd class="data-value">{instant(&c.launch_date.clone().into())}</dd>
                </div>
                <div>
                    <dt>{tr!(ui.initial_distribution_end)}</dt>
                    <dd>
                        {if c.send_by_date.is_none() {
                            leptos_i18n::t_string!(i18n, ui.no_distribution_window).into()
                        } else {
                            instant(&c.send_by_date.clone().into())
                        }}
                    </dd>
                </div>
                <div>
                    <dt>{tr!(ui.public_campaign_url)}</dt>
                    <dd>{c.url.clone()}</dd>
                </div>
                <WorkingHoursDetails hours=Signal::stored(c.working_hours.clone()) />
                {completion::view::details(&c)}
            </dl>
            <AttributionInfo value=Signal::stored(c.attribution.clone()) />
        </Card>
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Section {
    Setup,
    Delivery,
    Results,
    Connections,
}
impl Section {
    pub(crate) fn landing(status: ruphish_domain::campaign::CampaignStatus) -> Self {
        match status {
            ruphish_domain::campaign::CampaignStatus::Completed => Self::Results,
            _ => Self::Delivery,
        }
    }

    pub(crate) fn path(self) -> &'static str {
        match self {
            Self::Setup => "setup",
            Self::Delivery => "delivery",
            Self::Results => "results",
            Self::Connections => "connections",
        }
    }
}
