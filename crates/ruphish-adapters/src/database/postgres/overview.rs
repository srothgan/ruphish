//! The evidence query of the dashboard; see `database::shared::overview`.
use crate::database::postgres as provider;
crate::database::shared::overview::repository!();

/// Group by campaign participant in both reporting modes, excluding ambiguous
/// historical addresses exactly as per-campaign analysis does. Shared domain rules derive
/// progression from evidence without changing the recorded history.
fn outcomes() -> String {
    let flags = provider::engagement::FLAGS;
    let observed = provider::dialect::epoch("e.time");
    format!(
        r#"parameters AS (SELECT $1::bigint AS since, $2::bigint AS now_time, $3::bigint AS campaign), identities AS (
            SELECT p.campaign_id,p.id
            FROM ruphish_participants p JOIN campaigns c ON c.id=p.campaign_id
            WHERE ((SELECT campaign FROM parameters) IS NULL OR c.id=(SELECT campaign FROM parameters))
        ), accepted AS (
            SELECT i.*,min({observed}) AS first_sent
            FROM identities i JOIN event_history e ON e.campaign_id=i.campaign_id AND e.participant_id=i.id
            WHERE e.message='Email Sent' AND {observed}<=(SELECT now_time FROM parameters)
            GROUP BY i.id,i.campaign_id
        ), cohort AS (
            SELECT * FROM accepted WHERE ((SELECT since FROM parameters) IS NULL OR first_sent>=(SELECT since FROM parameters))
        ), outcomes AS (
            SELECT c.id, {flags}
            FROM cohort c LEFT JOIN event_history e ON e.campaign_id=c.campaign_id AND e.participant_id=c.id
                AND {observed}<=(SELECT now_time FROM parameters)
            GROUP BY c.id
        )"#
    )
}
