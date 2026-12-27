//! Authorized reporting snapshots and integration boundaries.
use crate::{auth::Identity, resources::Error};
/// Canonical identities shared by reporting boundaries.
pub use ruphish_domain::{
    campaign::{CampaignStatus, DeliveryState},
    events::{Kind, RecordedKind},
    reporting::{
        CampaignId, Mode, Observations, ParticipantId, ParticipantReference, ParticipantView,
        RecipientId, RecipientSort, Source,
    },
};

/// A campaign participant's stored identity, as the storage provider resolved it from the
/// recipient association. An operation on a recipient resolves it once and uses it for every
/// write, so it never addresses the participant through the audience row again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Participant {
    campaign: CampaignId,
    id: ParticipantId,
}
impl Participant {
    /// The participant `id` of `campaign`, read from the recipient association.
    pub const fn resolved(campaign: CampaignId, id: ParticipantId) -> Self {
        Self { campaign, id }
    }
    /// Owning campaign.
    pub const fn campaign(self) -> CampaignId {
        self.campaign
    }
    /// Stored participant identity.
    pub const fn id(self) -> ParticipantId {
        self.id
    }
}

/// One query owns filter semantics across tables, charts and exports.
#[derive(Clone)]
pub struct Filter {
    /// Exact participant of the campaign.
    pub participant: Option<ParticipantReference>,
    /// Selected participants, intersected with the single-participant filter.
    pub participants: Vec<ParticipantReference>,
    /// Inclusive UTC Unix seconds.
    pub from: Option<i64>,
    /// Exclusive UTC Unix seconds.
    pub until: Option<i64>,
    /// Select recipients with any of these event types in the time/source scope.
    /// Retain all scoped event types for those recipients; empty means no event selection.
    pub event: Vec<ruphish_domain::events::Kind>,
    /// Case-insensitive substring of the label or name the campaign shows, or a whole reference.
    pub search: String,
    /// Report source, or no restriction.
    pub source: Option<Source>,
    /// Event ordering before pagination.
    pub event_sort: ruphish_domain::reporting::EventSort,
    /// Event direction, independent of recipient ordering.
    pub event_order: ruphish_domain::reporting::SortDirection,
    /// Participant ordering before pagination.
    pub sort: RecipientSort,
    /// Sort direction; equal values are always in label order.
    pub order: ruphish_domain::reporting::SortDirection,
    /// Pagination offset, bounded at the boundary.
    pub offset: usize,
    /// Requested rows (1..200).
    pub limit: usize,
}
impl Filter {
    /// Validate query bounds shared by every provider before opening a snapshot.
    pub fn validate(&self) -> Result<(), Error> {
        if !ruphish_domain::reporting::valid_window(self.from, self.until, self.limit)
            || self.offset > 1_000_000
            || self.search.len() > 256
            || self.participants.len() > 200
        {
            return Err(Error::Invalid("analysis_invalid_filter".into()));
        }
        Ok(())
    }
}
impl Default for Filter {
    fn default() -> Self {
        Self {
            participant: None,
            participants: Vec::new(),
            from: None,
            until: None,
            event: Vec::new(),
            search: String::new(),
            source: None,
            offset: 0,
            limit: 0,
            sort: Default::default(),
            order: Default::default(),
            event_sort: Default::default(),
            event_order: ruphish_domain::reporting::SortDirection::Desc,
        }
    }
}
/// Safe event data; no arbitrary payload or network identity.
#[derive(Clone)]
pub struct Event {
    /// Who the event belongs to; none for campaign-wide events.
    pub participant: Option<ParticipantView>,
    /// Coarse request categories; absent when unobserved or pseudonymous.
    pub client: Option<ruphish_domain::events::client_info::Info>,
    /// Whether an operator has changed the event values since creation.
    pub edited: bool,
    /// Durable event identity.
    pub id: i64,
    /// Normalized UTC timestamp.
    pub time: String,
    /// Recognized event name, or historical event name.
    pub kind: RecordedKind,
    /// Provenance of the observation.
    pub source: Source,
    /// Presence only; absence is distinct from false.
    pub password_present: Option<bool>,
    /// Username presence, when explicitly recorded; never inferred.
    pub username_present: Option<bool>,
}
/// One reported participant, with delivery and observations kept separate.
#[derive(Clone)]
pub struct Recipient {
    /// Who the row belongs to.
    pub participant: ParticipantView,
    /// Job position; empty when unknown or pseudonymous.
    pub position: String,
    /// Delivery due time in UTC seconds: scheduled, next retry, or last outcome.
    pub send_date: i64,
    /// Latest recorded event in UTC seconds, or the campaign creation time; independent of
    /// the selected event window.
    pub modified_date: Option<i64>,
    /// Current transport outcome, not inferred from engagement.
    pub delivery: DeliveryState,
    /// Counts in the selected window: accepted, opened, clicked, submitted, reported.
    pub counts: [i64; 5],
}
/// Time-bucketed observed event counts.
pub struct Bucket {
    /// UTC bucket start.
    pub time: i64,
    /// Accepted, opened, clicked, submitted and reported observations.
    pub counts: [i64; 5],
}
/// Consistent authorized snapshot, with bounded table pages.
pub struct Analysis {
    /// Whether this campaign collects email-open observations.
    pub track_opens: bool,
    /// First observed UTC second per metric, before pagination; absent without valid evidence.
    pub first_observed: [Option<i64>; 5],
    /// Latest observed UTC second per metric, before pagination.
    pub last_observed: [Option<i64>; 5],

