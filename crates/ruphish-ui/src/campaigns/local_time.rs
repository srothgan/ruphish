//! Entering one schedule time in a chosen time zone, before and after launch.
use crate::localization::use_i18n;
use crate::shared::components::*;
use crate::shared::datetime::{differs_in_zone, display, zone_choices};
use crate::trs;
use leptos::prelude::*;
use ruphish_domain::{campaign::draft::LocalTime, datetime};

/// The date, time and zone inputs of `field`. When the entered time reads differently on the
/// account's clock, the resulting instant is shown as well.
#[component]
pub(crate) fn LocalTimeFields(
    field: &'static str,
    #[prop(into)] value: Signal<Option<LocalTime>>,
    default_zone: StoredValue<String>,
    #[prop(into)] on_local: Callback<String>,
    #[prop(into)] on_zone: Callback<String>,
) -> impl IntoView {
    let i18n = use_i18n();
    let part = move |read: fn(LocalTime) -> String| {
        Signal::derive(move || value.get().map(read).unwrap_or_default())
    };
    // Offsets change with the season, so each zone shows the one at the entered time.
    let zones = Memo::new(move |_| {
        let entered = value.get();
        zone_choices(
            entered
                .and_then(|time| datetime::resolve_local(&time.local, &time.time_zone).ok())
                .unwrap_or_else(datetime::now),
        )
    });
    view! {
        <div class="resource-columns">
            <Field label=trs!(ui.local_date_and_time)>
                <TextInput
                    validation_field=format!("{field}.local")
                    input_type="datetime-local"
                    value=part(|time| time.local)
                    on_input=move |event| on_local.run(event_target_value(&event))
                />
            </Field>
            <SearchSelect
                id=field
                label=trs!(ui.time_zone)
                search_label=trs!(preferences.search_zones)
                validation_field=format!("{field}.time_zone")
                disabled=Signal::derive(move || value.with(Option::is_none))
                value=Signal::derive(move || {
                    value.get().map_or_else(|| default_zone.get_value(), |time| time.time_zone)
                })
                on_change=on_zone
                options=zones
            />
        </div>
        {move || {
            let entered = value.get()?;
            let instant = differs_in_zone(&entered.local, &entered.time_zone, &display::zone())?;
            let time = display::instant(&datetime::utc(instant).into());
            Some(
                view! {
                    <p>
                        {leptos_i18n::t_string!(i18n, completion.takes_effect, time = time)
                            .to_string()}
                    </p>
                },
            )
        }}
    }
}
