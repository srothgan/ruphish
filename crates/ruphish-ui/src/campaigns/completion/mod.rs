//! Changing the planned completion of a launched campaign. The domain owns the schedule rules.
use ruphish_contracts::campaign::{CompletionDeadline, LocalTime as Request, reads::Header};
use ruphish_domain::{
    campaign::{Schedule, draft::LocalTime},
    datetime::{self, TimeZone},
    validation::Report,
};

#[cfg(target_arch = "wasm32")]
pub(crate) mod view;

/// The form field, named as in campaign drafts and server reports.
pub const FIELD: &str = "complete_by_local";

/// One edit of the deadline, based on the campaign as it was when the form opened. Later reads of
/// the campaign never replace the entered time or advance the revision it is saved with.
#[derive(Clone)]
pub struct Editor {
    revision: i64,
    schedule: Schedule,
    original: LocalTime,
    /// Current form values.
    pub entered: LocalTime,
}
impl Editor {
    /// Start from the confirmed campaign, showing its deadline in the display time zone.
    pub fn open(campaign: &Header, zone: &TimeZone) -> Self {
        // An unreadable imported time only skips the early check; the server still decides.
        let seconds = |date: &Option<String>| {
            let date = crate::shared::datetime::instant(&date.clone().into());
            date.ok().flatten().map(|date| date.as_second())
        };
        let complete_by = seconds(&campaign.complete_by_date);
        let original = LocalTime {
            local: complete_by
                .and_then(|deadline| datetime::from_seconds(deadline).ok())
                .map(|deadline| datetime::local_input(deadline, zone))
                .unwrap_or_default(),
            time_zone: datetime::zone_name(zone).to_owned(),
        };
        Self {
            revision: campaign.revision,
            schedule: Schedule {
                launch: seconds(&campaign.launch_date),
                send_by: seconds(&campaign.send_by_date),
                complete_by,
                working_hours: campaign
                    .working_hours
                    .as_ref()
                    .and_then(|hours| hours.policy().ok()),
            },
            entered: original.clone(),
            original,
        }
    }

    /// Whether there is a deadline to remove.
    pub fn planned(&self) -> bool {
        self.schedule.complete_by.is_some()
    }

    /// Whether saving would change anything. The form shows minutes, so saving an untouched
    /// deadline could otherwise drop its seconds.
    pub fn changed(&self) -> bool {
        self.entered != self.original
    }

    /// The precondition for saving or removing.
    pub fn revision(&self) -> String {
        format!("\"{}\"", self.revision)
    }

    /// Problems the server would report for the entered time.
    pub fn validation(&self, now: i64) -> Report {
        match self.entered.resolve(FIELD) {
            Ok(deadline) => Schedule {
                complete_by: Some(deadline),
                ..self.schedule.clone()
            }
            .validation(now),
            Err(report) => report,
        }
    }

    /// The request that saves the entered time.
    pub fn request(&self) -> CompletionDeadline {
        CompletionDeadline {
            complete_by_date: None,
            complete_by_local: Some(Request {
                local: self.entered.local.clone(),
                time_zone: self.entered.time_zone.clone(),
            }),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ruphish_domain::{datetime::parse, validation::Code};
    use serde_json::{Value, json};

    fn campaign(deadline: Value) -> Header {
        serde_json::from_value(json!({
            "id":1,"name":"Training","reporting_mode":"identified","status":"In progress",
            "launch_date":"2030-01-04T10:00:00Z","send_by_date":"2030-01-04T18:00:00Z",
            "complete_by_date":deadline,"completed_date":null,"revision":7,"url":"https://example.test",
            "template":{"id":1,"name":"T"},"page":{"id":1,"name":"P"},"smtp":{"id":1,"name":"S"},
            "subject":null,"profile_sender":null,"template_sender":null,"total":3,"policy":null,
            "working_hours":{"weekdays":["monday","friday"],"opens":"09:00","closes":"17:00","time_zone":"UTC"},
            "domain_id":null,"domain_block":null,
            "created_at":null,"created_by":null,"edited_by":null,"edited_at":null
        }))
        .unwrap()
    }
    fn problem(editor: &Editor) -> Option<(String, Code)> {
        let now = parse("2030-01-04T12:00:00Z").unwrap().as_second();
        let report = editor.validation(now);
        let issue = report.issues().first()?;
        Some((issue.field.clone(), issue.code))
    }

    #[test]
    fn a_deadline_is_judged_by_the_launched_schedule_before_it_is_sent() {
        let berlin = datetime::named_zone("Europe/Berlin").unwrap();
        let mut editor = Editor::open(&campaign(Value::Null), &berlin);
        assert!(!editor.planned() && !editor.changed());
        assert_eq!(
            problem(&editor),
            Some(("complete_by_local.local".into(), Code::Required))
        );
        // Friday's window ends before the distribution does, so its last email can wait until
        // Monday at 09:00 UTC, which is 10:00 in Berlin.
        editor.entered.local = "2030-01-07T10:00".into();
        assert!(editor.changed());
        assert_eq!(
            problem(&editor),
            Some(("complete_by_local.local".into(), Code::DeadlineTooEarly))
        );
        editor.entered.local = "2030-01-07T10:01".into();
        assert_eq!(problem(&editor), None);
        editor.entered.time_zone = "Berlin".into();
        assert_eq!(
            problem(&editor),
            Some(("complete_by_local.time_zone".into(), Code::Invalid))
        );
        // Another zone makes the same clock time too early again.
        editor.entered.time_zone = "Asia/Tokyo".into();
        assert_eq!(problem(&editor).unwrap().1, Code::DeadlineTooEarly);
        assert_eq!(editor.revision(), "\"7\"");
    }

    #[test]
    fn an_untouched_deadline_with_seconds_is_not_offered_for_saving() {
        let berlin = datetime::named_zone("Europe/Berlin").unwrap();
        let mut editor = Editor::open(&campaign(json!("2030-02-01T17:00:45Z")), &berlin);
        assert!(editor.planned() && !editor.changed());
        assert_eq!(editor.entered.local, "2030-02-01T18:00");
        editor.entered.local = "2030-02-01T18:01".into();
        assert!(editor.changed());
        let sent = editor.request().complete_by_local.unwrap();
        assert_eq!(
            datetime::resolve_local(&sent.local, &sent.time_zone).unwrap(),
            parse("2030-02-01T17:01:00Z").unwrap()
        );
        editor.entered.local = "2030-02-01T18:00".into();
        assert!(!editor.changed());
    }
}
