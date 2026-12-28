//! Weekly sending hours, evaluated on the wall clock of one named time zone.
//!
//! An instant is eligible only while the local clock shows a time inside the window. Unlike
//! `datetime::resolve_local`, daylight-saving changes therefore never shift the window: skipped
//! local times are lost and repeated ones are eligible both times.
use crate::{
    datetime::{self, SignedDuration, Time, TimeZone, Timestamp, Weekday},
    validation::{Code, Report},
};
use serde::{Deserialize, Serialize};

/// Two weeks and today, so a weekly window skipped by one clock change is still found.
const SEARCH_DAYS: u8 = 15;

/// Reasons a policy cannot be constructed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// A policy without weekdays would never permit delivery.
    NoWeekdays,
    /// Equal bounds could mean either no time or the whole day.
    EqualBounds,
    /// Bounds are configured to the minute.
    PartialMinute,
    /// Unknown or non-IANA time-zone identifier.
    UnknownZone,
}

/// Weekday names used in requests, responses and storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[expect(missing_docs, reason = "weekday names are self-explanatory")]
pub enum Day {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}
impl Day {
    /// Every weekday in calendar order.
    pub const ALL: [Self; 7] = [
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
        Self::Sunday,
    ];
}
impl From<Day> for Weekday {
    fn from(day: Day) -> Self {
        match day {
            Day::Monday => Self::Monday,
            Day::Tuesday => Self::Tuesday,
            Day::Wednesday => Self::Wednesday,
            Day::Thursday => Self::Thursday,
            Day::Friday => Self::Friday,
            Day::Saturday => Self::Saturday,
            Day::Sunday => Self::Sunday,
        }
    }
}
impl From<Weekday> for Day {
    fn from(day: Weekday) -> Self {
        match day {
            Weekday::Monday => Self::Monday,
            Weekday::Tuesday => Self::Tuesday,
            Weekday::Wednesday => Self::Wednesday,
            Weekday::Thursday => Self::Thursday,
            Weekday::Friday => Self::Friday,
            Weekday::Saturday => Self::Saturday,
            Weekday::Sunday => Self::Sunday,
        }
    }
}

/// Working hours as entered, stored and shown.
///
/// Every field is present, but a draft may still hold unfinished values. Only
/// [`Definition::policy`] turns them into rules that delivery can apply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    /// Weekdays on which a window opens.
    pub weekdays: Vec<Day>,
    /// Local start as `HH:MM`, included.
    pub opens: String,
    /// Local end as `HH:MM`, excluded; earlier than the start means the following day.
    pub closes: String,
    /// IANA zone whose clock the window follows.
    pub time_zone: String,
}
impl Definition {
    /// Validate a finished definition, naming the fields that prevent its use.
    pub fn policy(&self) -> Result<WorkingHours, Report> {
        let mut report = Report::default();
        let opens = time(&self.opens, "working_hours.opens", &mut report);
        let closes = time(&self.closes, "working_hours.closes", &mut report);
        let (Some(opens), Some(closes)) = (opens, closes) else {
            return Err(report);
        };
        let weekdays: Vec<Weekday> = self.weekdays.iter().copied().map(Into::into).collect();
        WorkingHours::new(&weekdays, opens, closes, &self.time_zone).map_err(|error| {
            let (field, code, message) = match error {
                Error::NoWeekdays => (
                    "working_hours.weekdays",
                    Code::Required,
                    "Choose at least one weekday",
                ),
                Error::EqualBounds => (
                    "working_hours.closes",
                    Code::Invalid,
                    "Working hours must start and end at different times",
                ),
                Error::PartialMinute => (
                    "working_hours.opens",
                    Code::Invalid,
                    "Working hours must start and end on a full minute",
                ),
                Error::UnknownZone => (
                    "working_hours.time_zone",
                    Code::Invalid,
                    "Unknown time zone",
                ),
            };
            report.reject(field, code, message);
            report
        })
    }
}
impl From<&WorkingHours> for Definition {
    fn from(policy: &WorkingHours) -> Self {
        let time = |time: Time| time.strftime("%H:%M").to_string();
        Self {
            weekdays: policy.weekdays.iter().copied().map(Into::into).collect(),
            opens: time(policy.opens),
            closes: time(policy.closes),
            time_zone: datetime::zone_name(&policy.zone).to_owned(),
        }
    }
}

