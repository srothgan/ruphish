//! Shared extraction of observed evidence; progression belongs to the domain.
use crate::database::postgres as provider;

/// Aggregate event alias `e` once per unambiguous recipient. Only explicit JSON
/// true on a submission is positive password presence; arbitrary payloads are ignored.
pub(super) const FLAGS: &str = r#"
    COALESCE(bool_or(e.message='Email Sent'),FALSE) AS accepted,
    COALESCE(bool_or(e.message='Email Opened'),FALSE) AS opened,
    COALESCE(bool_or(e.message='Clicked Link'),FALSE) AS clicked,
    COALESCE(bool_or(e.message='Submitted Data'),FALSE) AS submitted,
    COALESCE(bool_or(e.message='Email Reported'),FALSE) AS reported,
    COALESCE(bool_or(CASE WHEN e.message='Submitted Data' AND e.details IS JSON OBJECT THEN
        COALESCE(e.details::jsonb->'password_present'='true'::jsonb,FALSE)
        ELSE FALSE END),FALSE) AS credentials
"#;

crate::database::shared::engagement::repository!();
