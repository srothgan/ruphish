//! Worker and integration-history statements shared with physical-work coverage.
pub(crate) const DELIVERY_PREPARING: &str = "UPDATE ruphish_delivery_attempt SET state='abandoned',finished=? WHERE state='preparing' AND (result_id,generation) IN (SELECT result_id,generation FROM ruphish_delivery WHERE state='preparing' AND lease_until<=?)";

pub(crate) const DELIVERY_SUBMITTING: &str = "UPDATE ruphish_delivery_attempt SET state='unknown',finished=? WHERE state='submitting' AND (result_id,generation) IN (SELECT result_id,generation FROM ruphish_delivery WHERE state='submitting' AND lease_until<=?)";

pub(crate) const MAILBOX: &str = r#"
                UPDATE ruphish_mailbox_runs
                SET finished=?,code='interrupted'
                WHERE finished IS NULL
                AND mailbox_id IN (SELECT id
                FROM ruphish_mailboxes
                WHERE lease<=?)
            "#;

pub(crate) const WEBHOOK: &str = r#"
                UPDATE ruphish_webhook_attempts
                SET finished=?,code='outcome_unconfirmed'
                WHERE finished IS NULL
                AND job_id IN (SELECT id
                FROM ruphish_webhook_jobs
                WHERE state='running'
                AND lease<=?)
            "#;

// Working hours of the campaigns that have due work; the calendar itself is evaluated in Rust.
pub(crate) const WORKING_HOURS: &str = "SELECT c.id,p.working_hours FROM ruphish_campaign_policy p JOIN campaigns c ON c.id=p.campaign_id WHERE p.working_hours IS NOT NULL AND c.status!='Completed' AND EXISTS(SELECT 1 FROM ruphish_delivery d WHERE d.campaign_id=c.id AND d.state IN ('ready','retry') AND d.due<=?)";

macro_rules! eligible {
    () => {
        "c.id NOT IN (SELECT value FROM json_each(?)) AND COALESCE(c.smtp_id,0) NOT IN (SELECT value FROM json_each(?)) AND c.status!='Completed' AND EXISTS(SELECT 1 FROM ruphish_campaign_domains cd JOIN ruphish_domains domain ON domain.id=cd.domain_id WHERE cd.campaign_id=c.id AND domain.enabled=1 AND (SELECT eligible_until FROM ruphish_domain_policy WHERE id=domain.id)>?) AND NOT EXISTS(SELECT 1 FROM ruphish_delivery busy JOIN campaigns bc ON bc.id=busy.campaign_id WHERE busy.state IN ('preparing','submitting') AND bc.smtp_id=c.smtp_id) AND NOT EXISTS(SELECT 1 FROM ruphish_profile_cooldown cool JOIN smtp p ON p.id=cool.profile_id WHERE cool.profile_id=c.smtp_id AND cool.revision=p.modified_date AND (cool.blocked=1 OR cool.until_time>?))"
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
// The oldest last claim comes first; its index also covers accepted and other historical states.
pub(crate) const CANDIDATE: &str = concat!(
    "SELECT ",
    claimed!(),
    ",max(next.last_claim) OVER () AS latest_claim FROM (SELECT (SELECT max(history.last_claim) FROM ruphish_delivery history WHERE history.campaign_id=c.id) AS last_claim,",
    "(SELECT min(first.result_id) FROM ruphish_delivery first WHERE first.campaign_id=c.id AND first.state IN ('ready','retry') AND first.due=work.due) AS result_id ",
    "FROM (SELECT campaign_id,min(due) AS due FROM ruphish_delivery WHERE state IN ('ready','retry') AND due<=? GROUP BY campaign_id) work ",
    "JOIN campaigns c ON c.id=work.campaign_id WHERE ",
    eligible!(),
    ") next JOIN ruphish_delivery d ON d.result_id=next.result_id JOIN campaigns c ON c.id=d.campaign_id JOIN results r ON r.id=d.result_id ORDER BY next.last_claim,d.due,d.result_id LIMIT 1"
);

pub(crate) const MAILBOX_HISTORY: &str =
    "SELECT * FROM ruphish_mailbox_runs WHERE mailbox_id=? ORDER BY id DESC LIMIT 30";

pub(crate) const DUE_COMPLETION: &str = "SELECT id FROM campaigns WHERE complete_by<=? AND (status IS NULL OR status!='Completed') ORDER BY complete_by LIMIT 1";
