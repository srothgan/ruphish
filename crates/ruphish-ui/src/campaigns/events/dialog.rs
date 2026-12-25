//! The dialog for correcting one participant's events.
use crate::api::client::Api;
use crate::campaigns::delivery::history::History;
use crate::campaigns::events::edit_state::Editor;
use crate::shared::components::{ActionButton, Dialog, QueryBoundary};
use crate::tr;
use crate::trs;
use leptos::prelude::*;

/// Whose events are corrected, and where they are read from.
#[derive(Clone)]
pub(crate) struct Subject {
    pub campaign: StoredValue<String>,
    /// Participant reference accepted by the event API.
    pub participant: String,
    /// How this page names the participant.
    pub label: Signal<String>,
    pub history: RwSignal<History>,
    /// Load this history again; `true` continues with older events.
    pub load: Callback<bool>,
}

pub(crate) fn dialog(api: Api, subject: Subject, open: RwSignal<bool>) -> impl IntoView {
    let Subject {
        campaign,
        participant,
        label,
        history,
        load,
    } = subject;
    let editor = RwSignal::new(Editor::default());
    let locked = Signal::derive(move || editor.with(|s| s.busy || s.pending.is_some()));
    let tasks = crate::shared::tasks::ViewTasks::default();
    let can_leave = crate::shared::navigation::confirm_leave_action();
    let close = Callback::new(move |()| {
        if locked.get_untracked() {
            return;
        }
        tasks.spawn(async move {
            if can_leave().await && !locked.get_untracked() {
                editor.update(Editor::cancel);
                open.set(false);
            }
        });
    });
    view! {
        <Dialog title=trs!(ui.edit_timeline) class="event-edit-dialog" busy=locked on_cancel=close>
            <div class="recipient-history-heading">
                <div>
                    <h2>{tr!(ui.edit_timeline)}</h2>
                    <p>{move || label.get()}</p>
                </div>
                <ActionButton disabled=locked on_click=move |_| close.run(())>
                    {tr!(ui.close)}
                </ActionButton>
            </div>
            <QueryBoundary
                fetching=Signal::derive(move || history.with(History::loading))
                has_data=Signal::derive(move || history.with(History::has_loaded))
                error=Signal::derive(move || history.with(|h| h.error.clone()))
                noun=trs!(ui.recipient_history)
                refresh=Callback::new(move |()| {
                    load.run(history.with_untracked(|h| h.retry_older));
                })
            >
                {crate::campaigns::events::table::table(
                    api,
                    campaign,
                    participant,
                    history,
                    editor,
                )}
                <Show when=move || {
                    history.with(|h| h.next_event.is_some() || h.next_attempt.is_some())
                }>
                    <ActionButton
                        disabled=Signal::derive(move || {
                            locked.get() || editor.with(|s| s.draft.is_some())
                                || history.with(History::loading)
                        })
                        on_click=move |_| load.run(true)
                    >
                        {tr!(ui.load_earlier_history)}
                    </ActionButton>
                </Show>
            </QueryBoundary>
        </Dialog>
    }
}
