//! One shape for results in both reporting modes, so every page keeps the same layout. A
//! pseudonymous person carries only what the server sent: a reference and a label.
use ruphish_contracts::campaign::reads;
use ruphish_contracts::reporting::Filter;
use ruphish_domain::reporting::{Mode, ParticipantReference};

/// One person of a results page.
#[derive(Clone, Debug)]
pub struct Person {
    /// Identity accepted by `person_filter` and used in links.
    pub selector: String,
    /// Address, or the pseudonymous label.
    pub label: String,
    /// Administrator-supplied name; empty when unnamed or pseudonymous.
    pub name: String,
    /// Current transport outcome.
    pub delivery: ruphish_domain::campaign::DeliveryState,
    /// Observed event counts.
    pub counts: ruphish_contracts::reporting::Counts,
}

/// One effective observation of a results page.
#[derive(Clone, Debug)]
pub struct Observation {
    /// Event identity.
    pub id: i64,
    /// Normalized UTC timestamp.
    pub time: String,
    /// Event kind.
    pub kind: ruphish_domain::events::RecordedKind,
    /// Observation provenance.
    pub source: ruphish_domain::reporting::Source,
    /// Whether an operator has changed the event since creation.
    pub edited: bool,
    /// Coarse request categories; never present in a pseudonymous campaign.
    pub client: Option<ruphish_domain::events::client_info::Info>,
    /// Username presence, when recorded.
    pub username_present: Option<bool>,
    /// Password presence, when recorded.
    pub password_present: Option<bool>,
}

/// Metrics with one page of people and events.
#[derive(Clone, Debug)]
pub struct Results {
    /// Metrics and chart series.
    pub summary: reads::ResultSummary,
    /// How the campaign refers to people.
    pub mode: Mode,
    /// People on this page.
    pub people: Vec<Person>,
    /// Events on this page.
    pub events: Vec<Observation>,
}
impl std::ops::Deref for Results {
    type Target = reads::ResultSummary;
    fn deref(&self) -> &Self::Target {
        &self.summary
    }
}
impl From<reads::Results> for Results {
    fn from(value: reads::Results) -> Self {
        let (mode, people, events) = match value.rows {
            reads::ResultRows::Identified { recipients, events } => (
                Mode::Identified,
                recipients
                    .into_iter()
                    .map(|r| Person {
                        selector: r.id.to_string(),
                        label: r.email,
                        name: r.name.trim().to_owned(),
                        delivery: r.delivery,
                        counts: r.counts,
                    })
                    .collect(),
                events
                    .into_iter()
                    .map(|e| Observation {
                        id: e.id,
                        time: e.time,
                        kind: e.kind,
                        source: e.source,
                        edited: e.edited,
                        client: e.client,
                        username_present: e.username_present,
                        password_present: e.password_present,
                    })
                    .collect(),
            ),
            reads::ResultRows::Pseudonymous {
                participants,
                events,
            } => (
                Mode::Pseudonymous,
                participants
                    .into_iter()
                    .map(|p| Person {
                        selector: p.participant.reference,
                        label: p.participant.label,
                        name: String::new(),
                        delivery: p.delivery,
                        counts: p.counts,
                    })
                    .collect(),
                events
                    .into_iter()
                    .map(|e| Observation {
                        id: e.id,
                        time: e.time,
                        kind: e.kind,
                        source: e.source,
                        edited: e.edited,
                        client: None,
                        username_present: e.username_present,
                        password_present: e.password_present,
                    })
                    .collect(),
            ),
        };
        Self {
            summary: value.summary,
            mode,
            people,
            events,
        }
    }
}

/// The table column that identifies a person, which is also the default order.
pub const fn identity_column(mode: Mode) -> &'static str {
    match mode {
        Mode::Identified => "email",
        Mode::Pseudonymous => "participant",
    }
}

/// Select one person by recipient ID or participant reference. The two forms cannot overlap: a
/// reference has 32 characters, more than any ID.
pub fn person_filter(selector: &str) -> Option<Filter> {
    if let Some(reference) = ParticipantReference::parse(selector) {
        return Some(Filter {
            participant: Some(reference.as_str().to_owned()),
            ..Default::default()
        });
    }
    let recipient = selector.parse::<i64>().ok().filter(|id| *id > 0)?;
    Some(Filter {
        recipient: Some(recipient),
        ..Default::default()
    })
}

