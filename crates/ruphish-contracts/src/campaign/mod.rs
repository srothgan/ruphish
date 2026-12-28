//! Typed campaign commands shared by browser and programmable clients.

pub mod details;
pub mod reads;
pub mod request;
pub mod workflow;

use crate::common::Timestamp;
use serde::{Deserialize, Serialize};

/// Shared resource identity, optionally bound to a reviewed revision.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedResource {
    /// Shared persistent resource ID.
    pub id: i64,
    /// Revision shown during review, if already reviewed.
    pub revision: Option<String>,
}
/// Ordered audience and content selections for preparation and execution.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selections {
    /// Ordered audience collections.
    pub groups: Vec<ReviewedResource>,
    /// Email content.
    pub template: ReviewedResource,
    /// Landing page.
    pub page: ReviewedResource,
    /// Sending profile.
    pub smtp: ReviewedResource,
}
/// Open tracking and post-submission destination choices.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(default)]
pub struct Policy {
    /// Whether email-open observations are enabled for this campaign.
    pub track_opens: bool,
    /// Post-submission redirect override.
    pub redirect_url: Option<String>,
    /// Selected shared learning page; custom redirect must be empty when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub learning_page_id: Option<i64>,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            track_opens: true,
            redirect_url: None,
            learning_page_id: None,
        }
    }
}

/// Local time entry resolved authoritatively on the server.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(default)]
pub struct LocalTime {
    /// Civil date/time without an offset.
    pub local: String,
    /// IANA time-zone name.
    pub time_zone: String,
}
/// Campaign input shared by preparation, creation and test sends.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Create {
    /// Reviewed learning content revision, when a learning page is selected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub learning_revision: Option<String>,
    /// Campaign display name.
    pub name: String,
    /// Public URL template.
    pub url: String,
    /// Shared resource IDs and optional reviewed revisions.
    pub selection: Selections,
    /// UTC or offset launch; exclusive with launch_local. Both absent means now.
    pub launch_date: Option<Timestamp>,
    /// UTC or offset distribution end; exclusive with send_by_local.
    pub send_by_date: Option<Timestamp>,
    /// Optional open tracking and destination choices.
    pub policy: Option<Policy>,
    /// Named-zone launch input; exclusive with launch_date.
    pub launch_local: Option<LocalTime>,
    /// Named-zone distribution end; exclusive with send_by_date.
    pub send_by_local: Option<LocalTime>,
    /// UTC or offset completion deadline; exclusive with complete_by_local.
    #[serde(default)]
    pub complete_by_date: Option<Timestamp>,
    /// Named-zone completion deadline; exclusive with complete_by_date.
    #[serde(default)]
    pub complete_by_local: Option<LocalTime>,
    /// Optional weekly sending hours, fixed after launch; omitted or null permits any time.
    #[serde(default)]
    pub working_hours: Option<ruphish_domain::campaign::working_hours::Definition>,
    /// How results refer to participants; identified when omitted, fixed after launch.
    #[serde(default)]
    pub reporting_mode: ruphish_domain::reporting::Mode,
}

/// Move the completion deadline of an unfinished campaign; exactly one form is required.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CompletionDeadline {
    /// UTC or offset instant.
    pub complete_by_date: Option<Timestamp>,
    /// Named-zone local time.
    pub complete_by_local: Option<LocalTime>,
}

/// Launch an unchanged saved draft using the same campaign input as preparation.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchDraft {
    /// Saved draft revision reviewed by the caller.
    pub revision: i64,
    /// Reviewed campaign command.
    pub campaign: Create,
}

/// Send a reviewed campaign sample to one administrator-selected recipient.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Test {
    /// Reviewed campaign command.
    pub campaign: Create,
    /// Test recipient mailbox.
    pub email: String,
}

impl From<&crate::campaign::workflow::Selection<crate::campaign::workflow::ReviewedResource>>
    for Selections
{
    fn from(
        value: &crate::campaign::workflow::Selection<crate::campaign::workflow::ReviewedResource>,
    ) -> Self {
        let selected = |resource: &crate::campaign::workflow::ReviewedResource| ReviewedResource {
            id: resource.id,
            revision: Some(resource.revision.clone()),
        };
        Self {
            groups: value.groups.iter().map(selected).collect(),
            template: selected(&value.template),
            page: selected(&value.page),
            smtp: selected(&value.smtp),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn open_tracking_defaults_on_but_false_is_preserved_and_null_is_invalid() {
        assert!(Policy::default().track_opens);
        assert!(serde_json::from_str::<Policy>("{}").unwrap().track_opens);
        let policy: Policy = serde_json::from_str(r#"{"track_opens":false}"#).unwrap();
        assert!(!policy.track_opens);
        assert_eq!(serde_json::to_value(policy).unwrap()["track_opens"], false);
        assert!(serde_json::from_str::<Policy>(r#"{"track_opens":null}"#).is_err());
    }
}
