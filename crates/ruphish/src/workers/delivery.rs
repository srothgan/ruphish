//! Supervised bounded campaign execution; the database owns runnable work.
use ruphish_adapters::smtp::Smtp;
use ruphish_application::{
    campaign::{Claim, DeliveryFailure, FailureKind, Queue, Stage},
    delivery::{Sender, Transport},
    resources::Error,
};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

pub(crate) struct Worker {
    pub queue: Arc<dyn Queue>,
    pub smtp: Arc<Smtp>,
}
fn now() -> i64 {
    ruphish_application::datetime::now().as_second()
}
/// Repeat only a durable write through a brief storage failure. After a lasting one,
/// the claim's lease recovers the delivery.
async fn persist<T, F: Future<Output = Result<T, Error>>>(
    mut write: impl FnMut() -> F,
) -> Result<T, Error> {
    for attempt in 0..3 {
        if let Ok(value) = write().await {
            return Ok(value);
        }
        tokio::time::sleep(Duration::from_millis(100 * (1 << attempt))).await;
    }
    write().await
}
/// End a claim this worker no longer pursues. Only an unarmed one can be sent again;
/// an armed one keeps its unknown outcome.
async fn abandon(queue: &dyn Queue, claim: &Claim) -> Result<(), Error> {
    if persist(|| queue.release(claim, now())).await? {
        return Ok(());
    }
    let unknown = DeliveryFailure::new(FailureKind::Unknown, Stage::Acceptance, None);
    persist(|| queue.finish(claim, Err(unknown.clone()), now())).await
}
/// Submit the message at most once. Without an outcome, nothing was submitted.
async fn attempt(
    queue: &dyn Queue,
    smtp: Arc<impl Sender + Transport + 'static>,
    claim: &Claim,
) -> Result<Option<Result<(), DeliveryFailure>>, Error> {
    let message = claim.message.clone();
    let composer = smtp.clone();
    let mail = match tokio::task::spawn_blocking(move || composer.compose(&message)).await {
        Ok(Ok(mail)) => mail,
        // Composing the same content again would panic again.
        Err(e) if !e.is_panic() => return Err(Error::Internal),
        Ok(Err(_)) | Err(_) => {
            return Ok(Some(Err(DeliveryFailure::new(
                FailureKind::Permanent,
                Stage::Content,
                None,
            ))));
        }
    };
    let pending = match smtp.prepare(&claim.message.profile, mail).await {
        Ok(pending) => pending,
        Err(e) if e.stage == Stage::Capacity => return Ok(None),
        Err(e) => return Ok(Some(Err(e))),
    };
    if !queue.arm(claim, now()).await? {
        return Ok(None);
    }
    Ok(Some(pending.submit().await))
}
async fn execute(
    queue: &dyn Queue,
    smtp: Arc<impl Sender + Transport + 'static>,
    claim: &Claim,
) -> Result<(), Error> {
    match attempt(queue, smtp, claim).await {
        Ok(Some(outcome)) => persist(|| queue.finish(claim, outcome.clone(), now())).await,
        unsent => {
            abandon(queue, claim).await?;
            unsent.map(|_| ())
        }
    }
}
impl Worker {
    pub async fn run(self, stop: CancellationToken) -> Result<(), std::io::Error> {
        let mut tasks: JoinSet<(i64, Result<(), Error>)> = JoinSet::new();
        let mut active = HashMap::<i64, Arc<Claim>>::new();
        let mut backoff = crate::workers::backoff::Backoff::new();
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let result = async {
            loop {
                tokio::select! {
                    biased;
                    _ = stop.cancelled() => return Ok::<_, std::io::Error>(()),
                    joined = tasks.join_next(), if !tasks.is_empty() => {
                        let (id, outcome) = joined
                            .ok_or_else(|| std::io::Error::other("Campaign worker lost task"))?
                            .map_err(std::io::Error::other)?;
                        active.remove(&id);
                        if outcome.is_err() {
                            // The durable lease retains ambiguous submission state. Never rerun SMTP here.
                            let delay = backoff.failed();
                            tracing::warn!(retry_seconds = delay.as_secs(), "campaign_outcome_storage_unavailable");
                        }
                    },
                    _ = tick.tick() => {
                        if !backoff.ready() {
                            continue;
                        }
                        while tasks.len() < 4 && !stop.is_cancelled() {
                            let claim = match self.queue.claim(now()).await {
                                Ok(claim) => {
                                    backoff.succeeded();
                                    claim
                                },
                                Err(_) => {
                                    let delay = backoff.failed();
                                    tracing::warn!(retry_seconds = delay.as_secs(), "campaign_queue_storage_unavailable");
                                    break;
                                }
                            };
                            let Some(claim) = claim else { break };
                            let id = claim.result_id;
                            let claim = Arc::new(claim);
                            active.insert(id, claim.clone());
                            let queue = self.queue.clone();
                            let smtp = self.smtp.clone();
                            tasks.spawn(async move { (id, execute(queue.as_ref(), smtp, &claim).await) });
                        }
                    }
                }
            }
        }.await;
        let drained = tokio::time::timeout(Duration::from_secs(7), async {
            while let Some(task) = tasks.join_next().await {
                let (id, outcome) = task.map_err(std::io::Error::other)?;
                active.remove(&id);
                outcome.map_err(std::io::Error::other)?;
            }
            Ok::<_, std::io::Error>(())
        })
        .await;
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
        for claim in active.values() {
            abandon(self.queue.as_ref(), claim)
                .await
                .map_err(std::io::Error::other)?;
        }
        result?;
        if let Ok(result) = drained {
            result?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruphish_application::{
        delivery::{MessageInput, PreparedMail, ReviewMail, Submission},
        resources::{Profile, Recipient, Template},
    };
    use std::sync::Mutex;

    /// Storage whose submission marker fails, either before or after it is stored.
    #[derive(Default)]
    struct FailingQueue {
        marker_stored: bool,
        rejected_releases: Mutex<usize>,
        writes: Mutex<Vec<&'static str>>,
    }
    #[async_trait::async_trait]
    impl Queue for FailingQueue {
        async fn release(&self, _: &Claim, _: i64) -> Result<bool, Error> {
            let mut rejected = self.rejected_releases.lock().unwrap();
            if *rejected > 0 {
                *rejected -= 1;
                return Err(Error::Internal);
            }
            self.writes.lock().unwrap().push("release");
            Ok(!self.marker_stored)
        }
        async fn claim(&self, _: i64) -> Result<Option<Claim>, Error> {
            Ok(None)
        }
        async fn arm(&self, _: &Claim, _: i64) -> Result<bool, Error> {
            Err(Error::Internal)
        }
        async fn finish(
            &self,
            _: &Claim,
            outcome: Result<(), DeliveryFailure>,
            _: i64,
        ) -> Result<(), Error> {
            let failure = outcome.unwrap_err();
            self.writes
                .lock()
                .unwrap()
                .push(match (failure.kind, failure.stage) {
                    (FailureKind::Permanent, Stage::Content) => "content failure",
                    (FailureKind::Unknown, Stage::Acceptance) => "unknown outcome",
                    _ => "other failure",
                });
            Ok(())
        }
    }
    struct Mailer {
        panics: bool,
    }
    struct Unsubmitted;
    #[async_trait::async_trait]
    impl Submission for Unsubmitted {
        async fn submit(self: Box<Self>) -> Result<(), DeliveryFailure> {
            panic!("content must not be submitted without a stored marker")
        }
    }
    #[async_trait::async_trait]
    impl Transport for Mailer {
        async fn prepare(
            &self,
            _: &Profile,
            _: PreparedMail,
        ) -> Result<Box<dyn Submission>, DeliveryFailure> {
            Ok(Box::new(Unsubmitted))
        }
    }
    #[async_trait::async_trait]
    impl Sender for Mailer {
        fn review(&self, _: &MessageInput) -> Result<ReviewMail, Error> {
            Err(Error::Internal)
        }
        fn compose(&self, _: &MessageInput) -> Result<PreparedMail, Error> {
            assert!(!self.panics, "injected composition panic");
            Ok(PreparedMail {
                from: String::new(),
                to: String::new(),
                bytes: Vec::new(),
            })
        }
        async fn send(&self, _: &Profile, _: PreparedMail) -> Result<(), Error> {
            Err(Error::Internal)
        }
        async fn connect(&self, _: &Profile) -> Result<(), Error> {
            Err(Error::Internal)
        }
    }
    fn claim() -> Claim {
        Claim {
            result_id: 1,
            campaign_id: 1,
            generation: 1,
            revisions: Default::default(),
            message: MessageInput {
                track_opens: false,
                message_id: None,
                recipient: Recipient::default(),
                template: Template::default(),
                template_id: 1,
                page_id: 1,
                profile: Profile::default(),
                url: String::new(),
                rid: String::new(),
            },
        }
    }

    #[tokio::test]
    async fn a_composition_panic_is_a_final_content_failure() {
        let queue = FailingQueue::default();
        let result = execute(&queue, Arc::new(Mailer { panics: true }), &claim()).await;
        assert!(result.is_ok());
        assert_eq!(*queue.writes.lock().unwrap(), ["content failure"]);
    }

    #[tokio::test]
    async fn a_failed_marker_releases_the_claim_through_a_brief_storage_failure() {
        let queue = FailingQueue {
            rejected_releases: Mutex::new(2),
            ..FailingQueue::default()
        };
        let result = execute(&queue, Arc::new(Mailer { panics: false }), &claim()).await;
        assert!(
            result.is_err(),
            "the storage failure must still slow the worker"
        );
        assert_eq!(*queue.writes.lock().unwrap(), ["release"]);
    }

    #[tokio::test]
    async fn a_marker_stored_without_confirmation_is_never_released_for_another_send() {
        let queue = FailingQueue {
            marker_stored: true,
            ..FailingQueue::default()
        };
        let result = execute(&queue, Arc::new(Mailer { panics: false }), &claim()).await;
        assert!(result.is_err());
        assert_eq!(
            *queue.writes.lock().unwrap(),
            ["release", "unknown outcome"]
        );
    }
}
