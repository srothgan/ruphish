//! Raw seeds insert launched recipients and their events directly. Run the provider's
//! statement after such a seed to leave the state launch and migration 2 would: each
//! recipient without a reporting participant receives one, its recipient events are
//! attributed to it, an event with an address but no recipient keeps that address as a
//! legacy attribution, a submission receipt of the recipient becomes its participant's, and a
//! recipient without a delivery receives the one its stored status records. Rows already handled are left unchanged, so the statement can follow every seed
//! step.
macro_rules! attribute {
    ($reference:literal, $due:literal) => {
        concat!(
            "INSERT INTO ruphish_participants(campaign_id,reference) SELECT r.campaign_id,",
            $reference,
            " FROM results r WHERE r.campaign_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM ruphish_participant_recipients l WHERE l.result_id=r.id);
INSERT INTO ruphish_participant_recipients(participant_id,result_id) SELECT p.id,r.id FROM results r JOIN ruphish_participants p ON p.campaign_id=r.campaign_id AND p.reference=",
            $reference,
            " WHERE NOT EXISTS(SELECT 1 FROM ruphish_participant_recipients l WHERE l.result_id=r.id);
UPDATE events SET participant_id=(SELECT l.participant_id FROM ruphish_participant_recipients l WHERE l.result_id=events.recipient_id) WHERE recipient_id IS NOT NULL AND participant_id IS NULL;
INSERT INTO ruphish_legacy_event_attributions(event_id,email) SELECT e.id,e.email FROM events e WHERE e.participant_id IS NULL AND e.email<>'' AND NOT EXISTS(SELECT 1 FROM ruphish_legacy_event_attributions a WHERE a.event_id=e.id);
INSERT INTO ruphish_participant_receipts(participant_id,request_id,event_id) SELECT l.participant_id,r.request_id,r.event_id FROM ruphish_event_receipts r JOIN ruphish_participant_recipients l ON l.result_id=r.result_id WHERE NOT EXISTS(SELECT 1 FROM ruphish_participant_receipts p WHERE p.participant_id=l.participant_id AND p.request_id=r.request_id);
INSERT INTO ruphish_delivery(result_id,campaign_id,state,due) SELECT r.id,r.campaign_id,CASE WHEN r.status IN ('Email Sent','Email Opened','Clicked Link','Submitted Data') THEN 'accepted' WHEN r.status='Error' THEN 'failed' ELSE 'cancelled' END,COALESCE(",
            $due,
            ",-62135596800) FROM results r WHERE r.campaign_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM ruphish_delivery d WHERE d.result_id=r.id);"
        )
    };
}

pub const SQLITE: &str = attribute!("printf('%032x',r.id)", "unixepoch(r.send_date)");
#[allow(dead_code)] // Not every test binary seeds a server provider.
pub const MYSQL: &str = attribute!(
    "LOWER(LPAD(HEX(r.id),32,'0'))",
    "CASE WHEN r.send_date REGEXP '^[0-9]{4}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])[T ]([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]' THEN TIMESTAMPDIFF(SECOND,'1970-01-01 00:00:00',STR_TO_DATE(REPLACE(LEFT(r.send_date,19),'T',' '),'%Y-%m-%d %H:%i:%s')) END"
);
#[allow(dead_code)] // Not every test binary seeds a server provider.
pub const POSTGRES: &str = attribute!(
    "lpad(to_hex(r.id),32,'0')",
    "CASE WHEN r.send_date~'^[0-9]{4}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])[T ]([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]' THEN floor(extract(epoch FROM r.send_date::timestamptz))::bigint END"
);
