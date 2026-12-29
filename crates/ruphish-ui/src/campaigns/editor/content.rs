//! The content step: what is sent, where its link leads and what follows a submission.
use super::Form;
use crate::campaigns::choices::{Choices, name};
use crate::campaigns::draft_state::Draft;
use crate::resources::inventory::SummaryRow;
use crate::shared::components::*;
use crate::tr;
use crate::trs;
use leptos::prelude::*;
use ruphish_domain::campaign::draft::{Reference, Selections};

fn options(rows: Vec<SummaryRow>) -> impl IntoView {
    rows.into_iter()
        .map(|row| view! { <option value=row.id.to_string()>{row.name}</option> })
        .collect_view()
}
/// One resource chosen by reference; zero while none is chosen.
fn selector(
    form: Form,
    field: &'static str,
    label: Signal<String>,
    rows: fn(Choices) -> Vec<SummaryRow>,
    chosen: fn(&mut Selections) -> &mut Reference,
) -> impl IntoView {
    let draft = form.draft;
    view! {
        <Select
            validation_field=field
            label=label
            value=Signal::derive(move || {
                chosen(&mut draft.with(|d| d.value.selection.clone())).id.to_string()
            })
            on_change=Callback::new(move |value: String| {
                let id = value.parse().unwrap_or(0);
                draft.update(|d| d.edit(|v| *chosen(&mut v.selection) = Reference { id }));
            })
        >
            <option value="0">{tr!(ui.choose_a_resource)}</option>
            {move || options(rows(form.choices.get()))}
        </Select>
    }
}
fn domain_selector(form: Form) -> impl IntoView {
    let draft = form.draft;
    let url = Memo::new(move |_| draft.with(|d| d.value.url.clone()));
    let selected = move || {
        url.with(|url| ruphish_domain::domains::origin(url, true))
            .map(|origin| origin.value)
            .unwrap_or_default()
    };
    let path = move || {
        let value = url.get();
        // Preserve authored Go expressions and escaping; URL::path() percent-encodes
        // template delimiters and must not become the editor's source of truth.
        let suffix = value
            .strip_prefix("https://")
            .or_else(|| value.strip_prefix("http://"))
            .map(|rest| rest.find(['/', '?']).map(|at| &rest[at..]).unwrap_or(""))
            .unwrap_or(value.as_str());
        if suffix.starts_with('/') {
            suffix.to_owned()
        } else {
            format!("/{suffix}")
        }
    };
    let enter = move |url: String| draft.update(|d| d.edit(|v| v.url = url));
    view! {
        <div>
            <Select
                validation_field="url"
                label=trs!(ui.campaign_origin)
                value=Signal::derive(selected)
                on_change=Callback::new(move |origin: String| enter(format!("{origin}{}", path())))
            >
                <option value="">{tr!(ui.choose_campaign_origin)}</option>
                {move || {
                    form.choices
                        .get()
                        .domains
                        .into_iter()
                        .map(|domain| {
                            view! {
                                <option value=domain
                                    .origin>
                                    {format!("{} ({})", domain.name, domain.hostname)}
                                </option>
                            }
                        })
                        .collect_view()
                }}
            </Select>
            <Field label=trs!(ui.landing_path_optional)>
                <TextInput
                    value=path
                    on_input=move |e| {
                        let path = event_target_value(&e);
                        let origin = selected();
                        let path = if path.starts_with('/') { path } else { format!("/{path}") };
                        enter(format!("{origin}{path}"));
                    }
                />
            </Field>
            <p>{move || url.get()}</p>
        </div>
    }
}
/// Take over the redirect of a newly selected landing page.
fn load_page_defaults(form: Form, id: i64) {
    let i18n = crate::localization::use_i18n();
    let Form {
        api,
        draft,
        message,
        ..
    } = form;
    message.clear();
    let Some(request) = draft.try_update(|d| d.select_page(id)).flatten() else {
        return;
    };
    form.tasks.spawn(async move {
        let result = crate::resources::queries::ResourceQueries::read_detail(
            api,
            crate::resources::pages::Family::Pages,
            &id.to_string(),
        )
        .await
        .and_then(|(resource, _)| match resource.content {
            ruphish_contracts::resources::details::Content::Page(page) => {
                Ok((resource.metadata.id, page.redirect_url))
            }
            _ => Err(api.invalid_read_err()),
        })
        .map_err(|e| e.message);
        let accepted = draft
            .try_update(|d| {
                d.page_loaded(
                    request,
                    result
                        .as_ref()
                        .ok()
                        .map(|(id, redirect)| (*id, redirect.as_str())),
                )
            })
            .unwrap_or(false);
        if accepted && !draft.with(Draft::policy_ready) {
            message.error(match result {
                Err(e) => {
                    leptos_i18n::t_string!(
                        i18n,
                        messages
                            .cannot_load_landing_page_defaults_arg0_retry_or_select_another_page,
                        arg0 = (e).to_string()
                    )
                }
                Ok(_) => leptos_i18n::t_string!(
                    i18n,
                    ui.landing_page_defaults_are_incomplete_retry_or_select_another_page
                )
                .into(),
            });
        }
    });
}
fn page_selector(form: Form) -> impl IntoView {
    let draft = form.draft;
    view! {
        <Select
            validation_field="selection.page.id"
            label=trs!(ui.landing_page)
            value=Signal::derive(move || draft.with(|d| d.value.selection.page.id.to_string()))
            on_change=Callback::new(move |value: String| {
                load_page_defaults(form, value.parse().unwrap_or(0))
            })
        >
            <option value="0">{tr!(ui.choose_a_resource)}</option>
            {move || options(form.choices.get().pages)}
        </Select>
    }
}
fn learning_page_selector(form: Form) -> impl IntoView {
    let draft = form.draft;
    let selected = Signal::derive(move || draft.with(Draft::learning_page).unwrap_or(0));
    view! {
        <Select
            label=trs!(ui.learning_page)
            validation_field="policy.learning_page_id"
            value=Signal::derive(move || selected.get().to_string())
            on_change=Callback::new(move |value: String| {
                draft.update(|d| d.set_learning_page(Some(value.parse().unwrap_or(0))))
            })
        >
            <option value="0">{tr!(ui.select_learning_page)}</option>
            {move || {
                let selected = selected.get();
                (selected > 0 && name(&form.choices.get().learning_pages, selected).is_none())
                    .then(|| {
                        view! {
                            <option value=selected.to_string() disabled=true>
                                {tr!(ui.unavailable)}
                            </option>
                        }
                    })
            }}
            {move || options(form.choices.get().learning_pages)}
        </Select>
        <a href="/learning-pages/new" target="_blank" rel="noopener">
            {tr!(ui.create_learning_page)}
        </a>
    }
}
/// Open tracking and what people see after submitting the landing page.
fn policy(form: Form) -> impl IntoView {
    let draft = form.draft;
    let learning = Memo::new(move |_| draft.with(|d| d.learning_page().is_some()));
    view! {
        <section class="resource-section">
            <Checkbox
                label=trs!(ui.track_email_opens)
                checked=Signal::derive(move || draft.with(Draft::track_opens))
                on_toggle=Callback::new(move |checked| draft.update(|d| d.set_track_opens(checked)))
            />
            <p class="resource-usage">{tr!(ui.track_email_opens_help)}</p>
            <h2>{tr!(ui.redirect_after_submission_optional)}</h2>
            <p>{tr!(ui.campaign_redirect_defaults)}</p>
            <Show when=move || draft.with(|d| d.page_request.is_none() && !d.policy_ready())>
                <ActionButton
                    kind="button"
                    on_click=move |_| {
                        load_page_defaults(
                            form,
                            draft.with_untracked(|d| d.value.selection.page.id),
                        )
                    }
                >
                    {tr!(ui.retry_loading_defaults)}
                </ActionButton>
            </Show>
            <FormFields disabled=Signal::derive(move || !draft.with(Draft::policy_ready))>
                <Select
                    label=trs!(ui.redirect_destination)
                    validation_field="policy"
                    value=Signal::derive(move || {
                        if learning.get() { "learning" } else { "custom" }.to_owned()
                    })
                    on_change=Callback::new(move |value: String| {
                        draft.update(|d| d.set_learning_page((value == "learning").then_some(0)))
                    })
                >
                    <option value="custom">{tr!(ui.custom_redirect)}</option>
                    <option value="learning">{tr!(ui.learning_page)}</option>
                </Select>
                <Show when=move || learning.get()>{learning_page_selector(form)}</Show>
                <Show when=move || !learning.get()>
                    <Field label=trs!(ui.redirect_url_optional_leave_empty_for_no_redirect)>
                        <TextInput
                            validation_field="policy.redirect_url"
                            value=Signal::derive(move || {
                                draft.with(|d| d.redirect().unwrap_or_default().to_owned())
                            })
                            on_input=move |e| {
                                draft.update(|d| d.set_redirect(event_target_value(&e)))
                            }
                        />
                    </Field>
                </Show>
            </FormFields>
        </section>
    }
}

