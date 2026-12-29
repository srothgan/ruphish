//! Preparing a campaign from its audience to its launch, one component per step.
use crate::api::client::Api;
use crate::campaigns::choices::Choices;
use crate::campaigns::draft_state::{Draft, ReviewFlow};
use crate::campaigns::drafts::Persistence;
use crate::campaigns::pages::random_key;
use crate::campaigns::queries::CampaignQueries;
use crate::shared::components::*;
use crate::shared::datetime::display::instant;
use crate::shared::feedback::Message;
use crate::shared::forms::validation::campaign as readiness_report;
use crate::shared::tasks::ViewTasks;
use crate::tr;
use crate::trs;
use leptos::{prelude::*, task::spawn_local_scoped_with_cancellation as spawn_local};
use leptos_router::hooks::use_navigate;
use ruphish_contracts::campaign::{LaunchDraft, Test, reads, workflow::Review as Reviewed};
use ruphish_domain::campaign::draft::{Configuration, Policy};
use serde_json::json;

mod audience;
mod content;
mod review;
mod schedule;
use audience::Audience;
use content::Content;
use review::Review;
use schedule::Schedule;

/// What the steps work with. [`CampaignEditor`] owns the draft; steps only read and edit it.
#[derive(Clone, Copy)]
struct Form {
    api: Api,
    draft: RwSignal<Draft>,
    choices: Signal<Choices>,
    /// Whether `choices` are up to date, so that a resource absent from them is really missing.
    current: Signal<bool>,
    validation: FormValidation,
    message: Message,
    tasks: ViewTasks,
}

/// The step at which a saved draft was left.
fn saved_step(draft: &reads::Draft) -> usize {
    usize::try_from(draft.step).unwrap_or(0).min(3)
}

