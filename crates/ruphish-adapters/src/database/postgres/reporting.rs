//! PostgreSQL report sources; see `database::shared::reporting`.
use crate::database::participants::client;
use crate::database::postgres as provider;
crate::database::shared::reporting::repository!();

// The campaign's participants as it shows them, and its events by stored participant (`subject`).
// Membership is tested as a set: joining each event to `audience` compares it with every
// participant whenever the planner expects a small campaign.
const PARAMETERS: &str = r#"WITH parameters AS (SELECT ?::bigint AS campaign, ?::bigint AS since, ?::bigint AS until_time, ?::bigint AS participant, ?::text AS event_kind, ?::text AS search, ?::text AS source_filter, ?::bigint[] AS ids)"#;
const SOURCES: &str = r#", audience AS (
 SELECT s.*,d.state AS delivery,d.due FROM __SHOWN__ s LEFT JOIN ruphish_delivery d ON d.result_id=s.result_id
 WHERE ((SELECT participant FROM parameters) IS NULL OR s.id=(SELECT participant FROM parameters)) AND ((SELECT search FROM parameters)='' OR strpos(lower(CONCAT(s.label,' ',s.name)),lower((SELECT search FROM parameters)))>0 OR s.reference=lower((SELECT search FROM parameters)))
 AND (cardinality((SELECT ids FROM parameters))=0 OR s.id=ANY((SELECT ids FROM parameters)::bigint[]))
), eligible AS (
 SELECT e.id,e.time,(__MESSAGE__)::text AS message,e.metadata AS details,e.participant_id AS subject,e.source,e.edited,__CLIENT__ AS client
 FROM events e
 WHERE e.campaign_id=(SELECT campaign FROM parameters) AND ((SELECT since FROM parameters) IS NULL OR __EVENT_SECOND__>=(SELECT since FROM parameters)) AND ((SELECT until_time FROM parameters) IS NULL OR __EVENT_SECOND__<(SELECT until_time FROM parameters))
 AND ((SELECT source_filter FROM parameters)='' OR e.source=(SELECT source_filter FROM parameters))
 AND (((SELECT participant FROM parameters) IS NULL AND (SELECT search FROM parameters)='' AND cardinality((SELECT ids FROM parameters))=0) OR e.participant_id IN (SELECT id FROM audience))
)"#;
// Qualify rows by event kind within the time/source scope, then retain all eligible event kinds
// for that selection. Without an event filter, preserve unattributed history and rows without
// observations.
const SELECTION: &str = r#"
, selected AS (SELECT * FROM audience a WHERE ((SELECT event_kind FROM parameters)='[]' AND (SELECT source_filter FROM parameters)='') OR a.id IN (SELECT e.subject FROM eligible e WHERE ((SELECT event_kind FROM parameters)='[]' OR e.message IN (SELECT jsonb_array_elements_text((SELECT event_kind FROM parameters)::jsonb)))))
, observed AS (SELECT e.* FROM eligible e WHERE (SELECT event_kind FROM parameters)='[]' OR e.subject IN (SELECT id FROM selected))
"#;

fn sources(mode: Mode) -> String {
    let sources = SOURCES
        .replace(
            "__SHOWN__",
            &shown(mode, "(SELECT campaign FROM parameters)"),
        )
        .replace("__CLIENT__", client(mode))
        .replace("__MESSAGE__", &crate::reporting::event_message());
    format!("{PARAMETERS}{sources}{SELECTION}").replace("__EVENT_SECOND__", &second("e.time"))
}
fn second(column: &str) -> String {
    provider::dialect::epoch(column)
}
fn bytes(text: &str) -> String {
    format!("octet_length({text})")
}
const DIVISION: &str = "/";
const EVENTS: &str = "events";
