//! The review step: what the server confirmed for this draft, and a test email.
use super::Form;
use crate::campaigns::choices::name;
use crate::campaigns::draft_state::Draft;
use crate::campaigns::drafts::Persistence;
use crate::campaigns::pages::pseudonymize_state;
use crate::campaigns::working_hours::view::WorkingHoursDetails;
use crate::shared::components::*;
use crate::shared::datetime::display::instant;
use crate::tr;
use crate::trs;
use leptos::prelude::*;
use ruphish_contracts::campaign::workflow;
use serde_json::json;

/// The validated audience, content and schedule with a rendered sample.
fn confirmed(form: Form, r: workflow::Review) -> impl IntoView {
    let i18n = crate::localization::use_i18n();
    view! {
        <div>
            {crate::resources::pages::page_warnings(Signal::derive(move || r.warnings.clone()))}
            <DetailSection title=trs!(ui.audience)>
                <DetailGrid>
                    <DetailField label=trs!(ui.recipients)>{r.total}</DetailField>
                    <DetailField label=trs!(
                        ui.duplicate_recipients
                    )>{r.duplicate_count}</DetailField>
                    <DetailField label=trs!(ui.recipient_conflicts)>{r.conflict_count}</DetailField>
                    <DetailField label=trs!(
                        ui.pseudonymize_results
                    )>{pseudonymize_state(r.reporting_mode)}</DetailField>
                </DetailGrid>
                {(r.conflict_count > 0)
                    .then(|| {
                        view! {
                            <details>
                                <summary>
                                    {leptos_i18n::t!(
                                        i18n, messages.arg0_conflicting_duplicate_entries_first_group_wins, arg0 = (r.conflict_count).to_string()
                                    )}
                                </summary>
                                <p>
                                    {tr!(
                                        ui.showing_up_to_100_conflicts_review_the_retained_and_discarded_recipient_attribut
                                    )}
                                </p>
                                <ul>
                                    {r
                                        .conflicts
                                        .into_iter()
                                        .map(|c| {
                                            view! {
                                                <li>
                                                    {leptos_i18n::t_string!(
                                                        i18n, messages.email_retained_kept_discarded_discarded, email = c.email, kept = json!(c.kept).to_string(), discarded = json!(c.discarded).to_string()
                                                    )}
                                                </li>
                                            }
                                        })
                                        .collect_view()}
                                </ul>
                            </details>
                        }
                    })}
            </DetailSection><DetailSection title=trs!(ui.details)>
                <dl class="resource-facts">
                    {[
                        (trs!(ui.email_template), "templates", r.selection.template),
                        (trs!(ui.landing_page), "pages", r.selection.page),
                        (trs!(ui.sending_profile), "smtp", r.selection.smtp),
                    ]
                        .into_iter()
                        .map(|(label, route, selected)| {
                            view! {
                                <DetailField label=label>
                                    <a
                                        target="_blank"
                                        rel="noopener"
                                        href=format!("/{route}/{}", selected.id)
                                    >
                                        {selected.name}
                                    </a>
                                </DetailField>
                            }
                        })
                        .collect_view()}
                    <DetailField label=trs!(
                        ui.recipient_groups
                    )>
                        {r
                            .selection
                            .groups
                            .into_iter()
                            .map(|g| g.name)
                            .collect::<Vec<_>>()
                            .join(", ")}
                    </DetailField>
                    <DetailText
                        label=trs!(ui.public_url)
                        value=Signal::derive(move || { form.draft.with(|d| d.value.url.clone()) })
                    />
                </dl>
            </DetailSection><DetailSection title=trs!(ui.schedule)>
                <dl class="resource-facts">
                    <div>
                        <dt>{tr!(ui.launch)}</dt>
                        <dd class="data-value">{instant(&json!(r.launch_date))}</dd>
                    </div>
                    <div>
                        <dt>{tr!(ui.distribution_end)}</dt>
                        <dd class="data-value">{instant(&json!(r.send_by_date))}</dd>
                    </div>
                    {r
                        .first_eligible_date
                        .map(|first| {
                            view! {
                                <DetailField label=trs!(
                                    working_hours.first_eligible
                                )>{move || instant(&json!(first))}</DetailField>
                            }
                        })}
                    <WorkingHoursDetails hours=Signal::stored(r.working_hours.clone()) />
                    <DetailText
                        label=trs!(completion.title)
                        value=Signal::derive(move || {
                            r.complete_by_date
                                .map(|deadline| instant(&json!(deadline)))
                                .unwrap_or_default()
                        })
                        fallback=trs!(completion.none)
                    />
                </dl>
                {r.working_hours.is_some().then(|| view! { <p>{tr!(working_hours.help)}</p> })}
            </DetailSection> <DetailSection title=trs!(ui.submission_tracking)>
                <dl class="resource-facts">
                    <div>
                        <dt>{tr!(ui.submission_tracking)}</dt>
                        <dd>{tr!(ui.yes)}</dd>
                    </div>
                    <div>
                        <dt>{tr!(ui.password_presence_only)}</dt>
                        <dd>{tr!(ui.yes)}</dd>
                    </div>
                    <div>
                        <dt>{tr!(ui.track_email_opens)}</dt>
                        <dd>
                            {if r.policy.track_opens {
                                tr!(ui.enabled).into_any()
                            } else {
                                tr!(ui.not_tracked).into_any()
                            }}
                        </dd>
                    </div>
                    <div>
                        <dt>{tr!(ui.redirect)}</dt>
                        <dd>
                            {match r.policy.learning_page_id {
                                Some(id) => {
                                    view! {
                                        <a href=format!(
                                            "/learning-pages/{id}",
                                        )>
                                            {name(&form.choices.get().learning_pages, id)
                                                .map(str::to_owned)
                                                .unwrap_or_else(|| {
                                                    leptos_i18n::t_string!(i18n, ui.unavailable).to_owned()
                                                })}
                                        </a>
                                    }
                                        .into_any()
                                }
                                None => r.policy.redirect_url.into_any(),
                            }}
                        </dd>
                    </div>
                </dl>
            </DetailSection><section class="detail-section">
                <h2>{tr!(ui.rendered_sample)}</h2>
                <p>
                    {move || {
                        #[cfg(feature = "demo")]
                        { leptos_i18n::t_string!(i18n, demo.email_preview_help) }
                        #[cfg(not(feature = "demo"))]
                        {
                            leptos_i18n::t_string!(
                                i18n, ui.uses_the_first_recipient_s_details_test_emails_use_sample_recipient_preview_link
                            )
                        }
                    }}
                </p>
                <dl class="resource-facts">
                    <div>
                        <dt>{tr!(ui.visible_from)}</dt>
                        <dd>{r.preview.visible_sender}</dd>
                    </div>
                    <div>
                        <dt>{tr!(ui.transport_sender)}</dt>
                        <dd>{r.preview.transport_sender}</dd>
                    </div>
                    <div>
                        <dt>{tr!(ui.subject)}</dt>
                        <dd>{r.preview.subject}</dd>
                    </div>
                </dl>
                <iframe
                    class="saved-content-preview"
                    title=trs!(ui.rendered_email_sample)
                    sandbox=""
                    referrerpolicy="no-referrer"
                    srcdoc=crate::preview_document(&r.preview.html)
                ></iframe>
                <details>
                    <summary>{tr!(ui.plain_text)}</summary>
                    <pre>{r.preview.text}</pre>
                </details>

            </section>
            {(!r.mailer_enabled)
                .then(|| {
                    view! {
                        <p class="form-message error">
                            {move || {
                                #[cfg(feature = "demo")]
                                { leptos_i18n::t_string!(i18n, demo.launch_notice) }
                                #[cfg(not(feature = "demo"))]
                                {
                                    leptos_i18n::t_string!(
                                        i18n, ui.the_mailer_is_disabled_this_campaign_will_remain_queued_until_an_enabled_admin_p
                                    )
                                }
                            }}
                        </p>
                    }
                })}
        </div>
    }
}

