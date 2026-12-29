//! Campaign transactions and durable execution interfaces.

pub mod deadline;
pub mod directory;
pub mod drafts;
pub mod idempotency;
pub mod preparation;

use crate::{
    auth::Identity,
    delivery::MessageInput,
    reporting::{Mode, ParticipantId, ParticipantReference, ParticipantView},
    resources::{Error, Resource},
};
pub use ruphish_domain::campaign::*;

/// Shared resource identity and optional reviewed revision.
#[derive(Clone, Default)]
pub struct Selection {
    /// Persistent resource identity; zero is an incomplete selection.
    pub id: i64,
    /// Reviewed modification timestamp, checked again in the launch transaction.
    pub revision: Option<String>,
}
/// Open tracking and destination choices resolved once per campaign.
#[derive(Clone)]
pub struct Overrides {
    /// Whether email-open observations are enabled for this campaign.
    pub track_opens: bool,
    /// Explicit empty string clears the default redirect.
    pub redirect_url: Option<String>,
    /// Selected shared learning page; custom redirect must be empty when present.
    pub learning_page_id: Option<i64>,
}
impl Default for Overrides {
    fn default() -> Self {
        Self {
            track_opens: true,
            redirect_url: None,
            learning_page_id: None,
        }
    }
}

/// Normalized campaign input, with no caller-controlled ownership or result IDs.
#[derive(Clone, Default)]
pub struct Create {
    /// Reviewed learning content revision, checked at launch when selected.
    pub learning_revision: Option<String>,
    /// Human-readable campaign name; duplicates remain allowed.
    pub name: String,
    /// Ordered group selections establish duplicate precedence.
    pub groups: Vec<Selection>,
    /// Email content selection.
    pub template: Selection,
    /// Landing-page selection.
    pub page: Selection,
    /// Transport selection.
    pub profile: Selection,
    /// Public URL template.
    pub url: String,
    /// Resolved launch, distribution end and sending hours.
    pub schedule: Schedule,
    /// Optional campaign capture/redirect overrides.
    pub policy: Overrides,
    /// Caller-scoped launch key and canonical request digest.
    pub idempotency: Option<(String, String)>,
    /// Reporting identity mode, fixed with the audience.
    pub reporting: Mode,
}
/// Immutable selection metadata retained after consuming a group's recipients.
pub struct PreparedGroup {
    /// Reviewed configuration revision.
    pub revision: i64,
    /// Owned group identity.
    pub id: i64,
    /// Display name at preparation time.
    pub name: String,
    /// Revision checked in the selection transaction.
    pub modified_date: String,
    /// Original row count, including duplicates, for review totals.
    pub recipient_count: usize,
}

