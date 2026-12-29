//! Shared extraction of observed evidence; progression belongs to the domain.
use crate::database::mysql as provider;

/// Aggregate event alias `e` once per unambiguous recipient. Only explicit JSON
/// true on a submission is positive password presence; arbitrary payloads are ignored.
pub(super) const FLAGS: &str = r#"
    max(CASE WHEN e.message='Email Sent' THEN 1 ELSE 0 END) AS accepted,
    max(CASE WHEN e.message='Email Opened' THEN 1 ELSE 0 END) AS opened,
    max(CASE WHEN e.message='Clicked Link' THEN 1 ELSE 0 END) AS clicked,
    max(CASE WHEN e.message='Submitted Data' THEN 1 ELSE 0 END) AS submitted,
    max(CASE WHEN e.message='Email Reported' THEN 1 ELSE 0 END) AS reported,
    max(CASE WHEN e.message='Submitted Data' THEN
        CASE WHEN json_valid(e.details) THEN
            CASE WHEN JSON_TYPE(JSON_EXTRACT(e.details,'$.password_present')) COLLATE utf8mb4_bin='BOOLEAN' AND JSON_EXTRACT(e.details,'$.password_present')=CAST('true' AS JSON) THEN 1 ELSE 0 END
        ELSE 0 END ELSE 0 END) AS credentials
"#;

crate::database::shared::engagement::repository!();
