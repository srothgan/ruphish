//! The audience step: the campaign's name, its recipient groups and how results name people.
use super::Form;
use crate::campaigns::choices::name;
use crate::shared::components::*;
use crate::tr;
use crate::trs;
use leptos::prelude::*;
use ruphish_domain::{campaign::draft::Reference, reporting::Mode};

#[component]
pub(super) fn Audience(form: Form, hidden: Signal<bool>) -> impl IntoView {
    let i18n = crate::localization::use_i18n();
    let draft = form.draft;
    let choices = form.choices;
    let selected = Memo::new(move |_| draft.with(|d| d.value.selection.groups.clone()));
    // Groups keep the order in which they were chosen: the first one wins for a recipient in several.
    let choose = move |id: i64, chosen: bool| {
        form.validation.edited("selection.groups");
        draft.update(|d| {
            d.edit(|v| {
                let groups = &mut v.selection.groups;
                groups.retain(|group| group.id != id);
                if chosen {
                    groups.push(Reference { id });
                }
            })
        });
    };
    view! {
        <section class="detail-section" hidden=move || hidden.get()>
            <h2>{tr!(ui.audience)}</h2>
            <Field label=trs!(ui.campaign_name)>
                <TextInput
                    validation_field="name"
                    value=Signal::derive(move || draft.with(|d| d.value.name.clone()))
                    on_input=move |e| {
                        draft.update(|d| d.edit(|v| v.name = event_target_value(&e)))
                    }
                />
            </Field>
            <section class="resource-section">
                <ValidationAnchor field="selection.groups" />
                <p>
                    {tr!(
                        ui.choose_recipient_groups_overlaps_are_counted_once_by_exact_email_address_the_fir
                    )}
                </p>
                {move || {
                    choices
                        .get()
                        .groups
                        .into_iter()
                        .map(|group| {
                            let count = group.count.map(|n| n.to_string()).unwrap_or_default();
                            view! {
                                <Checkbox
                                    label=leptos_i18n::t_string!(
                                        i18n, messages.group_count, name = group.name, count = count
                                    )
                                    checked=Signal::derive(move || {
                                        selected.with(|all| all.iter().any(|g| g.id == group.id))
                                    })
                                    on_toggle=Callback::new(move |chosen| choose(group.id, chosen))
                                />
                            }
                        })
                        .collect_view()
                }}
                {move || {
                    if !form.current.get() {
                        return None;
                    }
                    let known = choices.get().groups;
                    Some(
                        selected
                            .get()
                            .into_iter()
                            .filter(|group| name(&known, group.id).is_none())
                            .map(|group| {
                                view! {
                                    <Checkbox
                                        label=leptos_i18n::t_string!(
                                            i18n,messages.unavailable_draft_group,id=group.id.to_string()
                                        )
                                        checked=true
                                        on_toggle=Callback::new(move |_: bool| {
                                            choose(group.id, false)
                                        })
                                    />
                                }
                            })
                            .collect_view(),
                    )
                }}
                <a href="/groups/new" target="_blank" rel="noopener">
                    {tr!(ui.create_a_group_in_a_new_tab)}
                </a>
            </section>
            <section class="resource-section">
                <Checkbox
                    switch=true
                    label=trs!(ui.pseudonymize_results)
                    checked=Signal::derive(move || {
                        draft.with(|d| d.value.reporting_mode == Mode::Pseudonymous)
                    })
                    on_toggle=Callback::new(move |checked| {
                        let mode = if checked { Mode::Pseudonymous } else { Mode::Identified };
                        draft.update(|d| d.edit(|v| v.reporting_mode = mode));
                    })
                />
                <p class="resource-usage">{tr!(ui.pseudonymize_results_help)}</p>
            </section>
        </section>
    }
}
