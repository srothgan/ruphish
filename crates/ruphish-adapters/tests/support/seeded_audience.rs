//! Raw seeds insert launched recipients directly. Run the provider's statement after such a
//! seed to leave the state launch would: each recipient without a reporting participant
//! receives one, and its recipient events are attributed to it. Rows that already have a
//! participant are left unchanged, so the statement can follow every seed step.
macro_rules! attribute {
    ($reference:literal) => {
        concat!(
            "INSERT INTO ruphish_participants(campaign_id,reference) SELECT r.campaign_id,",
            $reference,
            " FROM results r WHERE r.campaign_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM ruphish_participant_recipients l WHERE l.result_id=r.id);
INSERT INTO ruphish_participant_recipients(participant_id,result_id) SELECT p.id,r.id FROM results r JOIN ruphish_participants p ON p.campaign_id=r.campaign_id AND p.reference=",
            $reference,
            " WHERE NOT EXISTS(SELECT 1 FROM ruphish_participant_recipients l WHERE l.result_id=r.id);
UPDATE events SET participant_id=(SELECT l.participant_id FROM ruphish_participant_recipients l WHERE l.result_id=events.recipient_id) WHERE recipient_id IS NOT NULL AND participant_id IS NULL;"
        )
    };
}

pub const SQLITE: &str = attribute!("printf('%032x',r.id)");
#[allow(dead_code)] // Not every test binary seeds a server provider.
pub const MYSQL: &str = attribute!("LOWER(LPAD(HEX(r.id),32,'0'))");
#[allow(dead_code)] // Not every test binary seeds a server provider.
pub const POSTGRES: &str = attribute!("lpad(to_hex(r.id),32,'0')");
