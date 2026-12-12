//! Raw seeds insert launched recipients and their events directly. Run the provider's
//! statement after such a seed to leave the state launch and migration 2 would: each
//! recipient without a reporting participant receives one, its recipient events are
//! attributed to it, and an event with an address but no recipient keeps that address as a
//! legacy attribution. Rows already handled are left unchanged, so the statement can follow
//! every seed step.
macro_rules! attribute {
    ($reference:literal) => {
        concat!(
            "INSERT INTO ruphish_participants(campaign_id,reference) SELECT r.campaign_id,",
            $reference,
            " FROM results r WHERE r.campaign_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM ruphish_participant_recipients l WHERE l.result_id=r.id);
INSERT INTO ruphish_participant_recipients(participant_id,result_id) SELECT p.id,r.id FROM results r JOIN ruphish_participants p ON p.campaign_id=r.campaign_id AND p.reference=",
            $reference,
            " WHERE NOT EXISTS(SELECT 1 FROM ruphish_participant_recipients l WHERE l.result_id=r.id);
UPDATE events SET participant_id=(SELECT l.participant_id FROM ruphish_participant_recipients l WHERE l.result_id=events.recipient_id) WHERE recipient_id IS NOT NULL AND participant_id IS NULL;
INSERT INTO ruphish_legacy_event_attributions(event_id,email) SELECT e.id,e.email FROM events e WHERE e.participant_id IS NULL AND e.email<>'' AND NOT EXISTS(SELECT 1 FROM ruphish_legacy_event_attributions a WHERE a.event_id=e.id);"
        )
    };
}

pub const SQLITE: &str = attribute!("printf('%032x',r.id)");
#[allow(dead_code)] // Not every test binary seeds a server provider.
pub const MYSQL: &str = attribute!("LOWER(LPAD(HEX(r.id),32,'0'))");
#[allow(dead_code)] // Not every test binary seeds a server provider.
pub const POSTGRES: &str = attribute!("lpad(to_hex(r.id),32,'0')");
