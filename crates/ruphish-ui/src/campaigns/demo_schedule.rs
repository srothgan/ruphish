//! Schedule decisions for the simulated backend, which has no calendar logic of its own.
use ruphish_domain::campaign::{draft::Configuration, working_hours::Definition};

/// The schedule part of a review for the entered times and hours, or none when they are invalid.
pub fn review(configuration: &str, now: i64) -> Option<String> {
    let schedule = serde_json::from_str::<Configuration>(configuration)
        .ok()?
        .schedule()
        .ok()?;
    if schedule.launch_passed(now) || !schedule.validation(now).issues().is_empty() {
        return None;
    }
    let launch = schedule.launch_at(now);
    Some(
        serde_json::json!({
            "launch_date": launch,
            "send_by_date": schedule.send_by,
            "complete_by_date": schedule.complete_by,
            "working_hours": schedule.working_hours.as_ref().map(Definition::from),
            "first_eligible_date": schedule.first_eligible(launch).ok()?,
        })
        .to_string(),
    )
}
