//! SQLite report sources; see `database::shared::reporting`.
use crate::database::participants::client;
use crate::database::sqlite as provider;
crate::database::shared::reporting::repository!();

// The campaign's participants as it shows them, and its events by stored participant (`subject`).
// Membership is tested as a set: joining each event to `audience` compares it with every
// participant whenever the planner expects a small campaign.
const SOURCES: &str = r#"WITH audience AS (
 SELECT s.*,d.state AS delivery,d.due FROM __SHOWN__ s LEFT JOIN ruphish_delivery d ON d.result_id=s.result_id
 WHERE (?4 IS NULL OR s.id=?4) AND (?6='' OR instr(lower(CONCAT(s.label,' ',s.name)),lower(?6))>0 OR s.reference=lower(?6))
 AND (?8='[]' OR s.id IN (SELECT value FROM json_each(?8)))
), eligible AS (
 SELECT e.id,e.time,__MESSAGE__ AS message,e.metadata AS details,e.participant_id AS subject,e.source,e.edited,__CLIENT__ AS client
 FROM events e
 WHERE e.campaign_id=?1 AND (?2 IS NULL OR unixepoch(e.time)>=?2) AND (?3 IS NULL OR unixepoch(e.time)<?3)
 AND (?7='' OR e.source=?7)
 AND ((?4 IS NULL AND ?6='' AND ?8='[]') OR e.participant_id IN (SELECT id FROM audience))
)"#;
// Qualify rows by event kind within the time/source scope, then retain all eligible event kinds
// for that selection. Without an event filter, preserve unattributed history and rows without
// observations.
const SELECTION: &str = r#"
, selected AS (SELECT * FROM audience a WHERE (?5='[]' AND ?7='') OR a.id IN (SELECT e.subject FROM eligible e WHERE (?5='[]' OR e.message IN (SELECT value FROM json_each(?5)))))
, observed AS (SELECT e.* FROM eligible e WHERE ?5='[]' OR e.subject IN (SELECT id FROM selected))
"#;

fn sources(mode: Mode) -> String {
    let sources = SOURCES
        .replace("__SHOWN__", &shown(mode, "?1"))
        .replace("__CLIENT__", client(mode))
        .replace("__MESSAGE__", &crate::reporting::event_message());
    format!("{sources}{SELECTION}")
}
fn second(column: &str) -> String {
    provider::dialect::epoch(column)
}
fn bytes(text: &str) -> String {
    format!("length(CAST({text} AS BLOB))")
}
const DIVISION: &str = "/";
const EVENTS: &str = "events";