/// Resolved, reviewable resource input and unique audience.
pub struct Prepared {
    /// Selected learning content in the same selection transaction.
    pub learning: Option<Resource>,
    /// Verified domain resolved in the same resource-selection transaction.
    pub domain_id: i64,
    /// Number of overlapping entries whose recipient attributes conflict.
    pub conflict_count: usize,
    /// First one hundred conflicting pairs, with retained attributes first.
    pub conflicts: Vec<(crate::resources::Recipient, crate::resources::Recipient)>,
    /// Group metadata in selection order; audience rows have one owner below.
    pub groups: Vec<PreparedGroup>,
    /// Resolved email template.
    pub template: Resource,
    /// Resolved landing page.
    pub page: Resource,
    /// Resolved sending profile.
    pub profile: Resource,
    /// Actual unique recipients in first-encounter order.
    pub recipients: Vec<crate::resources::Recipient>,
    /// Effective campaign settings, independent of later page changes.
    pub policy: InteractionPolicy,
    /// Effective first due time.
    pub launch: i64,
}
/// Campaign participant with its delivery; status and dates are derived by [`Campaign::progress`].
pub struct Participant {
    /// Stored identity, linking events to their participant.
    pub id: ParticipantId,
    /// Who the campaign shows.
    pub view: ParticipantView,
    /// Job position; empty when unknown or pseudonymous.
    pub position: String,
    /// Current state of the participant's delivery, the only delivery authority.
    pub delivery: DeliveryState,
    /// Scheduled, next or last delivery time in UTC seconds.
    pub due: i64,
}
/// One audience member's Gophish-compatible progress, derived from its delivery and recorded
/// events.
pub struct Progress {
    /// Current state of the member's delivery.
    pub delivery: DeliveryState,
    /// Engagement evidence from the member's events.
    pub evidence: ruphish_domain::reporting::Observations,
    /// Legacy result status from [`recipient_status`].
    pub status: &'static str,
    /// Delivery due time in UTC seconds.
    pub send_date: i64,
    /// Latest recorded event of the member in UTC seconds, or the campaign creation time.
    pub modified_date: Option<i64>,
}
/// Committed campaign history, with string-encoded legacy detail JSON.
pub struct Event {
    /// Stored participant; none for campaign-wide events and unmatched imported history.
    pub participant: Option<ParticipantId>,
    /// Who the campaign shows for this event; none for campaign-wide events.
    pub view: Option<ParticipantView>,
    /// Coarse request categories; absent when unobserved or pseudonymous.
    pub client: Option<ruphish_domain::events::client_info::Info>,
    /// Stable internal cursor.
    pub id: i64,
    /// Event time.
    pub time: String,
    /// Legacy event name.
    pub message: String,
    /// Legacy string-encoded JSON.
    pub details: String,
}
/// Shared campaign with frozen authored content and immutable audience.
pub struct Campaign {
    /// Server-assigned creator and last-editor attribution.
    pub attribution: ruphish_domain::attribution::Attribution,

