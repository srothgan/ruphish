//! MySQL report sources; see `database::shared::reporting`.
use crate::database::mysql as provider;
use crate::database::participants::client;
crate::database::shared::reporting::repository!();

// The campaign's participants as it shows them, and its events by stored participant (`subject`).
// Membership is tested as a set: joining each event to `audience` compares it with every
// participant whenever the planner expects a small campaign.
const PARAMETERS: &str = r#"WITH parameters AS (SELECT ? AS campaign, ? AS since, ? AS until_time, ? AS participant, CAST(? AS CHAR CHARACTER SET utf8mb4) COLLATE utf8mb4_0900_bin AS event_kind, CAST(? AS CHAR CHARACTER SET utf8mb4) COLLATE utf8mb4_0900_bin AS search, CAST(? AS CHAR CHARACTER SET utf8mb4) COLLATE utf8mb4_0900_bin AS source_filter, CAST(? AS JSON) AS ids)"#;
const SOURCES: &str = r#", audience AS (
 SELECT s.*,d.state AS delivery,d.due FROM __SHOWN__ s LEFT JOIN ruphish_delivery d ON d.result_id=s.result_id
 WHERE ((SELECT participant FROM parameters) IS NULL OR s.id=(SELECT participant FROM parameters)) AND ((SELECT search FROM parameters)='' OR instr(lower(CONCAT(s.label,' ',s.name)),lower((SELECT search FROM parameters)))>0 OR s.reference=lower((SELECT search FROM parameters)))
 AND (JSON_LENGTH((SELECT ids FROM parameters))=0 OR s.id IN (SELECT selected_ids.value FROM parameters p JOIN JSON_TABLE(p.ids,'$[*]' COLUMNS(value BIGINT PATH '$')) selected_ids ON TRUE))
), eligible AS (
 SELECT e.id,e.time,__MESSAGE__ AS message,e.metadata AS details,e.participant_id AS subject,e.source,e.edited,__CLIENT__ AS client
 FROM events e
 WHERE e.campaign_id=(SELECT campaign FROM parameters) AND ((SELECT since FROM parameters) IS NULL OR __EVENT_SECOND__>=(SELECT since FROM parameters)) AND ((SELECT until_time FROM parameters) IS NULL OR __EVENT_SECOND__<(SELECT until_time FROM parameters))
 AND ((SELECT source_filter FROM parameters)='' OR e.source=(SELECT source_filter FROM parameters))
 AND (((SELECT participant FROM parameters) IS NULL AND (SELECT search FROM parameters)='' AND JSON_LENGTH((SELECT ids FROM parameters))=0) OR e.participant_id IN (SELECT id FROM audience))
)"#;
// Qualify rows by event kind within the time/source scope, then retain all eligible event kinds
// for that selection. Without an event filter, preserve unattributed history and rows without
// observations.
const SELECTION: &str = r#"
, selected AS (SELECT * FROM audience a WHERE ((SELECT event_kind FROM parameters)='[]' AND (SELECT source_filter FROM parameters)='') OR a.id IN (SELECT e.subject FROM eligible e WHERE ((SELECT event_kind FROM parameters)='[]' OR e.message IN (SELECT selected_events.value FROM parameters p JOIN JSON_TABLE(p.event_kind,'$[*]' COLUMNS(value VARCHAR(64) PATH '$')) selected_events ON TRUE))))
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
/// The canonical offset-aware timestamp normalization used by sorting.
fn second(column: &str) -> String {
    format!(
        "TIMESTAMPDIFF(SECOND,'1970-01-01 00:00:00',CAST(REPLACE(LEFT(({}),19),'T',' ') AS DATETIME))",
        crate::campaigns::sort::timestamp_key(column, provider::dialect::NAME)
    )
}
fn bytes(text: &str) -> String {
    format!("length({text})")
}
const DIVISION: &str = "DIV";
/// With the statistics of a smaller campaign, MySQL scans the table for every row.
const EVENTS: &str = "events FORCE INDEX (ruphish_events_participant)";
