//! The evidence query of the dashboard; see `database::shared::overview`.
use crate::database::mysql as provider;
crate::database::shared::overview::repository!();

/// Group by campaign participant in both reporting modes, excluding ambiguous
/// historical addresses exactly as per-campaign analysis does. Shared domain rules derive
/// progression from evidence without changing the recorded history.
///
/// STRAIGHT_JOIN and FORCE INDEX fix the plan: read the events of each participant through their
/// own index. Right after a launch, outdated statistics otherwise suggest reading all events of
/// the campaign again for every participant.
fn outcomes() -> String {
    let message = crate::reporting::event_message();
    let flags = provider::engagement::FLAGS
        .replace("e.message", &format!("({message})"))
        .replace("e.details", "e.metadata");
    let observed = provider::dialect::epoch("e.time");
    format!(
        r#"parameters AS (SELECT ? AS since, ? AS now_time, ? AS campaign), outcomes AS (
            SELECT STRAIGHT_JOIN min(CASE WHEN e.kind='email_sent' THEN {observed} END) AS first_sent, {flags}
            FROM ruphish_participants p JOIN events e FORCE INDEX (ruphish_events_participant)
                ON e.participant_id=p.id AND e.campaign_id=p.campaign_id
            WHERE ((SELECT campaign FROM parameters) IS NULL OR p.campaign_id=(SELECT campaign FROM parameters))
                AND {observed}<=(SELECT now_time FROM parameters)
            GROUP BY p.id
            HAVING first_sent IS NOT NULL AND ((SELECT since FROM parameters) IS NULL OR first_sent>=(SELECT since FROM parameters))
        )"#
    )
}
