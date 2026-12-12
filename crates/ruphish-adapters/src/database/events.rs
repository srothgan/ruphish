//! The one event record every provider writer persists.
//!
//! Providers own only binding and identity retrieval; the stored columns, metadata
//! encoding, subject validation, publication rule and outbox statements are defined
//! here once. No provider uses database triggers for the outbox.
use ruphish_domain::{
    events::{DeliveryCode, Kind, Metadata, client_info::Info},
    reporting::Source,
};

/// Administrator reconciliation metadata; none for an action outside the closed schema.
pub(crate) fn reconciliation(action: &str, actor: i64) -> Option<Metadata> {
    Some(Metadata {
        action: Some(crate::participant_privacy::resolution(action)?),
        actor: Some(u64::try_from(actor).ok()?),
        ..Metadata::default()
    })
}

/// Delivery outcome metadata: a classified failure reason, or nothing on acceptance.
pub(crate) fn delivery(failure_code: Option<&str>) -> Metadata {
    Metadata {
        code: failure_code.and_then(crate::participant_privacy::delivery_code),
        ..Metadata::default()
    }
}

/// Metadata for a submission whose outcome was lost after the durable boundary.
pub(crate) fn outcome_unknown() -> Metadata {
    Metadata {
        code: Some(DeliveryCode::DeliveryOutcomeUnknown),
        ..Metadata::default()
    }
}

/// A new observation. A recipient event stores only the participant allocated for the
/// audience row; identity is resolved through the participant link when read.
pub(crate) struct NewEvent<'a> {
    /// Owning campaign; the write fails if it does not exist.
    pub(crate) campaign: i64,
    /// Audience row in the same campaign, or none for a campaign-wide event.
    pub(crate) recipient: Option<i64>,
    /// Stored UTC timestamp text.
    pub(crate) time: &'a str,
    /// Canonical observation kind.
    pub(crate) kind: Kind,
    /// Closed metadata; empty metadata is stored as an empty string.
    pub(crate) metadata: Metadata,
    /// Provenance; operator additions are never published to webhooks.
    pub(crate) source: Source,
    /// Coarse request categories for participant requests.
    pub(crate) client: Option<Info>,
    /// Operator request identity for idempotent additions.
    pub(crate) create_key: Option<&'a str>,
}

/// Encoded bind values in statement order.
pub(crate) struct Values<'a> {
    pub(crate) time: &'a str,
    pub(crate) kind: &'static str,
    pub(crate) metadata: String,
    pub(crate) source: &'static str,
    pub(crate) client: Option<String>,
    pub(crate) create_key: Option<&'a str>,
    /// Bound only for recipient events, before the campaign.
    pub(crate) recipient: Option<i64>,
    pub(crate) campaign: i64,
}

/// Recipient events reference only the participant allocated for the audience row of the
/// same campaign; a row without a participant cannot record observations.
const RECIPIENT: &str = "INSERT INTO events(campaign_id,time,kind,metadata,participant_id,source,client,create_key) SELECT p.campaign_id,?,?,?,p.id,?,?,? FROM ruphish_participant_recipients l JOIN ruphish_participants p ON p.id=l.participant_id WHERE l.result_id=? AND p.campaign_id=?";
const CAMPAIGN: &str = "INSERT INTO events(campaign_id,time,kind,metadata,source,client,create_key) SELECT c.id,?,?,?,?,?,? FROM campaigns c WHERE c.id=?";
/// One job per active webhook, while the feature is enabled, for one published event.
const OUTBOX: &str = "INSERT INTO ruphish_webhook_jobs(webhook_id,revision,event_id) SELECT w.id,s.revision,? FROM webhooks w JOIN ruphish_webhook_state s ON s.webhook_id=w.id WHERE w.is_active AND (SELECT webhooks_enabled FROM ruphish_settings WHERE id=1)";
/// A campaign's events with everything that belongs to them, children first.
const CAMPAIGN_REMOVAL: [&str; 4] = [
    "DELETE FROM ruphish_webhook_attempts WHERE job_id IN (SELECT j.id FROM ruphish_webhook_jobs j JOIN events e ON e.id=j.event_id WHERE e.campaign_id=?)",
    "DELETE FROM ruphish_webhook_jobs WHERE event_id IN (SELECT id FROM events WHERE campaign_id=?)",
    "DELETE FROM ruphish_legacy_event_attributions WHERE event_id IN (SELECT id FROM events WHERE campaign_id=?)",
    "DELETE FROM events WHERE campaign_id=?",
];

/// Enqueue statement binding one event identity.
pub(crate) fn outbox(postgres: bool) -> String {
    crate::sql::placeholders(OUTBOX, postgres)
}

/// Campaign event removal statements, each binding the campaign identity.
pub(crate) fn campaign_removal(postgres: bool) -> [String; 4] {
    CAMPAIGN_REMOVAL.map(|sql| crate::sql::placeholders(sql, postgres))
}

impl<'a> NewEvent<'a> {
    /// Insert statement for this subject; PostgreSQL numbers placeholders and returns the identity.
    pub(crate) fn statement(&self, postgres: bool) -> String {
        let sql = if self.recipient.is_some() {
            RECIPIENT
        } else {
            CAMPAIGN
        };
        let sql = crate::sql::placeholders(sql, postgres);
        if postgres {
            format!("{sql} RETURNING id")
        } else {
            sql
        }
    }

    /// Encode the closed representation before any statement runs.
    pub(crate) fn values(&self) -> Result<Values<'a>, sqlx::Error> {
        let encode = |error: serde_json::Error| sqlx::Error::Encode(Box::new(error));
        Ok(Values {
            time: self.time,
            kind: self.kind.key(),
            metadata: crate::participant_privacy::encode(&self.metadata).map_err(encode)?,
            source: self.source.as_str(),
            client: self
                .client
                .map(|client| serde_json::to_string(&client))
                .transpose()
                .map_err(encode)?,
            create_key: self.create_key,
            recipient: self.recipient,
            campaign: self.campaign,
        })
    }

    /// Whether the event enters the webhook outbox.
    pub(crate) fn published(&self) -> bool {
        self.source != Source::Operator
    }
}
