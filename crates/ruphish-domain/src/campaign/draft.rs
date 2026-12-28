//! Incomplete campaign configuration. Saving never authorizes execution.
use super::{
    Schedule,
    working_hours::{Definition, WorkingHours},
};
use crate::{
    datetime,
    validation::{Code, Report},
};
use serde::{Deserialize, Serialize};

/// A saved resource reference, never a resource body or service credential.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Reference {
    /// Zero represents an unselected resource.
    pub id: i64,
}

/// Ordered audience and content selections.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Selections {
    /// Ordered groups, retaining audience precedence.
    pub groups: Vec<Reference>,
    /// Email template.
    pub template: Reference,
    /// Landing page.
    pub page: Reference,
    /// Sending profile.
    pub smtp: Reference,
}

/// Editable local schedule, including incomplete input.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LocalTime {
    /// Civil date and time.
    pub local: String,
    /// IANA zone used when reviewing and launching.
    pub time_zone: String,
}
impl LocalTime {
    /// Resolve to UTC seconds, naming the part of `field` that needs correction.
    pub fn resolve(&self, field: &str) -> Result<i64, Report> {
        let (part, code, message) = if self.local.is_empty() {
            ("local", Code::Required, "Choose a date and time")
        } else {
            match datetime::resolve_local(&self.local, &self.time_zone) {
                Ok(time) => return Ok(time.as_second()),
                Err(datetime::Error::UnknownZone) => {
                    ("time_zone", Code::Invalid, "Unknown time zone")
                }
                Err(_) => ("local", Code::Invalid, "Invalid local date/time"),
            }
        };
        let mut report = Report::default();
        report.reject(format!("{field}.{part}"), code, message);
        Err(report)
    }
}

/// Open tracking and post-submission destination settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Policy {
    /// Whether email-open observations are enabled for this campaign.
    pub track_opens: bool,
    /// Redirect expression; None means page defaults are still unresolved.
    pub redirect_url: Option<String>,
    /// Selected owned learning page; custom redirect must be empty when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub learning_page_id: Option<i64>,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            track_opens: true,
            redirect_url: Some(String::new()),
            learning_page_id: None,
        }
    }
}

/// Versioned, closed configuration accepted by draft persistence.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Configuration {
    /// Campaign display name; empty is permitted until launch.
    pub name: String,
    /// Public destination; empty is permitted until launch.
    pub url: String,
    /// Resource references only.
    pub selection: Selections,
    /// None means page defaults have not been resolved yet.
    pub policy: Option<Policy>,
    /// None requests immediate delivery at launch.
    pub launch_local: Option<LocalTime>,
    /// Optional end of initial distribution.
    pub send_by_local: Option<LocalTime>,
    /// Optional completion deadline.
    pub complete_by_local: Option<LocalTime>,
    /// Optional weekly sending hours, possibly unfinished; None permits any time.
    pub working_hours: Option<Definition>,
    /// How results will refer to participants.
    pub reporting_mode: crate::reporting::Mode,
}
impl Configuration {
    /// Bound saved input without requiring a launchable campaign.
    pub fn validate(&self) -> bool {
        let text = |value: &str, max| value.chars().count() <= max && !value.contains('\0');
        text(&self.name, 255)
            && text(&self.url, 8192)
            && self.selection.groups.len() <= 1000
            && self
                .selection
                .groups
                .iter()
                .chain([
                    &self.selection.template,
                    &self.selection.page,
                    &self.selection.smtp,
                ])
                .all(|reference| reference.id >= 0)
            && self.policy.as_ref().is_none_or(|policy| {
                policy
                    .redirect_url
                    .as_ref()
                    .is_none_or(|value| text(value, 8192))
                    && policy
                        .learning_page_id
                        .is_none_or(|id| id >= 0 && policy.redirect_url.as_deref() == Some(""))
            })
            && [
                &self.launch_local,
                &self.send_by_local,
                &self.complete_by_local,
            ]
            .into_iter()
            .flatten()
            .all(|time| text(&time.local, 100) && text(&time.time_zone, 100))
            && self.working_hours.as_ref().is_none_or(|hours| {
                hours.weekdays.len() <= 7
                    && [&hours.opens, &hours.closes, &hours.time_zone]
                        .into_iter()
                        .all(|value| text(value, 100))
            })
    }
}