    /// Current shared source groups of an identified campaign, if provenance was recorded at
    /// creation; group membership is identity, so a pseudonymous campaign never loads them.
    pub groups: Vec<Resource>,
    /// Campaign identifier.
    pub id: i64,
    /// Display name.
    pub name: String,
    /// Lifecycle; finishing SMTP work does not complete the campaign.
    pub status: CampaignStatus,
    /// Creation timestamp.
    pub created: String,
    /// Launch timestamp.
    pub launch: String,
    /// Initial distribution end or Go zero time.
    pub send_by: String,
    /// Planned completion in UTC seconds. It never means that the campaign has completed.
    pub complete_by: Option<i64>,
    /// Conditional-write revision, advanced only by operator edits after launch.
    pub revision: i64,
    /// Explicit completion timestamp or Go zero time.
    pub completed: String,
    /// Public URL template.
    pub url: String,
    /// Frozen authored resources; transport settings and credentials are not historical content.
    pub resources: Vec<Resource>,
    /// How the campaign refers to its participants.
    pub reporting: Mode,
    /// Audience in label order.
    pub participants: Vec<Participant>,
    /// Ordered committed history.
    pub events: Vec<Event>,
    /// Weekly sending hours fixed at launch.
    pub working_hours: Option<working_hours::WorkingHours>,
    /// Effective immutable capture defaults/overrides.
    pub policy: Option<InteractionPolicy>,
}
impl Campaign {
    /// Each participant's progress from its delivery and recorded events, the only authorities
    /// for delivery and engagement. Unmatched imported history remains unassigned, as in analysis.
    pub fn progress(&self, now: i64) -> std::collections::HashMap<ParticipantId, Progress> {
        let created = crate::datetime::parse_stored(&self.created)
            .ok()
            .map(|time| time.as_second());
        let mut history: std::collections::HashMap<ParticipantId, Recorded> =
            std::collections::HashMap::new();
        for event in &self.events {
            let Some(participant) = event.participant else {
                continue;
            };
            let recorded = history.entry(participant).or_default();
            recorded.evidence.record(&event.message, false);
            if let Ok(time) = crate::datetime::parse_stored(&event.time) {
                recorded.latest = recorded.latest.max(Some(time.as_second()));
            }
        }
        self.participants
            .iter()
            .map(|p| {
                let recorded = history.remove(&p.id).unwrap_or_default();
                (
                    p.id,
                    Progress {
                        status: recipient_status(p.delivery, p.due, now, &recorded.evidence),
                        delivery: p.delivery,
                        evidence: recorded.evidence,
                        send_date: p.due,
                        modified_date: recipient_modified(recorded.latest, created),
                    },
                )
            })
            .collect()
    }
}
/// Summary counts derived from the same evidence as each recipient's progress.
pub fn progression(progress: &std::collections::HashMap<ParticipantId, Progress>) -> [i64; 5] {
    let mut summary = ruphish_domain::reporting::Progression::default();
    for recipient in progress.values() {
        summary.include(recipient.evidence, 1);
    }
    summary.counts
}
/// What one audience member's events record.
#[derive(Default)]
struct Recorded {
    evidence: ruphish_domain::reporting::Observations,
    latest: Option<i64>,
}
/// One current queue owner, invalidated by generation change or cancellation.
pub struct Claim {
    /// Persistent result ID, never the opaque external RID.
    pub result_id: i64,
    /// Campaign being executed.
    pub campaign_id: i64,
    /// Sending profile that delivers it.
    pub profile_id: i64,
    /// Unique generation for conditional writes.
    pub generation: i64,
    /// Content and transport revisions used for composition; live transport is rechecked before submission.
    pub revisions: [String; 2],
    /// Fully resolved coherent message input.
    pub message: MessageInput,
}
/// Which deliveries of a campaign a read returns.
pub enum DeliverySelection {
    /// The ones after this stored participant position, in that order; zero starts.
    After(i64),
    /// A page of a chosen order.
    Sorted(ruphish_domain::pagination::SortedPage<ruphish_domain::pagination::DeliverySort>),
    /// One participant's delivery.
    Participant(ParticipantReference),
}
/// Bounded delivery rows with operational counts, independent of legacy engagement.
pub struct DeliveryView {
    /// Selection-bound continuation for explicit sorted queries.
    pub next_cursor: Option<String>,
    /// Cursor for another page only when additional rows exist.
    pub next_after: Option<i64>,
    /// Compact campaign metadata; does not load bodies or legacy result arrays.
    pub campaign: CampaignHeader,
    /// State/count pairs over the whole campaign.
    pub counts: Vec<(DeliveryState, i64)>,
    /// Requested bounded page, in stored participant order unless sorted.
    pub items: Vec<DeliveryItem>,
}
/// Bounded campaign metadata with an evidence-based continuation cursor.
pub struct CampaignOverview {
    /// Requested page in campaign-ID order.
    pub items: Vec<CampaignHeader>,
    /// Last returned ID, only when another row exists.
    pub next_after: Option<i64>,
}
/// Metadata for campaign navigation, separate from the full legacy representation.
pub struct CampaignHeader {
    /// Server-assigned creator and last-editor attribution.
    pub attribution: ruphish_domain::attribution::Attribution,

