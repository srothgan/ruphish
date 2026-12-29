//! Webhook delivery without the pacing of the server's worker.
use ruphish_application::{integrations::Worker, resources::Error};

/// Deliver one webhook after the other until none is due.
pub async fn deliver_webhooks(worker: &(impl Worker + ?Sized)) -> Result<(), Error> {
    let now = || ruphish_application::datetime::now().as_second();
    while let Some(claim) = worker.claim_webhook(now(), &[]).await? {
        worker.deliver_webhook(&claim).await?;
    }
    Ok(())
}
