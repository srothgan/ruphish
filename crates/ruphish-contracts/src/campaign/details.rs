//! Complete campaign, result and summary response contracts.
use crate::nullable;
use crate::resources::details as resource;
use ruphish_domain::reporting::{Mode, ParticipantView};
use serde::{Deserialize, Serialize};

/// Campaign identity, lifecycle and preserved schedule metadata.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Metadata {
    /// Server-assigned creator and last-editor attribution.
    #[serde(flatten)]
    pub attribution: crate::attribution::Attribution,

    /// Whether this campaign collects email-open observations.
    pub track_opens: bool,
    /// Execution identity.
    pub id: i64,
    /// Display name.
    pub name: String,
    /// Campaign lifecycle.
    pub status: ruphish_domain::campaign::CampaignStatus,
    /// Creation timestamp, or explicitly unknown.
    #[serde(deserialize_with = "nullable")]
    pub created_date: Option<String>,
    /// Launch timestamp, or explicitly unknown.
    #[serde(deserialize_with = "nullable")]
    pub launch_date: Option<String>,
    /// Distribution end, or no deadline.
    #[serde(deserialize_with = "nullable")]
    pub send_by_date: Option<String>,
    /// Planned completion; null without a deadline. Status and completion time show actual completion.
    #[serde(deserialize_with = "nullable")]
    pub complete_by_date: Option<String>,
    /// Revision required to change the completion deadline.
    pub revision: i64,
    /// Completion timestamp, or not completed.
    #[serde(deserialize_with = "nullable")]
    pub completed_date: Option<String>,
}

/// Frozen authored resources and the immutable campaign audience.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Campaign {
    /// Shared execution metadata.
    #[serde(flatten)]
    pub metadata: Metadata,
    /// Public campaign URL.
    pub url: String,
    /// Frozen template; unavailable imported resources have explicit empty records.
    pub template: resource::Resource<resource::Template>,
    /// Frozen landing page.
    pub page: resource::Resource<resource::Page>,
    /// Frozen sender identity with current transport settings, never the stored password.
    pub smtp: resource::Resource<resource::Profile>,
    /// Weekly sending hours fixed at launch; null permits any time.
    #[serde(deserialize_with = "nullable")]
    pub working_hours: Option<ruphish_domain::campaign::working_hours::Definition>,
    /// How the campaign refers to its participants.
    pub reporting_mode: Mode,
    /// The immutable audience with its projected progress.
    pub participants: Vec<Participant>,
    /// Committed history; omitted when empty and in creation acknowledgements.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timeline: Vec<Event>,
    /// Source groups, supplied only when acknowledging the creation of an identified campaign.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<resource::Resource<resource::Group>>>,
}

/// One participant and its projected engagement status.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Participant {
    /// Who the campaign shows.
    pub participant: ParticipantView,
    /// Job position; empty when unknown or pseudonymous.
    pub position: String,
    /// Current engagement projection, distinct from delivery state.
    pub status: String,
    /// Independent reported flag.
    pub reported: bool,
    /// Scheduled send timestamp, or explicitly unknown.
    #[serde(deserialize_with = "nullable")]
    pub send_date: Option<String>,
    /// Last change, or explicitly unknown.
    #[serde(deserialize_with = "nullable")]
    pub modified_date: Option<String>,
}

/// Sanitized event history, retaining meaningful imported event names.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Event {
    /// Owning execution.
    pub campaign_id: i64,
    /// Who the campaign shows; none for campaign-wide events.
    #[serde(deserialize_with = "nullable")]
    pub participant: Option<ParticipantView>,
    /// Coarse request categories; null when unobserved or pseudonymous.
    pub client: Option<ruphish_domain::events::client_info::Info>,
    /// Recorded time, or explicitly unknown.
    #[serde(deserialize_with = "nullable")]
    pub time: Option<String>,
    /// Recorded event name.
    pub message: String,
    /// Sanitized string-encoded metadata; never participant-entered values.
    pub details: String,
}

/// Campaign-wide counts derived from the authoritative progression rules.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Counts {
    /// Audience size.
    pub total: usize,
    /// Recorded SMTP acceptances.
    pub sent: i64,
    /// Cumulative opens.
    pub opened: i64,
    /// Cumulative clicks.
    pub clicked: i64,
    /// Recorded submissions.
    pub submitted_data: i64,
    /// Independent reports.
    pub email_reported: i64,
    /// Failed recipients.
    pub error: usize,
}

/// One campaign summary without content or credential settings.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Summary {
    /// Execution metadata.
    #[serde(flatten)]
    pub metadata: Metadata,
    /// How this campaign's reporting refers to its participants.
    pub reporting_mode: Mode,
    /// Audience and progression counts.
    pub stats: Counts,
}

/// Shared campaign summaries.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Summaries {
    /// Number of returned campaigns.
    pub total: usize,
    /// Confirmed summaries, including a legitimate empty array.
    pub campaigns: Vec<Summary>,
}