#[component]
pub(super) fn Content(form: Form, hidden: Signal<bool>) -> impl IntoView {
    let draft = form.draft;
    view! {
        <section class="detail-section" hidden=move || hidden.get()>
            <h2>{tr!(ui.content_and_destination)}</h2>
            <div class="resource-columns">
                {selector(
                    form,
                    "selection.template.id",
                    trs!(ui.email_template),
                    |choices| choices.templates,
                    |selection| &mut selection.template,
                )}
                <div>
                    {selector(
                        form,
                        "selection.smtp.id",
                        trs!(ui.sending_profile),
                        |choices| choices.profiles,
                        |selection| &mut selection.smtp,
                    )}
                    {crate::profile_diagnostics::campaign_readiness(
                        Signal::derive(move || draft.with(|d| d.value.selection.smtp.id)),
                    )}
                </div> {page_selector(form)} {domain_selector(form)}
            </div>
            <ul class="campaign-resource-links" aria-label=tr!(ui.create_resources_in_a_new_tab)>
                <li>
                    <a href="/templates/new" target="_blank" rel="noopener">
                        {tr!(ui.create_template)}
                    </a>
                </li>
                <li>
                    <a href="/pages/new" target="_blank" rel="noopener">
                        {tr!(ui.create_landing_page)}
                    </a>
                </li>
                <li>
                    <a href="/smtp/new" target="_blank" rel="noopener">
                        {tr!(ui.create_sending_profile)}
                    </a>
                </li>
                <li>
                    <a href="/domains" target="_blank" rel="noopener">
                        {tr!(ui.manage_and_verify_domains)}
                    </a>
                </li>
            </ul>
            <p class="resource-usage">
                {tr!(
                    ui.changes_to_saved_templates_or_sending_profiles_can_affect_scheduled_emails_and_r
                )}
            </p>
            {policy(form)}
        </section>
    }
}
