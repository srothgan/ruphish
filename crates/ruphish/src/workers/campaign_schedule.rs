//! Completes campaigns at their planned deadline; the database owns which campaigns are due.
use ruphish_application::{campaign::deadline::Completion, resources::Error};
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

pub(crate) struct Worker {
    pub(crate) campaigns: Arc<dyn Completion>,
}
impl Worker {
    /// Complete every campaign that is due now, each in its own transaction.
    pub(crate) async fn complete_due(&self) -> Result<(), Error> {
        while let Some(campaign_id) = self
            .campaigns
            .complete_due(ruphish_application::datetime::now().as_second())
            .await?
        {
            tracing::info!(campaign_id, "campaign_completed_at_deadline");
        }
        Ok(())
    }

    pub(crate) async fn run(self, cancel: CancellationToken) -> Result<(), std::io::Error> {
        let mut backoff = crate::workers::backoff::Backoff::new();
        loop {
            let result = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Ok(()),
                result = self.complete_due() => result,
            };
            let delay = if result.is_err() {
                let delay = backoff.failed();
                tracing::warn!(
                    retry_seconds = delay.as_secs(),
                    "campaign_schedule_storage_unavailable"
                );
                delay
            } else {
                backoff.succeeded();
                Duration::from_secs(1)
            };
            tokio::select! {
                _ = cancel.cancelled() => return Ok(()),
                _ = tokio::time::sleep(delay) => {}
            }
        }
    }
}
