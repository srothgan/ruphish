//! Paced webhook delivery; the database owns the jobs, their retries and their leases.
use crate::workers::{backoff::Backoff, pace::Pace};
use ruphish_application::{integrations, resources::Error};
use std::{collections::HashSet, sync::Arc, time::Duration};
use tokio::{task::JoinSet, time::Instant};
use tokio_util::sync::CancellationToken;

/// Deliveries in progress at the same time, over all endpoints.
const SLOTS: usize = 4;
/// How often the jobs are checked for new events and due retries.
const CHECK: Duration = Duration::from_secs(2);

pub(crate) struct Worker {
    pub integrations: Arc<dyn integrations::Worker>,
    /// Shortest time between the starts of two deliveries to one endpoint.
    pub interval: Duration,
}
type Delivery = (i64, Result<Option<Duration>, Error>);

impl Worker {
    /// Each endpoint receives one delivery at a time. A slow one therefore occupies a single slot,
    /// and a rejected one is paused before another of its events uses up an attempt.
    pub(crate) async fn run(self, stop: CancellationToken) -> Result<(), std::io::Error> {
        // Dropped at shutdown: the lease of an unanswered delivery leads to its next attempt.
        let mut tasks: JoinSet<Delivery> = JoinSet::new();
        let mut active = HashSet::new();
        let mut pace = Pace::new(self.interval);
        let mut backoff = Backoff::new();
        let mut tick = tokio::time::interval(CHECK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let next = pace.next();
            tokio::select! {
                biased;
                () = stop.cancelled() => return Ok(()),
                Some(joined) = tasks.join_next() => {
                    let (webhook, outcome) = joined.map_err(std::io::Error::other)?;
                    active.remove(&webhook);
                    match outcome {
                        Ok(Some(pause)) => pace.pause(webhook, pause),
                        Ok(None) => {}
                        Err(_) => unavailable(&mut backoff),
                    }
                }
                _ = tick.tick() => {}
                () = tokio::time::sleep_until(next.unwrap_or_else(Instant::now)), if next.is_some() => {}
            }
            while tasks.len() < SLOTS && backoff.ready() {
                let mut waiting = pace.waiting();
                waiting.extend(&active);
                let now = ruphish_application::datetime::now().as_second();
                let claim = tokio::select! {
                    biased;
                    () = stop.cancelled() => return Ok(()),
                    claim = self.integrations.claim_webhook(now, &waiting) => claim,
                };
                let claim = match claim {
                    Ok(claim) => claim,
                    Err(_) => {
                        unavailable(&mut backoff);
                        break;
                    }
                };
                backoff.succeeded();
                let Some(claim) = claim else { break };
                active.insert(claim.webhook);
                pace.start(claim.webhook);
                let integrations = self.integrations.clone();
                tasks.spawn(
                    async move { (claim.webhook, integrations.deliver_webhook(&claim).await) },
                );
            }
        }
    }
}
fn unavailable(backoff: &mut Backoff) {
    let delay = backoff.failed();
    tracing::warn!(
        retry_seconds = delay.as_secs(),
        "webhook_storage_unavailable"
    );
}
