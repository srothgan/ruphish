//! Weekly calendar guarantees, with independently specified UTC expectations.
#![allow(clippy::unwrap_used)]
use ruphish_domain::{
    campaign::working_hours::{Day, Definition, Error, WorkingHours},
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

fn definition(weekdays: &[Day], opens: &str, closes: &str, time_zone: &str) -> Definition {
    Definition {
        weekdays: weekdays.to_vec(),
        opens: opens.into(),
        closes: closes.into(),
        time_zone: time_zone.into(),
    }
}

#[test]
fn a_finished_definition_becomes_one_canonical_policy() {
    let entered = definition(
        &[Day::Friday, Day::Monday, Day::Friday],
        "09:00",
        "17:30",
        "europe/berlin",
    );
    let policy = entered.policy().unwrap();
    // Monday and Friday from 09:00 to 17:30 in Berlin, which is UTC+1 in January.
    for (value, eligible) in [
        ("2026-01-05T08:00:00Z", true),
        ("2026-01-05T16:30:00Z", false),
        ("2026-01-06T08:00:00Z", false),
        ("2026-01-09T16:29:59Z", true),
    ] {
        assert_eq!(policy.contains(parse(value).unwrap()), eligible, "{value}");
    }
    let canonical = definition(
        &[Day::Monday, Day::Friday],
        "09:00",
        "17:30",
        "Europe/Berlin",
    );
    assert_eq!(Definition::from(&policy), canonical);
    assert_eq!(canonical.policy().unwrap(), policy);
}

#[test]
fn every_day_selects_its_own_weekday() {
    use Day::{Friday, Monday, Saturday, Sunday, Thursday, Tuesday, Wednesday};
    // 5 January 2026 is a Monday.
    for (offset, day) in [
        Monday, Tuesday, Wednesday, Thursday, Friday, Saturday, Sunday,
    ]
    .into_iter()
    .enumerate()
    {
        let policy = definition(&[day], "00:00", "23:59", "UTC")
            .policy()
            .unwrap();
        assert_eq!(Definition::from(&policy).weekdays, [day]);
        for other in 0..7 {
            let instant = parse(&format!("2026-01-{:02}T12:00:00Z", 5 + other)).unwrap();
            assert_eq!(policy.contains(instant), other == offset, "{day:?} {other}");
        }
    }
}

#[test]
fn unusable_definitions_name_the_field_to_correct() {
    use ruphish_domain::validation::Code::{Invalid, Required};
    for (days, opens, closes, zone, expected) in [
        (
            &[][..],
            "09:00",
            "17:00",
            "UTC",
            vec![("weekdays", Required)],
        ),
        (
            &[Day::Monday][..],
            "",
            "",
            "UTC",
            vec![("opens", Required), ("closes", Required)],
        ),
        (
            &[Day::Monday][..],
            "9:00",
            "17:00",
            "UTC",
            vec![("opens", Invalid)],
        ),
        (
            &[Day::Monday][..],
            "09:00",
            "24:00",
            "UTC",
            vec![("closes", Invalid)],
        ),
        (
            &[Day::Monday][..],
            "09:00:30",
            "17:00",
            "UTC",
            vec![("opens", Invalid)],
        ),
        (
            &[Day::Monday][..],
            "09:0é",
            "17:00",
            "UTC",
            vec![("opens", Invalid)],
        ),
        (
            &[Day::Monday][..],
            "09:00",
            "09:00",
            "UTC",
            vec![("closes", Invalid)],
        ),
        (
            &[Day::Monday][..],
            "09:00",
            "17:00",
            "",
            vec![("time_zone", Invalid)],
        ),
        (
            &[Day::Monday][..],
            "09:00",
            "17:00",
            "+02:00",
            vec![("time_zone", Invalid)],
        ),
    ] {
        let entered = definition(days, opens, closes, zone);
        let report = entered.policy().unwrap_err();
        let issues: Vec<_> = report
            .issues()
            .iter()
            .map(|issue| (issue.field.clone(), issue.code))
            .collect();
        let expected: Vec<_> = expected
            .into_iter()
            .map(|(field, code)| (format!("working_hours.{field}"), code))
            .collect();
        assert_eq!(issues, expected, "{entered:?}");
    }
}

#[test]
fn drafts_keep_unfinished_hours_but_report_them_with_the_schedule() {
    use ruphish_domain::campaign::draft::{Configuration, field_step};
    let hours = |configuration: &Configuration, through| {
        configuration
            .readiness(through, 0)
            .issues()
            .iter()
            .filter(|issue| issue.field.starts_with("working_hours"))
            .map(|issue| field_step(&issue.field))
            .collect::<Vec<_>>()
    };
    let mut draft = Configuration {
        working_hours: Some(definition(&[], "09:00", "", "")),
        ..Default::default()
    };
    assert!(draft.validate());
    assert!(hours(&draft, 1).is_empty(), "earlier steps stay usable");
    assert_eq!(hours(&draft, 2), [2]);
    draft.working_hours = Some(definition(&[Day::Monday], "09:00", "17:00", "UTC"));
    assert!(hours(&draft, 2).is_empty());
    draft.working_hours = Some(definition(
        &[Day::Monday],
        "09:00",
        "17:00",
        &"x".repeat(101),
    ));
    assert!(!draft.validate(), "saved text stays bounded");
}
