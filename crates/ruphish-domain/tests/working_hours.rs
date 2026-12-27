//! Weekly calendar guarantees, with independently specified UTC expectations.
#![allow(clippy::unwrap_used)]
use ruphish_domain::{
    campaign::working_hours::{Error, WorkingHours},
    datetime::{self, Time, Timestamp, Weekday, parse, utc},
};

const WORKDAYS: [Weekday; 5] = [
    Weekday::Monday,
    Weekday::Tuesday,
    Weekday::Wednesday,
    Weekday::Thursday,
    Weekday::Friday,
];

fn policy(weekdays: &[Weekday], opens: &str, closes: &str, zone: &str) -> WorkingHours {
    WorkingHours::new(
        weekdays,
        opens.parse().unwrap(),
        closes.parse().unwrap(),
        zone,
    )
    .unwrap()
}

/// Each instant is paired with the next eligible one; equal values are already eligible.
fn assert_next(hours: &WorkingHours, expectations: &[(&str, &str)]) {
    for (from, expected) in expectations {
        let instant = parse(from).unwrap();
        assert_eq!(
            utc(hours.next_eligible(instant).unwrap()),
            *expected,
            "{from}"
        );
        assert_eq!(hours.contains(instant), from == expected, "{from}");
    }
}

#[test]
fn start_is_included_end_is_excluded_and_weekends_are_skipped() {
    // 2026-07-03 is a Friday; Berlin is two hours ahead of UTC.
    assert_next(
        &policy(&WORKDAYS, "09:00", "17:00", "Europe/Berlin"),
        &[
            ("2026-07-02T06:59:59Z", "2026-07-02T07:00:00Z"),
            ("2026-07-02T07:00:00Z", "2026-07-02T07:00:00Z"),
            ("2026-07-02T15:00:00Z", "2026-07-03T07:00:00Z"),
            ("2026-07-03T14:59:59.5Z", "2026-07-03T14:59:59.5Z"),
            ("2026-07-03T15:00:00Z", "2026-07-06T07:00:00Z"),
            ("2026-07-05T10:00:00Z", "2026-07-06T07:00:00Z"),
        ],
    );
}

#[test]
fn a_single_weekday_reopens_one_week_later() {
    assert_next(
        &policy(&[Weekday::Wednesday], "09:00", "10:00", "UTC"),
        &[("2026-07-01T10:00:00Z", "2026-07-08T09:00:00Z")],
    );
}

#[test]
fn overnight_windows_belong_to_the_day_they_open() {
    assert_next(
        &policy(&WORKDAYS, "22:00", "06:00", "UTC"),
        &[
            // Monday morning would belong to Sunday, which is not selected.
            ("2026-07-06T05:00:00Z", "2026-07-06T22:00:00Z"),
            ("2026-07-07T05:59:59Z", "2026-07-07T05:59:59Z"),
            ("2026-07-07T06:00:00Z", "2026-07-07T22:00:00Z"),
            // Friday's window continues into Saturday, then the weekend is closed.
            ("2026-07-04T05:59:59Z", "2026-07-04T05:59:59Z"),
            ("2026-07-04T06:00:00Z", "2026-07-06T22:00:00Z"),
        ],
    );
    assert_next(
        &policy(&[Weekday::Friday], "09:00", "00:00", "UTC"),
        &[
            ("2026-07-03T23:59:59Z", "2026-07-03T23:59:59Z"),
            ("2026-07-04T00:00:00Z", "2026-07-10T09:00:00Z"),
        ],
    );
}

#[test]
fn local_hours_follow_the_offset_across_a_clock_change() {
    // Berlin changes from UTC+1 to UTC+2 on Sunday, 2026-03-29.
    assert_next(
        &policy(&WORKDAYS, "09:00", "17:00", "Europe/Berlin"),
        &[
            ("2026-03-27T07:00:00Z", "2026-03-27T08:00:00Z"),
            ("2026-03-27T16:00:00Z", "2026-03-30T07:00:00Z"),
        ],
    );
}