    /// Campaign identifier.
    pub id: i64,
    /// Campaign display name.
    pub name: String,
    /// How the campaign refers to its participants.
    pub mode: Mode,
    /// Lifecycle state.
    pub status: CampaignStatus,
    /// Snapshot time in UTC Unix seconds.
    pub as_of: i64,
    /// Campaign audience, before filters.
    pub audience: i64,
    /// Distinct recipients for each observed event type in this filter.
    pub unique: [i64; 5],
    /// Cumulative distinct-recipient progression from matching observations.
    /// Separate from raw unique counts, totals, chart buckets and exports.
    pub progression: [i64; 5],
    /// Recorded event totals for each observed event type.
    pub totals: [i64; 5],
    /// Matching participants, before pagination.
    pub recipient_total: i64,
    /// Matching events, before pagination.
    pub event_total: i64,
    /// Current participant page.
    pub participants: Vec<Recipient>,
    /// Current event page.
    pub events: Vec<Event>,
    /// Bounded chart buckets.
    pub buckets: Vec<Bucket>,
    /// Cumulative distinct participants per action in the selected window.
    pub participant_buckets: Vec<Bucket>,
    /// Width of each chart interval in seconds, always a whole number of minutes.
    pub bucket_seconds: i64,
}
/// Generated download with bounded materialization, independent of a live SQL connection.
pub struct Download {
    /// Fixed safe media type.
    pub content_type: &'static str,
    /// Fixed safe file extension.
    pub extension: &'static str,
    /// Generated bytes; enforced export limits bound allocation.
    pub bytes: Vec<u8>,
}
#[async_trait::async_trait]
/// Reporting persistence and export use cases.
pub trait Repository: Send + Sync {
    /// Read observed metrics and bounded rows under one authorized snapshot.
    async fn analysis(&self, caller: Identity, id: i64, filter: Filter) -> Result<Analysis, Error>;
    /// Export a consistent authorized snapshot, never a client-provided dataset.
    async fn export(
        &self,
        caller: Identity,
        id: i64,
        filter: Filter,
        format: &str,
        scope: &str,
    ) -> Result<Download, Error>;
}

/// Provider-owned consistent read; materialization limits apply before returning data.
#[async_trait::async_trait]
pub trait Snapshots: Send + Sync {
    /// Load an authorized analysis, expanding rows only for a bounded export.
    async fn snapshot(
        &self,
        caller: Identity,
        id: i64,
        filter: &Filter,
        export: bool,
    ) -> Result<Analysis, Error>;
}

/// Shared ordering direction exposed to application consumers.
pub use ruphish_domain::reporting::SortDirection;
