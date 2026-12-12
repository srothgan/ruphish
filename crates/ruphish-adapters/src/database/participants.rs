//! Campaign participants: reporting identities and their restricted recipient association.
//!
//! Reporting refers to participants by campaign-scoped references. Only explicit provider
//! operations write, read or remove the association between a participant and the audience
//! row it was allocated for.
use ruphish_application::resources::Error;
use ruphish_domain::reporting::ParticipantReference;
use std::collections::HashSet;

/// New participant identity, inserted in allocation order.
pub(crate) const PARTICIPANT: &str =
    "INSERT INTO ruphish_participants(campaign_id,reference) VALUES(?,?)";
/// Association of the participant just inserted with its audience row.
pub(crate) const RECIPIENT: &str = "INSERT INTO ruphish_participant_recipients(participant_id,result_id) SELECT id,? FROM ruphish_participants WHERE campaign_id=? AND reference=?";
/// Associations before identities, each binding the campaign identity.
pub(crate) const CAMPAIGN_REMOVAL: [&str; 3] = [
    "DELETE FROM ruphish_participant_receipts WHERE participant_id IN (SELECT id FROM ruphish_participants WHERE campaign_id=?)",
    "DELETE FROM ruphish_participant_recipients WHERE participant_id IN (SELECT id FROM ruphish_participants WHERE campaign_id=?)",
    "DELETE FROM ruphish_participants WHERE campaign_id=?",
];

/// Audience rows in a random order, each with a fresh reference unique within the campaign.
/// The order keeps participant storage order independent of the audience order.
pub(crate) fn allocation(results: &[i64]) -> Result<Vec<(i64, ParticipantReference)>, Error> {
    let mut order = results.to_vec();
    let mut entropy = vec![0; order.len().saturating_mul(8)];
    getrandom::fill(&mut entropy).map_err(|_| Error::Internal)?;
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
    let mut seen = HashSet::with_capacity(order.len());
    let mut allocated = Vec::with_capacity(order.len());
    for result in order {
        let reference = loop {
            let mut bytes = [0; 16];
            getrandom::fill(&mut bytes).map_err(|_| Error::Internal)?;
            let candidate = ParticipantReference::from_random(bytes);
            if seen.insert(candidate.clone()) {
                break candidate;
            }
        };
        allocated.push((result, reference));
    }
    Ok(allocated)
}