impl Configuration {
    /// Readiness through a wizard step. Persistence deliberately uses `validate` instead.
    pub fn readiness(&self, through: usize, now: i64) -> Report {
        let fields = crate::campaign::Fields {
            name: &self.name,
            groups: !self.selection.groups.is_empty()
                && self.selection.groups.iter().all(|r| r.id > 0),
            template: self.selection.template.id > 0,
            page: self.selection.page.id > 0,
            smtp: self.selection.smtp.id > 0,
        };
        let mut report = fields.audience_validation();
        if through >= 1 {
            report.extend(fields.content_validation());
            if self.url.is_empty() {
                report.reject("url", Code::Required, "Campaign destination not specified");
            } else if crate::domains::origin(&self.url, true).is_err() {
                report.reject("url", Code::Invalid, "Invalid campaign destination");
            }
            match self
                .policy
                .as_ref()
                .and_then(|policy| policy.redirect_url.as_ref().map(|url| (policy, url)))
            {
                None => report.reject(
                    "selection.page.id",
                    Code::Unavailable,
                    "Draft policy is incomplete",
                ),
                Some((policy, redirect_url)) => report.extend(crate::campaign::policy_validation(
                    policy.learning_page_id,
                    redirect_url,
                )),
            }
        }
        if through >= 2 {
            // Report unfinished times and hours together, but relate only valid values.
            let hours = self.sending_hours();
            match self.times() {
                Ok(mut schedule) => {
                    schedule.working_hours = hours.as_ref().ok().cloned().flatten();
                    if schedule.launch_passed(now) {
                        report.reject(
                            "launch_local.local",
                            Code::SchedulePast,
                            "Draft schedule is in the past",
                        );
                    } else {
                        report.extend(schedule.validation(now));
                    }
                }
                Err(invalid) => report.extend(invalid),
            }
            if let Err(invalid) = hours {
                report.extend(invalid);
            }
        }
        report
    }

    /// The finished schedule, or every value that still prevents its use.
    pub fn schedule(&self) -> Result<Schedule, Report> {
        match (self.times(), self.sending_hours()) {
            (Ok(times), Ok(working_hours)) => Ok(Schedule {
                working_hours,
                ..times
            }),
            (Err(mut report), Err(hours)) => {
                report.extend(hours);
                Err(report)
            }
            (Err(report), Ok(_)) | (Ok(_), Err(report)) => Err(report),
        }
    }

    fn sending_hours(&self) -> Result<Option<WorkingHours>, Report> {
        self.working_hours
            .as_ref()
            .map(Definition::policy)
            .transpose()
    }

    /// Resolve the entered times alone; working hours are validated separately.
    fn times(&self) -> Result<Schedule, Report> {
        let mut report = Report::default();
        let mut resolve = |time: &Option<LocalTime>, field: &str| {
            let time = time.as_ref()?;
            time.resolve(field)
                .map_err(|invalid| report.extend(invalid))
                .ok()
        };
        let schedule = Schedule {
            launch: resolve(&self.launch_local, "launch_local"),
            send_by: resolve(&self.send_by_local, "send_by_local"),
            complete_by: resolve(&self.complete_by_local, "complete_by_local"),
            working_hours: None,
        };
        report.finish()?;
        Ok(schedule)
    }
}

/// The editing step which owns a diagnostic, independent of browser markup.
pub fn field_step(field: &str) -> usize {
    if field == "name" || field.starts_with("selection.groups") {
        0
    } else if [
        "launch_local",
        "send_by_local",
        "complete_by_local",
        "working_hours",
    ]
    .iter()
    .any(|schedule| field.starts_with(schedule))
    {
        2
    } else {
        1
    }
}

/// Draft launch acknowledgement, derived from its committed campaign reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Editable configuration without an execution.
    Draft,
    /// Launch committed; the draft remains available for retry reconciliation.
    Launched,
}
impl Status {
    /// The committed reference is the sole authority; no separate state is persisted.
    pub const fn from_campaign_id(campaign_id: Option<i64>) -> Self {
        if campaign_id.is_some() {
            Self::Launched
        } else {
            Self::Draft
        }
    }
}
