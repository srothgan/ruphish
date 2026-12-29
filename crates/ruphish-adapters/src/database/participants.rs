//! Campaign participants: who a created campaign shows, and the restricted recipient association.
//!
//! [`shown`] is the only place that decides what a campaign reveals about its audience: every
//! page, API, export and webhook of a created campaign selects from it. The other statements here
//! are the only ones that write, resolve or remove the association between a participant and the
//! audience row it was allocated for.
//! Every provider runs the one `repository!` implementation with its own connection type.
use ruphish_application::resources::{Error, Recipient};
use ruphish_domain::reporting::{Mode, ParticipantReference, ParticipantView, RecipientId};
use std::collections::{HashMap, HashSet};

/// Rows per launch insert. The widest row binds seven values; SQLite accepts 32,766 for one
/// statement, MySQL and PostgreSQL 65,535.
pub(crate) const BATCH: usize = 1000;
/// Stored IDs of a campaign's audience rows by their tracking identifier.
pub(crate) const AUDIENCE_IDS: &str = "SELECT r_id,id FROM results WHERE campaign_id=?";
/// Stored IDs of a campaign's participants by their reference.
pub(crate) const PARTICIPANT_IDS: &str =
    "SELECT reference,id FROM ruphish_participants WHERE campaign_id=?";
/// The participant of an audience row within one campaign, binding the result then the campaign.
pub(crate) const RESOLVE: &str = "SELECT l.participant_id FROM ruphish_participant_recipients l JOIN ruphish_participants p ON p.id=l.participant_id WHERE l.result_id=? AND p.campaign_id=?";
/// The participant and audience row a reference selects, binding the campaign then the reference.
pub(crate) const SELECT: &str = "SELECT p.id,l.result_id FROM ruphish_participants p JOIN ruphish_participant_recipients l ON l.participant_id=p.id WHERE p.campaign_id=? AND p.reference=?";