    /// Bound domain resource, absent for an unsupported legacy origin.
    pub domain_id: Option<i64>,
    /// Current delivery eligibility failure; absent when evidence is current.
    pub domain_block: Option<String>,
    /// Persistent identifier.
    pub id: i64,
    /// Display name.
    pub name: String,
    /// How this campaign's reporting refers to its participants.
    pub reporting: Mode,
    /// Lifecycle state.
    pub status: CampaignStatus,
    /// Initial launch timestamp.
    pub launch: String,
    /// Initial distribution end, or Go zero time when unset.
    pub send_by: String,
    /// Planned completion in UTC seconds. It never means that the campaign has completed.
    pub complete_by: Option<i64>,
    /// Actual completion, or Go zero time while unfinished.
    pub completed: String,
    /// Conditional-write revision, advanced only by operator edits after launch.
    pub revision: i64,
    /// Configured public campaign URL.
    pub url: String,
    /// Referenced email template, without content or attachments.
    pub template: CampaignResource,
    /// Referenced landing page, without authored content.
    pub page: CampaignResource,
    /// Referenced sending profile, without connection credentials.
    pub profile: CampaignResource,
    /// Current subject expression, before recipient-specific rendering.
    pub subject: Option<String>,
    /// Configured profile sender, including any display name.
    pub profile_sender: Option<String>,
    /// Optional current template sender override; not a rendered per-recipient address.
    pub template_sender: Option<String>,
    /// Recipient count including migrated historical results.
    pub total: i64,
    /// Weekly sending hours fixed at launch.
    pub working_hours: Option<working_hours::WorkingHours>,
    /// Effective event-only tracking and redirect policy.
    pub policy: Option<InteractionPolicy>,
}
/// Resource identity preserves missing references without exposing another owner's data.
pub struct CampaignResource {
    /// Saved resource ID, including a missing legacy reference.
    pub id: i64,
    /// Current shared resource name; absent if the resource is unavailable.
    pub name: Option<String>,
}
/// One participant's transport attempts. It never contains engagement, which reporting presents.
pub struct AttemptHistory {
    /// The requested participant.
    pub participant: ParticipantReference,
    /// Most recent attempts, descending by generation.
    pub attempts: Vec<Attempt>,
    /// Exclusive upper bound for an older page of attempts.
    pub next_attempt: Option<i64>,
}
/// One participant's delivery state and committed transport history.
pub struct DeliveryItem {
    /// Total persisted attempts, independent of the bounded inline attempt list.
    pub attempt_count: i64,
    /// Stored participant identity, for pagination.
    pub id: i64,
    /// Who the campaign shows.
    pub participant: ParticipantView,
    /// Delivery state, separate from campaign lifecycle and engagement.
    pub state: DeliveryState,
    /// Next or last due UTC seconds.
    pub due: i64,
    /// Automatic retries consumed.
    pub retries: i64,
    /// Conditional mutation generation.
    pub generation: i64,
    /// Safe machine-readable reason.
    pub code: String,
    /// Chronological protocol attempts.
    pub attempts: Vec<Attempt>,
}
/// Transport evidence without bodies, credentials or raw peer responses.
pub struct Attempt {
    /// Conditional attempt generation.
    pub generation: i64,
    /// Started UTC seconds.
    pub started: i64,
    /// Ended UTC seconds, if known.
    pub finished: Option<i64>,
    /// Current or terminal attempt state.
    pub state: AttemptState,
    /// Last protocol phase.
    pub stage: String,
    /// Explicit peer response code.
    pub smtp_code: Option<i64>,
    /// Message-ID for mail-server reconciliation; none when pseudonymous, because the mail server
    /// links it to the address.
    pub message_id: Option<String>,
}
/// Seconds for which a claim belongs to its worker without a renewal. A crashed worker blocks its
/// sending profile for this long; a living one must renew within it, however busy the database is.
pub const LEASE: i64 = 90;
/// Persistence owns atomic claims, cancellation and outcome/event writes.
#[async_trait::async_trait]
pub trait Queue: Send + Sync {
    /// Release only unarmed preparation, without consuming a retry.
    async fn release(&self, claim: &Claim, now: i64) -> Result<bool, Error>;
    /// Recover expired work and claim at most one eligible delivery, except through the
    /// `waiting` sending profiles.
    async fn claim(&self, now: i64, waiting: &[i64]) -> Result<Option<Claim>, Error>;
    /// Extend the lease of a claim that is still being processed. False once another worker
    /// recovered it: the lost claim is never extended.
    async fn renew(&self, claim: &Claim, now: i64) -> Result<bool, Error>;
    /// Fence the current claim and persist submission before transmitting content.
    async fn arm(&self, claim: &Claim, now: i64) -> Result<bool, Error>;
    /// Atomically finalize only the matching generation; no SMTP retry on DB error.
    async fn finish(
        &self,
        claim: &Claim,
        outcome: Result<(), DeliveryFailure>,
        now: i64,
    ) -> Result<(), Error>;
}
/// Owner-authorized campaign transaction boundary.
#[async_trait::async_trait]
pub trait Repository: drafts::Repository + crate::event_edit::Repository + Send + Sync {
    /// Shared campaign context without recipient arrays, content or secrets.
    async fn header(&self, caller: Identity, id: i64) -> Result<CampaignHeader, Error>;
    /// Bounded metadata for the UI without content, secrets or event payloads.
    async fn overview(
        &self,
        caller: Identity,
        after: i64,
        limit: i64,
    ) -> Result<CampaignOverview, Error> {
        self.overview_filtered(caller, after, limit, None).await
    }
    /// Unified shared management list, filtered before a single page is selected.
    async fn directory(
        &self,
        caller: Identity,
        filter: directory::Filter,
        after: directory::Cursor,
        limit: i64,
    ) -> Result<directory::Page, Error>;
    /// Execution-only overview with an optional lifecycle filter.
    async fn overview_filtered(
        &self,
        caller: Identity,
        after: i64,
        limit: i64,
        completed: Option<bool>,
    ) -> Result<CampaignOverview, Error>;
    /// Resolve a named-zone local time using iCalendar-compatible rules:
    /// first occurrence in a fold, forward by the transition duration in a gap.
    fn resolve_time(&self, local: &str, zone: &str) -> Result<i64, Error> {
        crate::datetime::resolve_local(local, zone)
            .map(|date| date.as_second())
            .map_err(|error| Error::Invalid(error.to_string()))
    }
    /// Resolve resources and schedule without side effects.
    async fn prepare(&self, caller: Identity, input: &Create, now: i64) -> Result<Prepared, Error>;
    /// Commit the complete campaign or replay its existing idempotent launch.
    async fn create(
        &self,
        caller: Identity,
        input: Create,
        now: i64,
    ) -> Result<crate::attribution::Saved<Campaign>, Error>;
    /// Read current campaign state within ownership.
    async fn get(&self, caller: Identity, id: i64) -> Result<Campaign, Error>;
    /// List shared campaigns in stable order.
    async fn list(&self, caller: Identity) -> Result<Vec<Campaign>, Error>;
    /// Stop future execution and preserve history and first completion time.
    async fn complete(&self, caller: Identity, id: i64, now: i64) -> Result<(), Error>;
    /// Move or remove the completion deadline of an unfinished campaign at its expected revision.
    async fn set_completion_deadline(
        &self,
        caller: Identity,
        id: i64,
        revision: Option<i64>,
        complete_by: Option<i64>,
        now: i64,
    ) -> Result<crate::attribution::Saved<CampaignHeader>, Error>;
    /// Remove campaign history and fence in-flight writers in the same transaction.
    async fn delete(&self, caller: Identity, id: i64) -> Result<(), Error>;
    /// Read bounded delivery history after current authorization and ownership checks.
    async fn deliveries(
        &self,
        caller: Identity,
        id: i64,
        after: i64,
        limit: i64,
    ) -> Result<DeliveryView, Error> {
        self.select_deliveries(caller, id, DeliverySelection::After(after), limit)
            .await
    }
    /// Read the deliveries `selection` names after the same checks.
    async fn select_deliveries(
        &self,
        caller: Identity,
        id: i64,
        selection: DeliverySelection,
        limit: i64,
    ) -> Result<DeliveryView, Error>;
    /// Read one participant's transport attempts after authorization, bounded to 100 items.
    async fn delivery_attempts(
        &self,
        caller: Identity,
        campaign: i64,
        participant: &ParticipantReference,
        before: Option<i64>,
    ) -> Result<AttemptHistory, Error>;
    /// Retry known failure, or explicitly reconcile uncertainty, using current generation.
    async fn resolve(
        &self,
        caller: Identity,
        campaign: i64,
        participant: &ParticipantReference,
        generation: i64,
        action: &str,
        now: i64,
    ) -> Result<(), Error>;
}

/// Campaign persistence capabilities supplied together by a database provider.
pub trait Store: Repository + Queue + deadline::Completion {}
impl<T: Repository + Queue + deadline::Completion> Store for T {}
