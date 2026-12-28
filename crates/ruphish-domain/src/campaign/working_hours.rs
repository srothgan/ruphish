//! Weekly sending hours, evaluated on the wall clock of one named time zone.
//!
//! An instant is eligible only while the local clock shows a time inside the window. Unlike
//! `datetime::resolve_local`, daylight-saving changes therefore never shift the window: skipped
//! local times are lost and repeated ones are eligible both times.
use crate::datetime::{self, SignedDuration, Time, TimeZone, Timestamp, Weekday};

/// Two weeks and today, so a weekly window skipped by one clock change is still found.
const SEARCH_DAYS: u8 = 15;

/// Reasons a policy cannot be constructed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// A policy without weekdays would never permit delivery.
    #[error("Choose at least one weekday")]
    NoWeekdays,
    /// Equal bounds could mean either no time or the whole day.
    #[error("Working hours must start and end at different times")]
    EqualBounds,
    /// Bounds are configured to the minute.
    #[error("Working hours must start and end on a full minute")]
    PartialMinute,
    /// Unknown or non-IANA time-zone identifier.
    #[error("Unknown time zone")]
    UnknownZone,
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

    /// Whether this policy permits delivery at an instant.
    pub fn contains(&self, instant: Timestamp) -> bool {
        let local = self.zone.to_datetime(instant);
        let (date, time) = (local.date(), local.time());
        let opened_today = time >= self.opens && self.weekdays.contains(&date.weekday());
        if self.opens < self.closes {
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
