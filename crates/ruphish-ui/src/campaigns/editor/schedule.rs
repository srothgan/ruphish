//! The schedule step: launch, distribution end, working hours and completion.
use super::Form;
use crate::campaigns::completion;
use crate::campaigns::local_time::LocalTimeFields;
use crate::campaigns::working_hours::view as working_hours;
use crate::shared::components::*;
use crate::shared::datetime::display::zone_name;
use crate::tr;
use crate::trs;
use leptos::prelude::*;
use ruphish_domain::campaign::draft::{Configuration, LocalTime};

/// One time of the draft's schedule under its field name.
#[derive(Clone, Copy)]
struct Entry {
    field: &'static str,
    /// Whether an emptied time means that there is none.
    optional: bool,
    time: fn(&Configuration) -> &Option<LocalTime>,
    time_mut: fn(&mut Configuration) -> &mut Option<LocalTime>,
}
const LAUNCH: Entry = Entry {
    field: "launch_local",
    optional: false,
    time: |v| &v.launch_local,
    time_mut: |v| &mut v.launch_local,
};
const SEND_BY: Entry = Entry {
    field: "send_by_local",
    optional: true,
    time: |v| &v.send_by_local,
    time_mut: |v| &mut v.send_by_local,
};
const COMPLETE_BY: Entry = Entry {
    field: completion::FIELD,
    optional: true,
    time: |v| &v.complete_by_local,
    time_mut: |v| &mut v.complete_by_local,
};

fn entry(
    form: Form,
    entry: Entry,
    label: Signal<String>,
    help: Signal<String>,
    zone: StoredValue<String>,
) -> impl IntoView {
    let draft = form.draft;
    let value = Memo::new(move |_| draft.with(|d| (entry.time)(&d.value).clone()));
    view! {
        <section class="resource-section">
            <h2>{move || label.get()}</h2>
            <p>{move || help.get()}</p>
            <LocalTimeFields
                field=entry.field
                value=value
                default_zone=zone
                on_local=move |local: String| {
                    draft
                        .update(|d| {
                            d.edit(|v| {
                                let time = (entry.time_mut)(v);
                                if local.is_empty() && entry.optional {
                                    *time = None;
                                } else {
                                    time
                                        .get_or_insert_with(|| LocalTime {
                                            time_zone: zone.get_value(),
                                            ..Default::default()
                                        })
                                        .local = local;
                                }
                            })
                        });
                }
                on_zone=move |selected: String| {
                    draft
                        .update(|d| {
                            d.edit(|v| {
                                if let Some(time) = (entry.time_mut)(v) {
                                    time.time_zone = selected;
                                }
                            })
                        })
                }
            />
        </section>
    }
}

#[component]
pub(super) fn Schedule(form: Form, hidden: Signal<bool>) -> impl IntoView {
    let draft = form.draft;
    let zone = StoredValue::new(zone_name());
    let scheduled = Memo::new(move |_| draft.with(|d| d.value.launch_local.is_some()));
    view! {
        <section hidden=move || hidden.get()>
            <Select
                label=trs!(validation.delivery_mode)
                value=Signal::derive(move || {
                    if scheduled.get() { "scheduled" } else { "immediate" }.to_owned()
                })
                on_change=Callback::new(move |mode: String| {
                    form.validation.edited("launch_local");
                    let launch = (mode == "scheduled")
                        .then(|| LocalTime {
                            time_zone: zone.get_value(),
                            ..Default::default()
                        });
                    draft.update(|d| d.edit(|v| v.launch_local = launch));
                })
            >
                <option value="immediate">{tr!(validation.immediate)}</option>
                <option value="scheduled">{tr!(validation.scheduled)}</option>
            </Select>
            <Show when=move || {
                scheduled.get()
            }>
                {entry(form, LAUNCH, trs!(ui.launch_time), trs!(validation.scheduled_help), zone)}
            </Show>
            {entry(
                form,
                SEND_BY,
                trs!(ui.initial_distribution_end_optional),
                trs!(
                    ui.leave_blank_for_no_explicit_time_daylight_saving_changes_are_handled_automatical
                ),
                zone,
            )}
            <p>
                {tr!(
                    ui.with_no_launch_time_delivery_starts_after_launch_the_distribution_end_spaces_ini
                )}
            </p>
            {working_hours::editor(draft, form.validation)}
            {entry(form, COMPLETE_BY, trs!(completion.optional), trs!(completion.help), zone)}
        </section>
    }
}
