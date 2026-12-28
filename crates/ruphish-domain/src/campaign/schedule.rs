//! When a campaign may send: one set of rules for drafts, review and launch.
use super::working_hours::WorkingHours;
use crate::{
    datetime,
    validation::{Code, Report},
};

/// Resolved schedule in UTC seconds, independent of how the times were entered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Schedule {
    /// Planned launch; none starts at the moment of launching.
    pub launch: Option<i64>,
    /// End of initial distribution, not a retry deadline.
    pub send_by: Option<i64>,
    /// Weekly sending hours; none permits any time.
    pub working_hours: Option<WorkingHours>,
}
impl Schedule {
    /// Effective launch when launching at `now`.
    pub fn launch_at(&self, now: i64) -> i64 {
        self.launch.unwrap_or(now)
    }

    /// Whether the planned launch has passed, which a saved draft must correct first.
    pub fn launch_passed(&self, now: i64) -> bool {
        self.launch.is_some_and(|launch| launch < now)
    }

    /// First instant at or after `from` that the working hours permit, or none without them.
    pub fn first_eligible(&self, from: i64) -> Result<Option<i64>, Report> {
        self.working_hours
            .as_ref()
            .map(|hours| {
                datetime::from_seconds(from)
                    .and_then(|from| hours.next_eligible(from))
                    .map(|eligible| eligible.as_second())
                    .map_err(|_| {
                        let mut report = Report::default();
                        report.reject(
                            "working_hours",
                            Code::Invalid,
                            "Date/time is outside the supported range",
                        );
                        report
                    })
            })
            .transpose()
    }

    /// Requirements between the individually valid times.
    pub fn validation(&self, now: i64) -> Report {
        let mut report = Report::default();
        let launch = self.launch_at(now);
        if self.send_by.is_some_and(|end| end < launch) {
            report.reject(
                "send_by_local.local",
                Code::ScheduleOrder,
                "The launch date must be before the \"send emails by\" date",
            );
        }
        if let Err(invalid) = self.first_eligible(launch) {
            report.extend(invalid);
        }
        report
    }
}