/// People selected by a filter, in either form.
pub fn selected_people(filter: &Filter) -> Vec<String> {
    [&filter.recipients, &filter.participants]
        .into_iter()
        .flat_map(|list| list.split(','))
        .filter(|selector| person_filter(selector).is_some())
        .map(str::to_owned)
        .collect()
}

/// Put each selected person into the filter list that accepts its form.
pub fn select_people(filter: &mut Filter, selected: &[String]) {
    let (participants, recipients): (Vec<_>, Vec<_>) = selected
        .iter()
        .map(String::as_str)
        .partition(|selector| ParticipantReference::parse(selector).is_some());
    filter.recipients = recipients.join(",");
    filter.participants = participants.join(",");
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "Independent transformation assertions")]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const REFERENCE: &str = "00000000000000000000000000000951";

    fn results(rows: Value) -> Results {
        let counts = json!({"accepted":1,"opened":1,"clicked":0,"submitted":0,"reported":0});
        let times =
            json!({"accepted":1,"opened":2,"clicked":null,"submitted":null,"reported":null});
        let mut value = json!({
            "track_opens":true,"first_observed":times,"last_observed":times,"id":7,"name":"Training",
            "status":"In progress","as_of":3,"audience":1,"unique":counts,"progression":counts,
            "totals":counts,"recipient_total":1,"event_total":1,"buckets":[],
            "participant_buckets":[],"bucket_seconds":60
        });
        value
            .as_object_mut()
            .unwrap()
            .extend(rows.as_object().unwrap().clone());
        serde_json::from_value::<reads::Results>(value)
            .unwrap()
            .into()
    }

    #[test]
    fn both_modes_fill_the_same_page_and_links_with_their_own_identity() {
        let counts = json!({"accepted":1,"opened":1,"clicked":0,"submitted":0,"reported":0});
        let named = results(json!({
            "reporting_mode":"identified",
            "recipients":[{"id":9,"email":"ada@example.test","name":" Ada ","delivery":"accepted","counts":counts}],
            "events":[{"client":null,"edited":true,"id":4,"recipient_id":9,"email":"ada@example.test",
                "time":"2026-01-01T00:00:00Z","kind":{"type":"known","value":"email_opened"},"source":"public",
                "password_present":null,"username_present":null}]
        }));
        let hidden = results(json!({
            "reporting_mode":"pseudonymous",
            "participants":[{"participant":{"reference":REFERENCE,"number":1,"label":"participant-1@pseudonymous.invalid"},"delivery":"accepted","counts":counts}],
            "events":[{"edited":true,"id":4,"participant":null,
                "time":"2026-01-01T00:00:00Z","kind":{"type":"known","value":"email_opened"},"source":"public",
                "password_present":null,"username_present":null}]
        }));
        for (page, mode, selector, label, name) in [
            (&named, Mode::Identified, "9", "ada@example.test", "Ada"),
            (
                &hidden,
                Mode::Pseudonymous,
                REFERENCE,
                "participant-1@pseudonymous.invalid",
                "",
            ),
        ] {
            assert_eq!((page.mode, page.id), (mode, 7));
            let person = &page.people[0];
            assert_eq!(
                (&*person.selector, &*person.label, &*person.name),
                (selector, label, name)
            );
            assert_eq!(person.counts.opened, 1);
            assert!(page.events[0].edited && page.events[0].client.is_none());
            // The default column is one the server sorts this mode by.
            let sort = serde_json::from_value::<ruphish_domain::reporting::RecipientSort>(json!(
                identity_column(mode)
            ));
            assert!(sort.is_ok());
        }
    }

    #[test]
    fn a_person_is_selected_through_the_filter_of_their_own_form() {
        let recipient = person_filter("9").unwrap();
        assert_eq!(
            (recipient.recipient, recipient.participant),
            (Some(9), None)
        );
        // Digits alone still form a reference at full length.
        let participant = person_filter(REFERENCE).unwrap();
        assert_eq!(
            (participant.recipient, participant.participant.as_deref()),
            (None, Some(REFERENCE))
        );
        for invalid in ["", "0", "-1", "ada@example.test", "9,2"] {
            assert!(person_filter(invalid).is_none(), "{invalid}");
        }

        let mut filter = Filter::default();
        for selected in [vec!["2", "9"], vec![REFERENCE], vec![]] {
            let selected = selected.into_iter().map(str::to_owned).collect::<Vec<_>>();
            select_people(&mut filter, &selected);
            assert_eq!(selected_people(&filter), selected);
            assert!(filter.recipients.is_empty() || filter.participants.is_empty());
        }
    }
}