/// Accept exactly `HH:MM`; the calendar parser alone would also take seconds and other forms.
fn time(value: &str, field: &str, report: &mut Report) -> Option<Time> {
    if value.is_empty() {
        report.reject(field, Code::Required, "Choose a time");
        return None;
    }
    let parsed = (value.len() == 5 && value.as_bytes()[2] == b':')
        .then(|| value.parse().ok())
        .flatten();
    if parsed.is_none() {
        report.reject(field, Code::Invalid, "Invalid local time; use HH:MM");
    }
    parsed
}

/// One valid daily window shared by the selected weekdays.
///
/// The start is included and the end excluded. An end before the start falls on the following
/// day, and the whole window belongs to the weekday on which it opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkingHours {
    /// Unique, in order from Monday.
    weekdays: Vec<Weekday>,
    opens: Time,
    closes: Time,
    zone: TimeZone,
}

impl WorkingHours {
    /// Validate a complete policy; repeated weekdays have no additional effect.
    pub fn new(weekdays: &[Weekday], opens: Time, closes: Time, zone: &str) -> Result<Self, Error> {
        if weekdays.is_empty() {
            return Err(Error::NoWeekdays);
        }
        if [opens, closes]
            .iter()
            .any(|time| time.second() != 0 || time.subsec_nanosecond() != 0)
        {
            return Err(Error::PartialMinute);
        }
        if opens == closes {
            return Err(Error::EqualBounds);
        }
        let mut weekdays = weekdays.to_vec();
        weekdays.sort_unstable_by_key(|day| day.to_monday_zero_offset());
        weekdays.dedup();
        Ok(Self {
            weekdays,
            opens,
            closes,
            zone: datetime::named_zone(zone).map_err(|_| Error::UnknownZone)?,
        })
    }

    /// Whether each window continues into the day after the one on which it opens.
    pub fn ends_next_day(&self) -> bool {
        self.closes < self.opens
    }

    /// Whether this policy permits delivery at an instant.
    pub fn contains(&self, instant: Timestamp) -> bool {
        let local = self.zone.to_datetime(instant);
        let (date, time) = (local.date(), local.time());
        let opened_today = time >= self.opens && self.weekdays.contains(&date.weekday());
        if !self.ends_next_day() {
            return opened_today && time < self.closes;
        }
        opened_today
            || (time < self.closes
                && date
                    .yesterday()
                    .is_ok_and(|opened| self.weekdays.contains(&opened.weekday())))
    }

    /// The given instant when it is eligible, otherwise the next one that is.
    ///
    /// Fails with `OutOfRange` when no window opens before the end of the supported calendar.
    pub fn next_eligible(&self, from: Timestamp) -> Result<Timestamp, datetime::Error> {
        if self.contains(from) {
            return Ok(from);
        }
        // The local clock can only enter the window at its start or by a change of UTC offset.
        let today = self.zone.to_datetime(from).date();
        let days = std::iter::successors(Some(today), |date| date.tomorrow().ok());
        let starts = days.take(usize::from(SEARCH_DAYS)).flat_map(|date| {
            let start = self
                .zone
                .to_ambiguous_timestamp(date.to_datetime(self.opens));
            [start.earlier(), start.later()].into_iter().flatten()
        });
        let horizon = from
            .checked_add(SignedDuration::from_hours(24 * i64::from(SEARCH_DAYS)))
            .unwrap_or(Timestamp::MAX);
        let offset_changes = self
            .zone
            .following(from)
            .map(|change| change.timestamp())
            .take_while(|change| *change <= horizon);
        starts
            .chain(offset_changes)
            .filter(|candidate| *candidate > from && self.contains(*candidate))
            .min()
            .ok_or(datetime::Error::OutOfRange)
    }
}
