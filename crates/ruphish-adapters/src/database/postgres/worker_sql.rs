//! Worker and integration-history statements shared with physical-work coverage.
pub(crate) const DELIVERY_PREPARING: &str = "UPDATE ruphish_delivery_attempt SET state='abandoned',finished=$1 WHERE state='preparing' AND EXISTS(SELECT 1 FROM ruphish_delivery d WHERE d.result_id=ruphish_delivery_attempt.result_id AND d.generation=ruphish_delivery_attempt.generation AND d.state='preparing' AND d.lease_until<=$2 AND d.campaign_id=$3)";

pub(crate) const DELIVERY_SUBMITTING: &str = "UPDATE ruphish_delivery_attempt SET state='unknown',finished=$1 WHERE state='submitting' AND EXISTS(SELECT 1 FROM ruphish_delivery d WHERE d.result_id=ruphish_delivery_attempt.result_id AND d.generation=ruphish_delivery_attempt.generation AND d.state='submitting' AND d.lease_until<=$2 AND d.campaign_id=$3)";

pub(crate) const MAILBOX: &str = "UPDATE ruphish_mailbox_runs SET finished=$1,code='interrupted' WHERE mailbox_id=$2 AND finished IS NULL";

pub(crate) const WEBHOOK: &str = "UPDATE ruphish_webhook_attempts SET finished=$1,code='outcome_unconfirmed' WHERE job_id=$2 AND finished IS NULL";

// Working hours of the campaigns that have due work; the calendar itself is evaluated in Rust.
pub(crate) const WORKING_HOURS: &str = "SELECT c.id,p.working_hours FROM ruphish_campaign_policy p JOIN campaigns c ON c.id=p.campaign_id WHERE p.working_hours IS NOT NULL AND c.status!='Completed' AND EXISTS(SELECT 1 FROM ruphish_delivery d WHERE d.campaign_id=c.id AND d.state IN ('ready','retry') AND d.due<=$1)";

macro_rules! eligible {
    () => {
        "c.id<>ALL($2::bigint[]) AND COALESCE(c.smtp_id,0)<>ALL($3::bigint[]) AND c.status!='Completed' AND EXISTS(SELECT 1 FROM ruphish_campaign_domains cd JOIN ruphish_domains domain ON domain.id=cd.domain_id WHERE cd.campaign_id=c.id AND domain.enabled=TRUE AND (SELECT eligible_until FROM ruphish_domain_policy WHERE id=domain.id)>$4) AND NOT EXISTS(SELECT 1 FROM ruphish_delivery busy JOIN campaigns bc ON bc.id=busy.campaign_id WHERE busy.state IN ('preparing','submitting') AND bc.smtp_id=c.smtp_id) AND NOT EXISTS(SELECT 1 FROM ruphish_profile_cooldown cool JOIN smtp p ON p.id=cool.profile_id WHERE cool.profile_id=c.smtp_id AND cool.revision=p.modified_date AND (cool.blocked=TRUE OR cool.until_time>$5))"
    };
}
macro_rules! claimed {
    () => {
        "d.*,c.user_id,c.template_id,c.page_id,c.smtp_id,c.url,(SELECT track_opens FROM ruphish_campaign_policy WHERE campaign_id=c.id) AS track_opens,r.r_id,r.email,r.first_name,r.last_name,r.position"
    };
}

// Eligibility and fairness depend only on the campaign, so they are decided once for each
// campaign with due work instead of for every message of its backlog. One index scan finds the
// earliest due time of each campaign, and the same index leads directly to its first message.
// Without the +0, PostgreSQL may walk the primary key from its start for every campaign instead.
// The oldest last claim comes first; its index also covers accepted and other historical states.
pub(crate) const CANDIDATE: &str = concat!(
    "SELECT ",
    claimed!(),
    ",max(next.last_claim) OVER () AS latest_claim FROM (SELECT (SELECT max(history.last_claim) FROM ruphish_delivery history WHERE history.campaign_id=c.id) AS last_claim,",
    "(SELECT min(first.result_id+0) FROM ruphish_delivery first WHERE first.campaign_id=c.id AND first.state IN ('ready','retry') AND first.due=work.due) AS result_id ",
    "FROM (SELECT campaign_id,min(due) AS due FROM ruphish_delivery WHERE state IN ('ready','retry') AND due<=$1 GROUP BY campaign_id) work ",
    "JOIN campaigns c ON c.id=work.campaign_id WHERE ",
    eligible!(),
    ") next JOIN ruphish_delivery d ON d.result_id=next.result_id JOIN campaigns c ON c.id=d.campaign_id JOIN results r ON r.id=d.result_id ORDER BY next.last_claim,d.due,d.result_id LIMIT 1"
);

// The chosen message again, once its campaign is locked: everything that qualified it may have
// changed since.
pub(crate) const RECHECK: &str = concat!(
    "SELECT ",
    claimed!(),
    " FROM ruphish_delivery d JOIN campaigns c ON c.id=d.campaign_id JOIN results r ON r.id=d.result_id WHERE d.state IN ('ready','retry') AND d.due<=$1 AND ",
    eligible!(),
    " AND d.result_id=$6"
);

pub(crate) const MAILBOX_HISTORY: &str =
    "SELECT * FROM ruphish_mailbox_runs WHERE mailbox_id=$1 ORDER BY id DESC LIMIT 30";

// The row lock and the deadline are taken together, so a moved deadline is never applied, and a
// campaign that an operator or the delivery queue is changing does not hold up the others.
pub(crate) const DUE_COMPLETION: &str = "SELECT id FROM campaigns WHERE complete_by<=$1 AND (status IS NULL OR status!='Completed') ORDER BY complete_by LIMIT 1 FOR UPDATE SKIP LOCKED";