#[test]
fn skipped_local_times_never_shift_sending_outside_the_window() {
    // The local clock jumps from 02:00 to 03:00 at 01:00 UTC.
    assert_next(
        &policy(&[Weekday::Sunday], "02:15", "02:45", "Europe/Berlin"),
        &[
            ("2026-03-29T00:59:59Z", "2026-04-05T00:15:00Z"),
            ("2026-03-29T01:15:00Z", "2026-04-05T00:15:00Z"),
            // Leaving the previous window requires searching past the skipped week.
            ("2026-03-22T01:45:00Z", "2026-04-05T00:15:00Z"),
        ],
    );
    assert_next(
        &policy(&[Weekday::Sunday], "02:30", "03:15", "Europe/Berlin"),
        &[
            // Only the clock change opens this window, even when it is still days away.
            ("2026-03-23T00:00:00Z", "2026-03-29T01:00:00Z"),
            ("2026-03-29T00:59:59Z", "2026-03-29T01:00:00Z"),
            ("2026-03-29T01:15:00Z", "2026-04-05T00:30:00Z"),
        ],
    );
    // Lord Howe skips only thirty minutes, from 02:00 to 02:30 at 15:30 UTC.
    assert_next(
        &policy(&[Weekday::Sunday], "02:15", "02:45", "Australia/Lord_Howe"),
        &[
            ("2026-10-03T15:29:59Z", "2026-10-03T15:30:00Z"),
            ("2026-10-03T15:45:00Z", "2026-10-10T15:15:00Z"),
        ],
    );
}

#[test]
fn repeated_local_times_are_eligible_both_times() {
    // The local clock returns from 03:00 to 02:00 at 01:00 UTC.
    assert_next(
        &policy(&[Weekday::Sunday], "01:30", "02:30", "Europe/Berlin"),
        &[
            ("2026-10-24T23:30:00Z", "2026-10-24T23:30:00Z"),
            // Closed between the first 02:30 and the clock change, which reopens the window.
            ("2026-10-25T00:30:00Z", "2026-10-25T01:00:00Z"),
            ("2026-10-25T01:30:00Z", "2026-11-01T00:30:00Z"),
        ],
    );
    assert_next(
        &policy(&[Weekday::Sunday], "02:15", "02:30", "Europe/Berlin"),
        &[("2026-10-25T00:30:00Z", "2026-10-25T01:15:00Z")],
    );
}

#[test]
fn invalid_policies_are_rejected() {
    let time = |value: &str| value.parse::<Time>().unwrap();
    let (nine, five) = (time("09:00"), time("17:00"));
    for (weekdays, opens, closes, zone, expected) in [
        (&[][..], nine, five, "UTC", Error::NoWeekdays),
        (&WORKDAYS[..], nine, nine, "UTC", Error::EqualBounds),
        (
            &WORKDAYS[..],
            time("09:00:30"),
            five,
            "UTC",
            Error::PartialMinute,
        ),
        (
            &WORKDAYS[..],
            nine,
            time("17:00:00.5"),
            "UTC",
            Error::PartialMinute,
        ),
        (&WORKDAYS[..], nine, five, "", Error::UnknownZone),
        (&WORKDAYS[..], nine, five, "+02:00", Error::UnknownZone),
        (
            &WORKDAYS[..],
            nine,
            five,
            "Invalid/Zone",
            Error::UnknownZone,
        ),
    ] {
        assert_eq!(
            WorkingHours::new(weekdays, opens, closes, zone),
            Err(expected)
        );
    }
}

#[test]
fn equivalent_weekday_selections_are_equal() {
    assert_eq!(
        policy(
            &[Weekday::Friday, Weekday::Monday, Weekday::Friday],
            "09:00",
            "17:00",
            "UTC"
        ),
        policy(&[Weekday::Monday, Weekday::Friday], "09:00", "17:00", "UTC"),
    );
}

#[test]
fn the_end_of_the_calendar_is_an_explicit_error() {
    let latest = Timestamp::MAX;
    let date = datetime::TimeZone::UTC.to_datetime(latest).date();
    let hours = policy(&[date.weekday()], "00:00", "00:01", "UTC");
    assert_eq!(
        hours.next_eligible(latest),
        Err(datetime::Error::OutOfRange)
    );
}