#[component]
pub(super) fn Review(
    form: Form,
    hidden: Signal<bool>,
    persistence: Persistence,
    recipient: RwSignal<String>,
) -> impl IntoView {
    let draft = form.draft;
    view! {
        <section
            class="detail-section"
            hidden=move || hidden.get()
            aria-busy=move || draft.with(|d| d.review_request.is_some()).to_string()
        >
            <h2>{tr!(ui.review)}</h2>
            <p>{tr!(ui.check_the_validated_audience_content_and_schedule_before_launching)}</p>
            <Show when=move || draft.with(|d| d.review_request.is_some())>
                <p role="status">{tr!(ui.validating_campaign_and_preparing_preview)}</p>
            </Show>
            <Show when=move || form.current.get() && !draft.with(Draft::policy_ready)>
                <p role="status">
                    {tr!(
                        ui.landing_page_defaults_must_finish_loading_before_review_if_loading_failed_return
                    )}
                </p>
            </Show>
            {move || {
                draft
                    .with(|d| d.review_error.clone())
                    .map(|error| {
                        view! {
                            <div class="form-message error" role="alert">
                                <p>{error}</p>
                                <p>
                                    {tr!(
                                        ui.go_back_to_correct_the_campaign_or_retry_if_the_request_failed
                                    )}
                                </p>

                            </div>
                        }
                    })
            }}
            {move || draft.with(|d| d.review.clone()).map(|review| confirmed(form, review))}
            <Show when=move || persistence.revision.get().is_some()>
                <AttributionInfo value=persistence.attribution />
            </Show>
            <Show when=move || draft.with(|d| d.review.is_some())>
                <DetailSection title=trs!(ui.send_a_test_email)>
                    <Field label=trs!(ui.test_recipient_email)>
                        <TextInput
                            input_type="email"
                            value=Signal::derive(move || recipient.get())
                            on_input=move |e| recipient.set(event_target_value(&e))
                        />
                    </Field>
                </DetailSection>
            </Show>
        </section>
    }
}
