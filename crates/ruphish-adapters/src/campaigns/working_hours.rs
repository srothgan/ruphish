//! Stored working hours: one JSON value per campaign, or NULL when sending is unrestricted.
use ruphish_application::{
    campaign::working_hours::{Definition, WorkingHours},
    resources::Error,
};

pub(crate) fn encode(hours: Option<&WorkingHours>) -> Result<Option<String>, Error> {
    hours
        .map(|hours| serde_json::to_string(&Definition::from(hours)))
        .transpose()
        .map_err(|_| Error::Internal)
}

/// Reject damaged values: treating them as absent would lift the restriction.
pub(crate) fn decode(stored: Option<String>) -> Result<Option<WorkingHours>, Error> {
    stored
        .map(|value| {
            serde_json::from_str::<Definition>(&value)
                .map_err(|_| Error::Internal)?
                .policy()
                .map_err(|_| Error::Internal)
        })
        .transpose()
}
