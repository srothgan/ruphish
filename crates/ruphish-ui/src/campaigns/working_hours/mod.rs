//! Working hours in campaign forms and reads. The domain owns every calendar rule.
use ruphish_contracts::campaign::reads::Delivery;
use ruphish_domain::{
    campaign::{
        DeliveryState,
        working_hours::{Day, Definition},
    },
    datetime::Timestamp,
};
use serde::Deserialize;
use serde_json::Value;

#[cfg(target_arch = "wasm32")]
pub(crate) mod view;

/// Hours held by a draft configuration, finished or not; none permits sending at any time.
pub fn entered(configuration: &Value) -> Option<Definition> {
    Option::deserialize(&configuration["working_hours"]).unwrap_or_default()
}

/// Editable starting values when working hours are switched on.
pub fn starting_values(time_zone: String) -> Definition {
    Definition {
        weekdays: vec![
            Day::Monday,
            Day::Tuesday,
            Day::Wednesday,
            Day::Thursday,
            Day::Friday,
        ],
        opens: "09:00".into(),
        closes: "17:00".into(),
        time_zone,
    }
}

/// Select or clear one weekday, keeping calendar order.
pub fn set_day(hours: &mut Definition, day: Day, selected: bool) {
    let chosen = |other: &Day| {
        if *other == day {
            selected
        } else {
            hours.weekdays.contains(other)
        }
    };
    hours.weekdays = Day::ALL.into_iter().filter(chosen).collect();
}

/// When a started campaign with waiting emails may send again; none while sending is open.
pub fn reopens(delivery: &Delivery, now: Timestamp) -> Option<Timestamp> {
    let campaign = &delivery.campaign;
    let launch = campaign.launch_date.clone().into();
    let started = matches!(crate::shared::datetime::instant(&launch), Ok(Some(at)) if at <= now);
    let waiting = [DeliveryState::Ready, DeliveryState::Retry]
        .iter()
        .any(|state| delivery.counts.get(state).is_some_and(|count| *count > 0));
    let hours = campaign.working_hours.as_ref()?.policy().ok()?;
    if !started || !waiting || hours.contains(now) {
        return None;
    }
    hours.next_eligible(now).ok()
}

/// The working-hours part of a simulated review, so the demo never evaluates a calendar itself.
#[cfg(feature = "demo")]
pub fn demo_review(hours: &str, launch: i64) -> Option<String> {
    let hours = serde_json::from_str::<Definition>(hours)
        .ok()?
        .policy()
        .ok()?;
    let launch = ruphish_domain::datetime::from_seconds(launch).ok()?;
    let first = hours.next_eligible(launch).ok()?;
    Some(
        serde_json::json!({
            "working_hours": Definition::from(&hours),
            "first_eligible_date": first.as_second(),
        })
        .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruphish_domain::datetime::parse;
    use serde_json::json;

    fn delivery(hours: Value, launch: &str, counts: Value) -> Delivery {
        serde_json::from_value(json!({
            "campaign":{"id":1,"name":"Training","reporting_mode":"identified","status":"In progress",
                "launch_date":launch,"send_by_date":null,"complete_by_date":null,"revision":1,"url":"https://example.test",
                "template":{"id":1,"name":"T"},"page":{"id":1,"name":"P"},"smtp":{"id":1,"name":"S"},
                "subject":null,"profile_sender":null,"template_sender":null,"total":3,"policy":null,
                "working_hours":hours,"domain_id":null,"domain_block":null,
                "created_at":null,"created_by":null,"edited_by":null,"edited_at":null},
            "counts":counts,"items":[],"next_after":null,"policy":null,"mailer_enabled":true
        }))
        .unwrap()
    }
    fn reopening(delivery: &Delivery, now: &str) -> Option<Timestamp> {
        reopens(delivery, parse(now).unwrap())
    }

    #[test]
    fn started_campaigns_with_waiting_emails_name_the_next_opening_only_while_closed() {
        // Friday evening until Monday morning, across the end of Berlin's summer time.
        let office = json!(starting_values("Europe/Berlin".into()));
        let launch = "2026-10-23T08:00:00Z";
        let monday = parse("2026-10-26T08:00:00Z").ok();
        let closed = "2026-10-23T15:00:00Z";
        for waiting in [json!({"ready":2}), json!({"accepted":1,"retry":1})] {
            let page = delivery(office.clone(), launch, waiting);
            assert_eq!(reopening(&page, closed), monday);
            assert_eq!(reopening(&page, "2026-10-26T07:59:59Z"), monday);
            assert_eq!(reopening(&page, "2026-10-26T08:00:00Z"), None);
            assert_eq!(reopening(&page, "2026-10-23T14:59:59Z"), None);
        }
        let waiting = json!({"ready":2});
        for quiet in [
            delivery(office.clone(), launch, json!({"accepted":3,"ready":0})),
            delivery(office, "2026-10-24T08:00:00Z", waiting.clone()),
            delivery(Value::Null, launch, waiting),
        ] {
            assert_eq!(reopening(&quiet, closed), None);
        }
    }

    #[test]
    fn overnight_hours_stay_open_past_midnight_and_reopen_the_same_evening() {
        let hours =
            json!({"weekdays":["friday"],"opens":"22:00","closes":"06:00","time_zone":"UTC"});
        let page = delivery(hours, "2026-10-23T08:00:00Z", json!({"ready":1}));
        assert_eq!(
            reopening(&page, "2026-10-23T21:59:00Z"),
            parse("2026-10-23T22:00:00Z").ok()
        );
        assert_eq!(reopening(&page, "2026-10-24T05:59:00Z"), None);
        assert_eq!(
            reopening(&page, "2026-10-24T06:00:00Z"),
            parse("2026-10-30T22:00:00Z").ok()
        );
    }
}
