//! Entering working hours and showing them the same way before and after launch.
use super::{reopens, set_day, starting_values};
use crate::campaigns::draft_state::Draft;
use crate::localization::{Locale, use_i18n};
use crate::shared::components::*;
use crate::shared::datetime::display;
use crate::tr;
use crate::trs;
use leptos::prelude::*;
use leptos_i18n::{I18nContext, t_string};
use ruphish_contracts::campaign::reads::Delivery;
use ruphish_domain::{
    campaign::working_hours::{Day, Definition},
    datetime,
};
use std::sync::Arc;

fn day_label(i18n: I18nContext<Locale>, day: Day) -> &'static str {
    match day {
        Day::Monday => t_string!(i18n, working_hours.monday),
        Day::Tuesday => t_string!(i18n, working_hours.tuesday),
        Day::Wednesday => t_string!(i18n, working_hours.wednesday),
        Day::Thursday => t_string!(i18n, working_hours.thursday),
        Day::Friday => t_string!(i18n, working_hours.friday),
        Day::Saturday => t_string!(i18n, working_hours.saturday),
        Day::Sunday => t_string!(i18n, working_hours.sunday),
    }
}

/// The schedule step's setting. The draft alone holds what is entered.
pub(crate) fn editor(draft: RwSignal<Draft>, validation: FormValidation) -> impl IntoView {
    let hours = Memo::new(move |_| draft.with(Draft::working_hours));
    let enabled = Memo::new(move |_| hours.with(Option::is_some));
    view! {
        <section class="resource-section">
            <h2>{tr!(working_hours.title)}</h2>
            <Checkbox
                switch=true
                label=trs!(working_hours.limit)
                checked=enabled
                on_toggle=Callback::new(move |on: bool| {
                    validation.edited("working_hours");
                    draft
                        .update(|d| {
                            d.set_working_hours(on.then(|| starting_values(display::zone_name())))
                        })
                })
            />
            <p>{tr!(working_hours.help)}</p>
            <Show when=move || enabled.get()>{fields(draft, hours)}</Show>
        </section>
    }
}

fn fields(draft: RwSignal<Draft>, hours: Memo<Option<Definition>>) -> impl IntoView {
    let i18n = use_i18n();
    let entered = move |read: fn(&Definition) -> &String| {
        Signal::derive(move || {
            hours.with(|hours| hours.as_ref().map(|h| read(h).clone()).unwrap_or_default())
        })
    };
    let edit = move |update: Box<dyn FnOnce(&mut Definition)>| {
        draft.update(|d| d.edit_working_hours(update));
    };
    let zones = StoredValue::new(crate::shared::datetime::zone_choices(datetime::now()));
    view! {
        <OptionGroup label=trs!(working_hours.days) validation_field="working_hours.weekdays">
            {Day::ALL
                .map(|day| {
                    view! {
                        <Checkbox
                            label=Signal::derive(move || day_label(i18n, day).to_owned())
                            checked=Signal::derive(move || {
                                hours
                                    .with(|hours| {
                                        hours.as_ref().is_some_and(|h| h.weekdays.contains(&day))
                                    })
                            })
                            on_toggle=Callback::new(move |selected| {
                                edit(Box::new(move |h| set_day(h, day, selected)))
                            })
                        />
                    }
                })
                .collect_view()}
        </OptionGroup>
        <div class="resource-columns">
            <TextField
                label=trs!(working_hours.opens)
                validation_field="working_hours.opens"
                input_type="time"
                value=entered(|h| &h.opens)
                on_input=move |time| edit(Box::new(move |h| h.opens = time))
            />
            <TextField
                label=trs!(working_hours.closes)
                validation_field="working_hours.closes"
                input_type="time"
                value=entered(|h| &h.closes)
                on_input=move |time| edit(Box::new(move |h| h.closes = time))
            />
        </div>
        <Show when=move || {
            hours
                .with(|hours| {
                    hours.as_ref().and_then(|h| h.policy().ok()).is_some_and(|p| p.ends_next_day())
                })
        }>
            <p>{tr!(working_hours.ends_next_day)}</p>
        </Show>
        <SearchSelect
            id="working-hours-zone"
            label=trs!(ui.time_zone)
            search_label=trs!(preferences.search_zones)
            validation_field="working_hours.time_zone"
            value=entered(|h| &h.time_zone)
            on_change=Callback::new(move |zone| edit(Box::new(move |h| h.time_zone = zone)))
            options=Signal::derive(move || zones.get_value())
        />
    }
}

fn window(i18n: I18nContext<Locale>, hours: &Definition) -> String {
    let time = |value: &str| {
        display::clock(value).unwrap_or_else(|| t_string!(i18n, ui.not_set).to_owned())
    };
    let range = format!("{} – {}", time(&hours.opens), time(&hours.closes));
    match hours.policy() {
        Ok(policy) if policy.ends_next_day() => {
            t_string!(i18n, working_hours.next_day, hours = range).to_string()
        }
        Ok(_) => range,
        Err(_) => t_string!(i18n, working_hours.unfinished, hours = range).to_string(),
    }
}

/// Fields for a schedule's detail list, for drafts, reviews and launched campaigns.
#[component]
pub(crate) fn WorkingHoursDetails(
    #[prop(into)] hours: Signal<Option<Definition>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let days = Signal::derive(move || {
        hours.with(|hours| {
            Day::ALL
                .into_iter()
                .filter(|day| hours.as_ref().is_some_and(|h| h.weekdays.contains(day)))
                .map(|day| day_label(i18n, day))
                .collect::<Vec<_>>()
                .join(", ")
        })
    });
    let zone = Signal::derive(move || {
        hours.with(|hours| {
            hours
                .as_ref()
                .map(|h| h.time_zone.clone())
                .unwrap_or_default()
        })
    });
    view! {
        <DetailText
            label=trs!(working_hours.title)
            value=Signal::derive(move || {
                hours.with(|hours| hours.as_ref().map(|h| window(i18n, h)).unwrap_or_default())
            })
            fallback=trs!(working_hours.any_time)
        />
        <Show when=move || hours.with(Option::is_some)>
            <DetailText label=trs!(working_hours.days) value=days />
            <DetailText label=trs!(ui.time_zone) value=zone />
        </Show>
    }
}

/// Explain why due emails are waiting. Every delivery poll re-evaluates the current time.
pub(crate) fn closed_notice(delivery: Signal<Option<Arc<Delivery>>>) -> impl IntoView {
    let i18n = use_i18n();
    move || {
        let opening = delivery.with(|page| {
            page.as_ref()
                .and_then(|page| reopens(page, datetime::now()))
        })?;
        let time = display::instant(&datetime::utc(opening).into());
        Some(view! {
            <p class="form-message">
                {t_string!(i18n, working_hours.closed, time = time).to_string()}
            </p>
        })
    }
}
