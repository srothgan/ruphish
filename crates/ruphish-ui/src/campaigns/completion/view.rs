//! The deadline dialog of a launched campaign and its read-only fields.
use super::{Editor, FIELD};
use crate::api::{client::Api, error::ApiError};
use crate::campaigns::{local_time::LocalTimeFields, queries::CampaignQueries};
use crate::shared::components::*;
use crate::shared::datetime::display;
use crate::shared::feedback::Message;
use crate::tr;
use crate::trs;
use leptos::prelude::*;
use ruphish_contracts::campaign::reads::Header;
use ruphish_domain::{campaign::CampaignStatus, datetime};
use serde_json::json;

fn completed(campaign: &Header) -> bool {
    campaign.status == CampaignStatus::Completed
}

/// The plan and, once the server confirms it, the actual completion.
pub(crate) fn details(campaign: &Header) -> impl IntoView + use<> {
    let deadline = campaign.complete_by_date.clone();
    let finished = completed(campaign).then(|| campaign.completed_date.clone());
    view! {
        <DetailText
            label=trs!(completion.title)
            value=Signal::derive(move || {
                deadline
                    .clone()
                    .map(|deadline| display::instant(&deadline.into()))
                    .unwrap_or_default()
            })
            fallback=trs!(completion.none)
        />
        {finished
            .map(|time| {
                view! {
                    <DetailText
                        label=trs!(completion.completed_at)
                        value=Signal::derive(move || {
                            time.clone()
                                .map(|time| display::instant(&time.into()))
                                .unwrap_or_default()
                        })
                        fallback=trs!(ui.time_not_recorded)
                    />
                }
            })}
    }
}

/// Edit the deadline while `opened` holds the campaign it started from.
pub(crate) fn dialog(
    api: Api,
    token: StoredValue<String>,
    id: StoredValue<String>,
    campaign: Signal<Option<Header>>,
    opened: RwSignal<Option<Editor>>,
    page_message: Message,
) -> impl IntoView {
    move || {
        opened
            .get()
            .map(|editor| form(api, token, id, campaign, opened, editor, page_message).into_any())
    }
}

fn form(
    api: Api,
    token: StoredValue<String>,
    id: StoredValue<String>,
    campaign: Signal<Option<Header>>,
    opened: RwSignal<Option<Editor>>,
    editor: Editor,
    page_message: Message,
) -> impl IntoView {
    let i18n = crate::localization::use_i18n();
    let queries = expect_context::<CampaignQueries>();
    let tasks = crate::shared::tasks::ViewTasks::default();
    let planned = editor.planned();
    let editor = RwSignal::new(editor);
    let validation = FormValidation::new(move || {
        editor.with(|editor| editor.validation(datetime::now().as_second()))
    });
    let busy = RwSignal::new(false);
    let message = Message::new(String::new());
    let error = RwSignal::new(None::<ApiError>);
    // The page keeps reading the campaign, so a completion elsewhere ends the edit here.
    let finished = Memo::new(move |_| campaign.with(|c| c.as_ref().is_some_and(completed)));
    let blocked = Signal::derive(move || {
        busy.get()
            || finished.get()
            || error.with(|e| e.as_ref().is_some_and(ApiError::needs_write_recovery))
    });
    let send = move |body: Option<serde_json::Value>| {
        if blocked.get_untracked() {
            return;
        }
        let ticket = validation.ticket();
        busy.set(true);
        message.clear();
        error.set(None);
        tasks.spawn(async move {
            let id = id.get_value();
            let result = api
                .resource_response(
                    if body.is_some() { "PUT" } else { "DELETE" },
                    &format!("/api/campaigns/{id}/completion-deadline"),
                    &token.get_value(),
                    body.as_ref(),
                    Some(&editor.with_untracked(Editor::revision)),
                )
                .await
                .and_then(|(saved, _)| {
                    serde_json::from_value::<Header>(saved)
                        .ok()
                        .filter(|saved| saved.id.to_string() == id)
                        .ok_or_else(|| api.invalid_read_err())
                });
            busy.set(false);
            match result {
                Ok(_) => {
                    page_message
                        .status(leptos_i18n::t_string!(i18n, ui.campaign_updated).to_owned());
                    queries.changed(&id);
                    opened.set(None);
                }
                Err(failure) => {
                    validation.server(ticket, &failure);
                    if failure.needs_write_recovery() || failure.status == 409 {
                        queries.changed(&id);
                    }
                    if !failure.needs_write_recovery() {
                        message.error(failure.message.clone());
                    }
                    error.set(Some(failure));
                }
            }
        });
    };
    let reload = Callback::new(move |()| {
        busy.set(true);
        tasks.spawn(async move {
            let read = queries.context.fetch(id.get_value()).await;
            busy.set(false);
            match (read.data, read.error) {
                (Some(campaign), None) => {
                    opened.set(Some(Editor::open(&campaign, &display::zone())));
                }
                (_, Some(failure)) => message.error(failure.message),
                (None, None) => message.error(api.invalid_read()),
            }
        });
    });
    let default_zone = StoredValue::new(display::zone_name());
    view! {
        <Dialog
            title=trs!(completion.title)
            compact=true
            busy=busy
            on_cancel=Callback::new(move |()| opened.set(None))
        >
            <h2>{tr!(completion.title)}</h2>
            <p>{tr!(completion.help)}</p>
            <LocalTimeFields
                field=FIELD
                value=Signal::derive(move || Some(editor.with(|editor| editor.entered.clone())))
                default_zone=default_zone
                on_local=move |local| editor.update(|editor| editor.entered.local = local)
                on_zone=move |zone| editor.update(|editor| editor.entered.time_zone = zone)
            />
            {message.view()}
            <WriteRecovery
                error=error
                saved_href=format!("/campaigns/{}/setup", id.get_value())
                on_reload=reload
                busy=busy
            />
            <Show when=move || finished.get()>
                <p role="alert">{tr!(errors.campaign_completed)}</p>
            </Show>
            <div class="confirmation-actions">
                <ActionButton
                    style=ButtonStyle::Ghost
                    disabled=busy
                    on_click=move |_| opened.set(None)
                >
                    {tr!(ui.cancel)}
                </ActionButton>
                <div class="row-actions">
                    <ActionButton hidden=!planned disabled=blocked on_click=move |_| send(None)>
                        {tr!(completion.remove)}
                    </ActionButton>
                    <ActionButton
                        style=ButtonStyle::Primary
                        disabled=Signal::derive(move || {
                            blocked.get() || !editor.with(Editor::changed)
                        })
                        on_click=move |_| {
                            if validation.check() {
                                send(Some(json!(editor.with_untracked(Editor::request))));
                            }
                        }
                    >
                        {tr!(ui.save_changes)}
                    </ActionButton>
                </div>
            </div>
        </Dialog>
    }
}