/// The participants of the campaign `campaign` (a placeholder or closed SQL expression) as a
/// derived table: stored `id`, `reference` and `result_id` for joining, then the `label`,
/// `name` and `position` the campaign shows. A pseudonymous campaign numbers its shuffled
/// participants and never reads the audience row. `number` orders those labels and is zero for
/// addresses.
pub(crate) fn shown(mode: Mode, campaign: &str) -> String {
    let (columns, audience) = match mode {
        Mode::Identified => (
            "0 AS number,COALESCE(r.email,'') AS label,TRIM(CONCAT(COALESCE(r.first_name,''),' ',COALESCE(r.last_name,''))) AS name,COALESCE(r.position,'') AS position",
            " JOIN results r ON r.id=l.result_id",
        ),
        Mode::Pseudonymous => (
            "row_number() OVER (ORDER BY p.id) AS number,CONCAT('participant-',row_number() OVER (ORDER BY p.id),'@pseudonymous.invalid') AS label,'' AS name,'' AS position",
            "",
        ),
    };
    format!(
        "(SELECT p.id,p.reference,l.result_id,{columns} FROM ruphish_participants p JOIN ruphish_participant_recipients l ON l.participant_id=p.id{audience} WHERE p.campaign_id={campaign})"
    )
}
/// The address of imported history that matched no single recipient, for an `events` row `e`.
pub(crate) const fn imported_address(mode: Mode) -> &'static str {
    match mode {
        Mode::Identified => {
            "(SELECT NULLIF(a.email,'') FROM ruphish_legacy_event_attributions a WHERE a.event_id=e.id)"
        }
        Mode::Pseudonymous => "NULL",
    }
}
/// The coarse client categories of an `events` row `e`.
pub(crate) const fn client(mode: Mode) -> &'static str {
    match mode {
        Mode::Identified => "e.client",
        Mode::Pseudonymous => "NULL",
    }
}
/// Identity columns of an `events` row `e` joined to its [`shown`] participant `s`.
pub(crate) fn event_columns(mode: Mode) -> String {
    format!(
        "e.participant_id,s.reference,COALESCE(s.label,{}) AS label,s.name,{} AS client",
        imported_address(mode),
        client(mode)
    )
}
/// A delivery attempt's message identifier: mail servers link it to the recipient address.
pub(crate) const fn message_id(mode: Mode) -> &'static str {
    match mode {
        Mode::Identified => "message_id",
        Mode::Pseudonymous => "NULL",
    }
}
/// The `reference`, `label` and `name` columns of [`shown`]; none for campaign-wide events.
/// A stored reference that is not canonical is corrupt state, never presented.
pub(crate) fn view<R>(
    row: &R,
    storage: fn(sqlx::Error) -> Error,
) -> Result<Option<ParticipantView>, Error>
where
    R: sqlx::Row,
    for<'c> &'c str: sqlx::ColumnIndex<R>,
    for<'r> Option<String>: sqlx::Decode<'r, R::Database> + sqlx::Type<R::Database>,
{
    let text = |column: &str| row.try_get::<Option<String>, _>(column).map_err(storage);
    let Some(label) = text("label")? else {
        return Ok(None);
    };
    Ok(Some(ParticipantView {
        reference: text("reference")?
            .map(|value| ParticipantReference::parse(&value).ok_or(Error::Internal))
            .transpose()?,
        label,
        name: text("name")?.unwrap_or_default(),
    }))
}
/// The participant of a row selecting [`event_columns`]. A stored participant that cannot be
/// shown is corrupt state, not a campaign-wide event.
pub(crate) fn event_view<R>(
    row: &R,
    storage: fn(sqlx::Error) -> Error,
) -> Result<Option<ParticipantView>, Error>
where
    R: sqlx::Row,
    for<'c> &'c str: sqlx::ColumnIndex<R>,
    for<'r> Option<i64>: sqlx::Decode<'r, R::Database> + sqlx::Type<R::Database>,
    for<'r> Option<String>: sqlx::Decode<'r, R::Database> + sqlx::Type<R::Database>,
{
    let view = view(row, storage)?;
    let stored: Option<i64> = row.try_get("participant_id").map_err(storage)?;
    if view.is_none() && stored.is_some() {
        return Err(Error::Internal);
    }
    Ok(view)
}
/// The participants shown in one report page, by stored ID. Loading them for the selected events
/// keeps the campaign's whole audience out of every event query.
pub(crate) struct ShownParticipants(HashMap<i64, ParticipantView>);
impl ShownParticipants {
    /// The stored participants of `events`, each once.
    pub(crate) fn subjects<R>(
        events: &[R],
        storage: fn(sqlx::Error) -> Error,
    ) -> Result<Vec<i64>, Error>
    where
        R: sqlx::Row,
        for<'c> &'c str: sqlx::ColumnIndex<R>,
        for<'r> Option<i64>: sqlx::Decode<'r, R::Database> + sqlx::Type<R::Database>,
    {
        let subjects = events
            .iter()
            .filter_map(|row| row.try_get::<Option<i64>, _>("subject").transpose())
            .collect::<Result<HashSet<_>, _>>()
            .map_err(storage)?;
        Ok(subjects.into_iter().collect())
    }
    /// Rows selecting `id` and the columns of [`view`] from [`shown`].
    pub(crate) fn from_rows<R>(rows: &[R], storage: fn(sqlx::Error) -> Error) -> Result<Self, Error>
    where
        R: sqlx::Row,
        for<'c> &'c str: sqlx::ColumnIndex<R>,
        for<'r> i64: sqlx::Decode<'r, R::Database> + sqlx::Type<R::Database>,
        for<'r> Option<String>: sqlx::Decode<'r, R::Database> + sqlx::Type<R::Database>,
    {
        rows.iter()
            .map(|row| {
                Ok((
                    row.try_get("id").map_err(storage)?,
                    view(row, storage)?.ok_or(Error::Internal)?,
                ))
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }
    /// The participant of an event row selecting its stored `subject` and [`imported_address`]
    /// as `address`. A stored participant that cannot be shown is corrupt state.
    pub(crate) fn event_view<R>(
        &self,
        row: &R,
        storage: fn(sqlx::Error) -> Error,
    ) -> Result<Option<ParticipantView>, Error>
    where
        R: sqlx::Row,
        for<'c> &'c str: sqlx::ColumnIndex<R>,
        for<'r> Option<i64>: sqlx::Decode<'r, R::Database> + sqlx::Type<R::Database>,
        for<'r> Option<String>: sqlx::Decode<'r, R::Database> + sqlx::Type<R::Database>,
    {
        let subject: Option<i64> = row.try_get("subject").map_err(storage)?;
        if let Some(subject) = subject {
            return self
                .0
                .get(&subject)
                .cloned()
                .map(Some)
                .ok_or(Error::Internal);
        }
        let address: Option<String> = row.try_get("address").map_err(storage)?;
        Ok(address.map(|label| ParticipantView {
            reference: None,
            label,
            name: String::new(),
        }))
    }
}
/// Whether a participant already recorded a request, binding the participant then the request.
pub(crate) const RECEIPT_EXISTS: &str = "SELECT EXISTS(SELECT 1 FROM ruphish_participant_receipts WHERE participant_id=? AND request_id=?)";
/// A participant's recorded request, binding the participant, the request and its event.
pub(crate) const RECEIPT: &str =
    "INSERT INTO ruphish_participant_receipts(participant_id,request_id,event_id) VALUES(?,?,?)";
/// A participant's stored events, binding the participant.
pub(crate) const EVENT_COUNT: &str = "SELECT count(*) FROM events WHERE participant_id=?";
/// Associations before identities, each binding the campaign identity.
pub(crate) const CAMPAIGN_REMOVAL: [&str; 3] = [
    "DELETE FROM ruphish_participant_receipts WHERE participant_id IN (SELECT id FROM ruphish_participants WHERE campaign_id=?)",
    "DELETE FROM ruphish_participant_recipients WHERE participant_id IN (SELECT id FROM ruphish_participants WHERE campaign_id=?)",
    "DELETE FROM ruphish_participants WHERE campaign_id=?",
];

/// A recipient of a new campaign with its tracking identifier and send time.
pub(crate) struct Addressee {
    pub(crate) recipient: Recipient,
    /// 128 random bits, unique without looking for a duplicate.
    pub(crate) rid: String,
    pub(crate) due: i64,
}
/// The audience of a new campaign, in the order it is stored and sent to.
pub(crate) fn addressees(
    mode: Mode,
    recipients: Vec<Recipient>,
    launch: i64,
    send_by: Option<i64>,
) -> Result<Vec<Addressee>, Error> {
    let recipients = sending_order(mode, recipients)?;
    let total = recipients.len();
    recipients
        .into_iter()
        .enumerate()
        .map(|(index, recipient)| {
            let mut bytes = [0; 16];
            random(&mut bytes)?;
            Ok(Addressee {
                recipient,
                rid: hex::encode(bytes),
                due: ruphish_domain::campaign::send_date(launch, send_by, index, total)
                    .ok_or_else(|| Error::Invalid("Campaign schedule overflow".into()))?,
            })
        })
        .collect()
}

/// The order in which a new campaign stores and sends to its recipients. Send times are visible, so
/// a pseudonymous campaign is not sent in the known order of its groups.
fn sending_order<T>(mode: Mode, mut recipients: Vec<T>) -> Result<Vec<T>, Error> {
    if mode == Mode::Pseudonymous {
        shuffle(&mut recipients, &mut random)?;
    }
    Ok(recipients)
}
fn random(bytes: &mut [u8]) -> Result<(), Error> {
    getrandom::fill(bytes).map_err(|_| Error::Internal)
}
/// Fisher-Yates over one draw from `fill`.
fn shuffle<T>(
    order: &mut [T],
    fill: &mut impl FnMut(&mut [u8]) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut entropy = vec![0; order.len().saturating_mul(8)];
    fill(&mut entropy)?;
    for index in (1..order.len()).rev() {
        let start = index * 8;
        let draw = entropy
            .get(start..start + 8)
            .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
            .map(u64::from_le_bytes)
            .ok_or(Error::Internal)?;
        let bound = u64::try_from(index + 1).map_err(|_| Error::Internal)?;
        let other = usize::try_from(draw % bound).map_err(|_| Error::Internal)?;
        order.swap(index, other);
    }
    Ok(())
}

/// Audience rows in a random order, each with a fresh reference unique within the campaign.
/// The order keeps participant storage order independent of the audience order.
pub(crate) fn allocation(
    recipients: &[RecipientId],
) -> Result<Vec<(RecipientId, ParticipantReference)>, Error> {
    allocation_from(recipients, random)
}

/// `allocation` drawing its order and references from `fill`.
fn allocation_from(
    recipients: &[RecipientId],
    mut fill: impl FnMut(&mut [u8]) -> Result<(), Error>,
) -> Result<Vec<(RecipientId, ParticipantReference)>, Error> {
    let mut order = recipients.to_vec();
    shuffle(&mut order, &mut fill)?;
    let mut seen = HashSet::with_capacity(order.len());
    let mut allocated = Vec::with_capacity(order.len());
    for recipient in order {
        let reference = loop {
            let mut bytes = [0; 16];
            fill(&mut bytes)?;
            let candidate = ParticipantReference::from_random(bytes);
            if seen.insert(candidate.clone()) {
                break candidate;
            }
        };
        allocated.push((recipient, reference));
    }
    Ok(allocated)
}

/// Participant allocation, resolution, observation and removal for one provider connection.
/// The invoking module supplies `resource_error` and an `events::record` writer.
macro_rules! repository {
    ($connection:ty, $postgres:expr) => {
        use crate::database::events::{NewEvent, Subject};
        use crate::database::participants::{
            AUDIENCE_IDS, Addressee, BATCH, CAMPAIGN_REMOVAL, EVENT_COUNT, PARTICIPANT_IDS,
            RECEIPT, RECEIPT_EXISTS, RESOLVE, SELECT, allocation,
        };
        use ruphish_application::{
            interactions::{Action, check_event_capacity},
            reporting::{
                CampaignId, Participant, ParticipantId, ParticipantReference, RecipientId,
            },
            resources::Error,
        };

        fn sql(statement: &str) -> sqlx::AssertSqlSafe<String> {
            sqlx::AssertSqlSafe(crate::sql::placeholders(statement, $postgres))
        }

        /// Insert `rows` in their order, several at a time.
        async fn insert<T>(
            c: &mut $connection,
            into: &str,
            rows: &[T],
            mut bind: impl FnMut(
                &mut sqlx::query_builder::Separated<
                    '_,
                    <$connection as sqlx::Connection>::Database,
                    &'static str,
                >,
                &T,
            ),
        ) -> Result<(), Error> {
            for batch in rows.chunks(BATCH) {
                let mut statement =
                    sqlx::QueryBuilder::<<$connection as sqlx::Connection>::Database>::new(into);
                statement.push_values(batch, |mut row, value| bind(&mut row, value));
                statement
                    .build()
                    .execute(&mut *c)
                    .await
                    .map_err(super::resource_error)?;
            }
            Ok(())
        }
        /// The IDs the database assigned within `campaign`, by the generated key of each row.
        async fn assigned(
            c: &mut $connection,
            statement: &str,
            campaign: CampaignId,
        ) -> Result<std::collections::HashMap<String, i64>, Error> {
            Ok(sqlx::query_as(sql(statement))
                .bind(campaign.get())
                .fetch_all(c)
                .await
                .map_err(super::resource_error)?
                .into_iter()
                .collect())
        }
        /// Store the audience of a new campaign with its deliveries and participants, in the
        /// caller's launch transaction. Audience rows receive ascending IDs in sending order.
        pub(super) async fn launch(
            c: &mut $connection,
            campaign: CampaignId,
            user: i64,
            audience: &[Addressee],
        ) -> Result<(), Error> {
            insert(
                c,
                "INSERT INTO results(campaign_id,user_id,r_id,email,first_name,last_name,position) ",
                audience,
                |row, a| {
                    row.push_bind(campaign.get())
                        .push_bind(user)
                        .push_bind(a.rid.clone())
                        .push_bind(a.recipient.email.clone())
                        .push_bind(a.recipient.first_name.clone())
                        .push_bind(a.recipient.last_name.clone())
                        .push_bind(a.recipient.position.clone());
                },
            )
            .await?;
            let ids = assigned(c, AUDIENCE_IDS, campaign).await?;
            let deliveries = audience
                .iter()
                .map(|a| Some((*ids.get(&a.rid)?, a.due)))
                .collect::<Option<Vec<_>>>()
                .ok_or(Error::Internal)?;
            insert(
                c,
                "INSERT INTO ruphish_delivery(result_id,campaign_id,state,due) ",
                &deliveries,
                |row, (result, due)| {
                    row.push_bind(*result)
                        .push_bind(campaign.get())
                        .push("'ready'")
                        .push_bind(*due);
                },
            )
            .await?;
            let recipients: Vec<_> = deliveries
                .iter()
                .map(|(result, _)| RecipientId::new(*result))
                .collect();
            allocate(c, campaign, &recipients).await
        }

        /// Allocate one participant per audience row. Reporting identities exist before any
        /// send or observation can reference them.
        async fn allocate(
            c: &mut $connection,
            campaign: CampaignId,
            recipients: &[RecipientId],
        ) -> Result<(), Error> {
            let allocated = allocation(recipients)?;
            insert(
                c,
                "INSERT INTO ruphish_participants(campaign_id,reference) ",
                &allocated,
                |row, (_, reference)| {
                    row.push_bind(campaign.get())
                        .push_bind(reference.as_str().to_owned());
                },
            )
            .await?;
            let ids = assigned(c, PARTICIPANT_IDS, campaign).await?;
            let associations = allocated
                .iter()
                .map(|(recipient, reference)| {
                    Some((*ids.get(reference.as_str())?, recipient.get()))
                })
                .collect::<Option<Vec<_>>>()
                .ok_or(Error::Internal)?;
            insert(
                c,
                "INSERT INTO ruphish_participant_recipients(participant_id,result_id) ",
                &associations,
                |row, (participant, result)| {
                    row.push_bind(*participant).push_bind(*result);
                },
            )
            .await
        }

        /// The participant allocated for `recipient` in `campaign`; none when the row has
        /// none there.
        pub(super) async fn resolve(
            c: &mut $connection,
            campaign: CampaignId,
            recipient: RecipientId,
        ) -> Result<Option<Participant>, sqlx::Error> {
            let id: Option<i64> = sqlx::query_scalar(sql(RESOLVE))
                .bind(recipient.get())
                .bind(campaign.get())
                .fetch_optional(c)
                .await?;
            Ok(id.map(|id| Participant::resolved(campaign, ParticipantId::new(id))))
        }

        /// The participant that `reference` selects in `campaign`, with its audience row.
        pub(super) async fn select(
            c: &mut $connection,
            campaign: CampaignId,
            reference: &ParticipantReference,
        ) -> Result<(Participant, RecipientId), Error> {
            let (id, recipient): (i64, i64) = sqlx::query_as(sql(SELECT))
                .bind(campaign.get())
                .bind(reference.as_str())
                .fetch_optional(c)
                .await
                .map_err(super::resource_error)?
                .ok_or(Error::NotFound("Participant"))?;
            Ok((
                Participant::resolved(campaign, ParticipantId::new(id)),
                RecipientId::new(recipient),
            ))
        }

        /// The event subject for `recipient` in `campaign`; a row without a participant there
        /// cannot record events.
        pub(super) async fn subject(
            c: &mut $connection,
            campaign: CampaignId,
            recipient: RecipientId,
        ) -> Result<Subject, sqlx::Error> {
            resolve(c, campaign, recipient)
                .await?
                .map(Subject::Participant)
                .ok_or(sqlx::Error::RowNotFound)
        }

        /// Record a participant's own request once: a repeated submission is acknowledged
        /// without a second event, and the participant's event capacity is enforced. The caller
        /// serializes the participant's observations.
        pub(super) async fn observe(
            c: &mut $connection,
            participant: Participant,
            action: &Action,
            now: i64,
        ) -> Result<(), Error> {
            if action.kind().is_none() {
                return Ok(());
            }
            let id = participant.id().get();
            let request = match action {
                Action::Submit { event_id, .. } => Some(event_id.as_str()),
                _ => None,
            };
            if let Some(request) = request {
                let duplicate: bool = sqlx::query_scalar(sql(RECEIPT_EXISTS))
                    .bind(id)
                    .bind(request)
                    .fetch_one(&mut *c)
                    .await
                    .map_err(super::resource_error)?;
                if duplicate {
                    return Ok(());
                }
            }
            let count: i64 = sqlx::query_scalar(sql(EVENT_COUNT))
                .bind(id)
                .fetch_one(&mut *c)
                .await
                .map_err(super::resource_error)?;
            check_event_capacity(count, false)?;
            let time =
                ruphish_application::datetime::utc_seconds(now).map_err(|_| Error::Internal)?;
            let event = NewEvent::interaction(participant, &time, action).ok_or(Error::Internal)?;
            let event_id = super::events::record(c, &event)
                .await
                .map_err(super::resource_error)?;
            if let Some(request) = request {
                sqlx::query(sql(RECEIPT))
                    .bind(id)
                    .bind(request)
                    .bind(event_id)
                    .execute(&mut *c)
                    .await
                    .map_err(super::resource_error)?;
            }
            Ok(())
        }

        /// Remove a campaign's participants and their recipient associations.
        pub(super) async fn remove_campaign(
            c: &mut $connection,
            campaign: i64,
        ) -> Result<(), sqlx::Error> {
            for statement in CAMPAIGN_REMOVAL {
                sqlx::query(sql(statement))
                    .bind(campaign)
                    .execute(&mut *c)
                    .await?;
            }
            Ok(())
        }
    };
}
pub(crate) use repository;

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "Deterministic draws and assertions")]
    use super::*;

    #[test]
    fn colliding_reference_draws_are_redrawn_until_unique() {
        let recipients: Vec<_> = [11, 12, 13].map(RecipientId::new).to_vec();
        // The order draw, then references 1, 1, 1, 2 and 3: two draws collide with the first.
        let mut draws = [0, 1, 1, 1, 2, 3].into_iter();
        let allocated = allocation_from(&recipients, |bytes| {
            bytes.fill(draws.next().unwrap());
            Ok(())
        })
        .unwrap();
        assert_eq!(draws.next(), None, "every collision was redrawn");
        let references: Vec<_> = allocated
            .iter()
            .map(|(_, r)| r.as_str().to_owned())
            .collect();
        assert_eq!(
            references,
            ["01", "02", "03"].map(|byte| byte.repeat(16)),
            "each participant receives the next unused reference"
        );
        let mut assigned: Vec<_> = allocated.iter().map(|(r, _)| r.get()).collect();
        assigned.sort_unstable();
        assert_eq!(assigned, [11, 12, 13], "every recipient is allocated once");
    }

    #[test]
    fn only_a_pseudonymous_campaign_is_sent_in_random_order() {
        let groups: Vec<u32> = (0..200).collect();
        let named = sending_order(Mode::Identified, groups.clone()).unwrap();
        assert_eq!(named, groups);
        // Two of 200! orders: an unshuffled or fixed order would repeat.
        let first = sending_order(Mode::Pseudonymous, groups.clone()).unwrap();
        let second = sending_order(Mode::Pseudonymous, groups.clone()).unwrap();
        assert_ne!(first, groups);
        assert_ne!(first, second);
        let mut sent = first;
        sent.sort_unstable();
        assert_eq!(sent, groups, "everyone is sent to once");
    }

    #[test]
    fn unavailable_randomness_allocates_nothing() {
        let recipients = [RecipientId::new(11), RecipientId::new(12)];
        assert!(matches!(
            allocation_from(&recipients, |_| Err(Error::Internal)),
            Err(Error::Internal)
        ));
    }
}