/// Continue a `saved` draft, or start one from the `initial` values of a copied campaign.
#[component]
pub(crate) fn CampaignEditor(
    api: Api,
    token: String,
    initial: Option<Configuration>,
    saved: Option<reads::Draft>,
) -> impl IntoView {
    let i18n = crate::localization::use_i18n();

    let queries = expect_context::<CampaignQueries>();
    let tasks = ViewTasks::default();
    let token = StoredValue::new(token);
    let navigate = use_navigate();
    let step = RwSignal::new(saved.as_ref().map_or(0, saved_step));
    let draft = RwSignal::new(match (&saved, initial) {
        (Some(saved), _) => Draft {
            value: saved.configuration.clone().into(),
            ..Default::default()
        },
        // Copied values are not saved yet.
        (None, Some(value)) => Draft {
            value,
            generation: 1,
            ..Default::default()
        },
        (None, None) => Draft {
            value: Configuration {
                policy: Some(Policy::default()),
                ..Default::default()
            },
            ..Default::default()
        },
    });
    let persistence = match Persistence::new(api, saved) {
        Ok(persistence) => persistence,
        Err(error) => return view! { <p role="alert">{error}</p> }.into_any(),
    };
    let resource_read = CampaignQueries::resources(true);
    let choices = Signal::derive(move || resource_read.data.get().unwrap_or_default());
    let resources_known = Signal::derive(move || resource_read.data.with(Option::is_some));
    let busy = RwSignal::new(false);
    let loading = resource_read.fetching;
    let current = Signal::derive(move || resources_known.get() && !loading.get());
    let validation_time = RwSignal::new(ruphish_domain::datetime::now().as_second());
    let readiness = move |through: usize| {
        let available = current.get().then(|| choices.get());
        draft.with(|d| {
            readiness_report(&d.value, available.as_ref(), through, validation_time.get())
        })
    };
    let validation = FormValidation::new(move || readiness(step.get()));
    let review_ready = Memo::new(move |_| {
        current.get() && resource_read.error.get().is_none() && readiness(3).is_empty()
    });
    validation.on_reveal(Callback::new(move |field: String| {
        step.set(ruphish_domain::campaign::draft::field_step(&field))
    }));
    let message = Message::new(String::new());
    crate::shared::navigation::protect_draft(move || {
        draft.with(|d| {
            d.generation != persistence.saved_generation.get()
                || d.launch.is_some()
                || persistence.unconfirmed.get()
        })
    });
    let recipient = RwSignal::new(String::new());
    let retry_review = RwSignal::new(0u64);
    let review_flow = StoredValue::new(ReviewFlow::default());
    // Review output/loading/error updates must not retrigger their own request.
    let review_inputs = Memo::new(move |_| {
        (
            step.get(),
            retry_review.get(),
            loading.get() || !resources_known.get() || resource_read.error.get().is_some(),
            draft.with(|d| (d.generation, d.policy_ready(), d.launch.is_some())),
        )
    });
    Effect::new(move |_| {
        let (step, retry, loading, _) = review_inputs.get();
        if step == 3 && !loading && draft.with_untracked(|d| d.launch.is_none()) {
            validation_time.set(ruphish_domain::datetime::now().as_second());
            if !untrack(|| validation.check()) {
                draft.update(Draft::clear_review);
                return;
            }
        }
        let mut request = None;
        draft.update(|state| {
            review_flow.update_value(|flow| {
                request = flow.update(state, step == 3, loading, retry);
            })
        });
        let Some((request, body)) = request else {
            return;
        };
        let validation_ticket = validation.ticket();
        spawn_local(async move {
            let result = api
                .resource_response(
                    "POST",
                    "/api/campaign-drafts/prepare",
                    &token.get_value(),
                    Some(&json!(body)),
                    None,
                )
                .await
                .and_then(|(value, _)| {
                    serde_json::from_value::<Reviewed>(value).map_err(|_| api.invalid_read_err())
                });
            let error = result.as_ref().err().cloned();
            let accepted = draft
                .try_update(|state| state.reviewed(request, result.map_err(|e| e.message)))
                .unwrap_or(false);
            if accepted && let Some(error) = error {
                validation.server(validation_ticket, &error);
            }
        });
    });
    let send_test = move |_| {
        if busy.get_untracked() {
            return;
        }
        let Some(campaign) =
            draft.with_untracked(|d| d.review.as_ref().map(|review| d.command(review)))
        else {
            return;
        };
        busy.set(true);
        tasks.spawn(async move {
            match api
                .command(
                    "POST",
                    "/api/campaigns/test",
                    &token.get_value(),
                    Some(&json!(Test {
                        campaign,
                        email: recipient.get_untracked()
                    })),
                    None,
                )
                .await
            {
                Ok(_) => {
                    #[cfg(not(feature = "demo"))]
                    message.status(
                        leptos_i18n::t_string!(i18n, ui.test_accepted_by_smtp_server).to_owned(),
                    );
                    #[cfg(feature = "demo")]
                    message.local_status(leptos_i18n::t_string!(i18n, demo.test_email).to_owned());
                }
                Err(e) => message.error(e),
            }
            busy.set(false);
        });
    };
    let save_navigate = navigate.clone();
    let save = Callback::new(move |destination: Option<usize>| {
        if busy.get_untracked()
            || draft.with_untracked(|d| d.launch.is_some() || d.page_request.is_some())
        {
            return;
        }
        if destination == Some(step.get_untracked()) {
            return;
        }
        if let Some(next) = destination.filter(|next| *next > step.get_untracked()) {
            if loading.get_untracked() {
                return;
            }
            validation_time.set(ruphish_domain::datetime::now().as_second());
            // A jump must validate every preceding step, including skipped sections.
            if !validation.check_report(&untrack(|| readiness(next.saturating_sub(1)))) {
                return;
            }
            if next == 3 && !review_ready.get_untracked() {
                return;
            }
        }
        busy.set(true);
        message.clear();
        let snapshot = draft.get_untracked();
        let next = destination.unwrap_or(step.get_untracked());
        let first = persistence.revision.get_untracked().is_none();
        let navigate = save_navigate.clone();
        tasks.spawn(async move {
            match persistence
                .save(api, &token.get_value(), &snapshot, next)
                .await
            {
                Ok(_) => {
                    if destination.is_none() {
                        #[cfg(feature = "demo")]
                        api.notifications.show(DemoNotice::DraftSaved);
                        navigate(
                            &format!("/campaigns/drafts/{}", persistence.id.get_untracked()),
                            Default::default(),
                        );
                    } else if first && draft.with_untracked(|d| d.generation == snapshot.generation)
                    {
                        navigate(
                            &format!("/campaigns/drafts/{}/edit", persistence.id.get_untracked()),
                            Default::default(),
                        );
                    } else {
                        step.set(next);
                    }
                }
                Err(e) => message.error(e),
            }
            busy.set(false);
        });
    });
    let recovery_navigate = StoredValue::new(navigate.clone());
    let launch = move |_| {
        if draft.with_untracked(|d| d.launch.is_none()) {
            validation_time.set(ruphish_domain::datetime::now().as_second());
            if !validation.check() {
                return;
            }
        }
        if busy.get_untracked() {
            return;
        }
        let key = match random_key() {
            Ok(v) => v,
            Err(_) => {
                message.error(
                    leptos_i18n::t_string!(i18n, ui.cannot_generate_a_secure_launch_key).to_owned(),
                );
                return;
            }
        };
        let Some((key, campaign)) = draft.try_update(|d| d.launch(key)).flatten() else {
            return;
        };
        busy.set(true);
        let validation_ticket = validation.ticket();
        let navigate = navigate.clone();
        tasks.spawn(async move {
            let snapshot = draft.get_untracked();
            if (snapshot.generation != persistence.saved_generation.get_untracked()
                || persistence.revision.get_untracked().is_none())
                && let Err(e) = persistence
                    .save(api, &token.get_value(), &snapshot, step.get_untracked())
                    .await
            {
                draft.update(Draft::rejected);
                message.error(e);
                busy.set(false);
                return;
            }
            let Some(revision) = persistence.revision.get_untracked() else {
                draft.update(Draft::rejected);
                message.error(api.invalid_read());
                busy.set(false);
                return;
            };
            let request = json!(LaunchDraft { revision, campaign });
            let path = format!(
                "/api/campaign-drafts/{}/launch",
                persistence.id.get_untracked()
            );
            match api.launch(&path, &token.get_value(), &key, &request).await {
                Ok(id) => {
                    queries.launched(&persistence.id.get_untracked(), &id.to_string());
                    draft.update(|d| {
                        d.generation = persistence.saved_generation.get_untracked();
                        d.launch = None;
                    });
                    navigate(&format!("/campaigns/{id}/delivery"), Default::default());
                }
                Err(e) => {
                    if e.needs_write_recovery() {
                        persistence.write_error.set(Some(e.clone()));
                    }
                    if (400..500).contains(&e.status) {
                        draft.update(Draft::rejected);
                        retry_review.update(|generation| *generation += 1);
                        validation.server(validation_ticket, &e);
                    }
                    message.error(e.message);
                }
            }
            busy.set(false);
        });
    };
    let form = Form {
        api,
        draft,
        choices,
        current,
        validation,
        message,
        tasks,
    };
    let not_at = move |index: usize| Signal::derive(move || step.get() != index);
    view! {
        <ManagementPage>
            <BackLink href="/campaigns">{tr!(ui.back_to_campaigns)}</BackLink>
            <PageHeader title=Signal::derive(move || {
                if step.get() == 3 {
                    let name = draft.with(|d| d.value.name.clone());
                    if name.is_empty() {
                        leptos_i18n::t_string!(i18n, ui.untitled_campaign).to_string()
                    } else {
                        name
                    }
                } else if persistence.revision.get().is_some() {
                    leptos_i18n::t_string!(i18n,ui.edit_campaign_draft).to_string()
                } else {
                    leptos_i18n::t_string!(i18n,ui.create_campaign).to_string()
                }
            })>
                <RefreshButton
                    fetching=Signal::derive(move || {
                        resource_read.fetching.get() || draft.with(|d| d.page_request.is_some())
                    })
                    on_refresh=resource_read.refresh
                    label=trs!(ui.refresh_resources)
                    disabled=Signal::derive(move || {
                        busy.get() || loading.get() || draft.with(|d| d.launch.is_some())
                    })
                />
            </PageHeader>
            <WriteRecovery
                actions_only=true
                error=persistence.write_error
                saved_href=Signal::derive(move || {
                    format!("/campaigns/drafts/{}", persistence.id.get())
                })
                busy=busy
                on_reload=Callback::new(move |_| {
                    if busy.get_untracked() {
                        return;
                    }
                    busy.set(true);
                    tasks
                        .spawn(async move {
                            match CampaignQueries::read_draft(api, &persistence.id.get_untracked())
                                .await
                            {
                                Ok(saved) => {
                                    let generation = draft
                                        .with_untracked(|d| d.generation.wrapping_add(1));
                                    let campaign = saved.campaign_id;
                                    let reopened = Draft {
                                        value: saved.configuration.clone().into(),
                                        generation,
                                        ..Default::default()
                                    };
                                    let reached = saved_step(&saved);
                                    if let Err(error) = persistence.accept(api, saved, generation) {
                                        persistence.write_error.set(Some(error.clone()));
                                        message.error(error.message);
                                        busy.set(false);
                                        return;
                                    }
                                    if let Some(id) = campaign {
                                        draft
                                            .update(|d| {
                                                d.launch = None;
                                                d.generation = persistence.saved_generation.get_untracked();
                                            });
                                        recovery_navigate
                                            .get_value()(
                                            &format!("/campaigns/{id}/delivery"),
                                            Default::default(),
                                        );
                                        busy.set(false);
                                        return;
                                    }
                                    draft.set(reopened);
                                    step.set(reached);
                                    message.clear();
                                }
                                Err(error) => {
                                    persistence.write_error.set(Some(error.clone()));
                                    message.error(error.message);
                                }
                            }
                            busy.set(false);
                        });
                })
            />
            <QueryBoundary
                fetching=loading
                has_data=resources_known
                error=resource_read.error
                noun=trs!(ui.resources)
                refresh=resource_read.refresh
            >
                <StepNavigation
                    label=trs!(ui.campaign_steps)
                    labels=vec![
                        trs!(ui.audience),
                        trs!(ui.content_and_destination),
                        trs!(ui.schedule),
                        trs!(ui.review_and_launch),
                    ]
                    current=step
                    disabled=Signal::derive(move || {
                        busy.get() || loading.get()
                            || draft.with(|d| d.launch.is_some() || d.page_request.is_some())
                    })
                    disabled_steps=Signal::derive(move || {
                        if review_ready.get() { vec![] } else { vec![3] }
                    })
                    on_select=Callback::new(move |index| save.run(Some(index)))
                />
                <FormFields
                    class="resource-read-panel detail-card"
                    disabled=Signal::derive(move || {
                        busy.get() || loading.get() || draft.with(|d| d.launch.is_some())
                    })
                >
                    {message.view()}
                    <WriteRecoveryNotice error=persistence.write_error />
                    <ValidationSummary form=validation />
                    <Show when=move || {
                        current.get() && choices.with(|c| draft.with(|d| c.missing(&d.value)))
                    }>
                        <p class="form-message error">{tr!(ui.missing_draft_resource)}</p>
                    </Show>
                    <DetailSection title=trs!(ui.status)>
                        <DetailGrid>
                            <DetailField label=trs!(ui.draft)>
                                <span role="status">
                                    {move || {
                                        if persistence.saving.get() {
                                            leptos_i18n::t_string!(i18n,ui.draft_saving).to_string()
                                        } else if draft
                                            .with(|d| {
                                                d.generation != persistence.saved_generation.get()
                                            }) || persistence.revision.get().is_none()
                                        {
                                            leptos_i18n::t_string!(i18n,ui.draft_unsaved).to_string()
                                        } else {
                                            format!(
                                                "{}: {}",
                                                leptos_i18n::t_string!(i18n,ui.draft_saved),
                                                instant(&persistence.modified.get().into()),
                                            )
                                        }
                                    }}
                                </span>
                            </DetailField>
                        </DetailGrid>
                    </DetailSection>
                    <Audience form=form hidden=not_at(0) />
                    <Content form=form hidden=not_at(1) />
                    <Schedule form=form hidden=not_at(2) />
                    <Review
                        form=form
                        hidden=not_at(3)
                        persistence=persistence
                        recipient=recipient
                    />
                </FormFields>
                <FormFooter>
                    <Show when=move || step.get() == 3 && draft.with(|d| d.review_error.is_some())>
                        <ActionButton
                            kind="button"
                            on_click=move |_| retry_review.update(|n| *n += 1)
                        >
                            {tr!(ui.retry_validation)}
                        </ActionButton>
                    </Show>
                    <Show when=move || step.get() == 3>
                        <ActionButton
                            disabled=Signal::derive(move || {
                                busy.get() || recipient.get().is_empty()
                                    || draft
                                        .with(|d| d.review.is_none() || d.review_request.is_some())
                            })
                            on_click=send_test
                        >
                            {tr!(ui.send_test_email)}
                        </ActionButton>
                    </Show>
                    <ActionLink href="/campaigns" style=ButtonStyle::Ghost>
                        {tr!(ui.cancel)}
                    </ActionLink>
                    <ActionButton
                        disabled=Signal::derive(move || {
                            busy.get() || step.get() == 0
                                || draft.with(|d| d.launch.is_some() || d.page_request.is_some())
                        })
                        on_click=move |_| save.run(Some(step.get_untracked().saturating_sub(1)))
                    >
                        {tr!(ui.back)}
                    </ActionButton>
                    <ActionButton
                        disabled=Signal::derive(move || {
                            busy.get()
                                || draft.with(|d| d.launch.is_some() || d.page_request.is_some())
                        })
                        on_click=move |_| save.run(None)
                    >
                        {move || {
                            if persistence.revision.get().is_some() {
                                leptos_i18n::t_string!(i18n,ui.save_changes)
                            } else {
                                leptos_i18n::t_string!(i18n,ui.save_as_draft)
                            }
                        }}
                    </ActionButton>
                    <ActionButton
                        style=ButtonStyle::Primary
                        hidden=Signal::derive(move || step.get() == 3)
                        disabled=Signal::derive(move || {
                            busy.get() || loading.get() || draft.with(|d| d.page_request.is_some())
                        })
                        on_click=move |_| save.run(Some((step.get_untracked() + 1).min(3)))
                    >
                        {tr!(ui.continue_action)}
                    </ActionButton>
                    <ActionButton
                        style=ButtonStyle::Primary
                        hidden=Signal::derive(move || step.get() != 3)
                        disabled=Signal::derive(move || {
                            busy.get() || loading.get()
                                || draft.with(|d| d.review.is_none() || d.review_request.is_some())
                        })
                        on_click=launch
                    >
                        {move || {
                            if draft.with(|d| d.launch.is_some()) {
                                leptos_i18n::t_string!(i18n, ui.retry_same_launch)
                            } else {
                                #[cfg(feature = "demo")]
                                { leptos_i18n::t_string!(i18n, demo.simulate_launch) }
                                #[cfg(not(feature = "demo"))]
                                {
                                    if draft.with(|d| d.value.launch_local.is_some()) {
                                        leptos_i18n::t_string!(i18n,ui.schedule_campaign)
                                    } else {
                                        leptos_i18n::t_string!(i18n, ui.launch_campaign)
                                    }
                                }
                            }
                        }}
                    </ActionButton>
                </FormFooter>
            </QueryBoundary>
        </ManagementPage>
    }.into_any()
}
