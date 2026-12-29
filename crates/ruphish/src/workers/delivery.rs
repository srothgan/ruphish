//! Supervised bounded campaign execution; the database owns runnable work.
use crate::workers::pace::Pace;
use ruphish_adapters::smtp::Smtp;
use ruphish_application::{
    campaign::{self, Claim, DeliveryFailure, FailureKind, Queue, Stage},
    delivery::{Sender, Transport},
    resources::Error,
};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{task::JoinSet, time::Instant};
use tokio_util::sync::CancellationToken;

/// Messages in progress at the same time, over all sending profiles.
const SLOTS: usize = 4;
/// How often the queue is checked for newly due messages and expired leases.
const CHECK: Duration = Duration::from_millis(500);
/// How often the lease of a message in progress is renewed. Three renewals can fail, or wait for
/// a busy database, before the claim is lost.
const RENEWAL: Duration = Duration::from_secs(campaign::LEASE as u64 / 4);

pub(crate) struct Worker<T = Smtp> {
    pub queue: Arc<dyn Queue>,
    pub smtp: Arc<T>,
    /// Shortest time between the starts of two messages of one sending profile.
    pub interval: Duration,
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
/// Renew the lease until the message ends. A lost claim is left to its new owner: `arm` refuses
/// it, and an outcome that arrives late still replaces an unknown one.
async fn hold(queue: &dyn Queue, claim: &Claim) -> std::convert::Infallible {
    let mut wait = RENEWAL;
    loop {
        tokio::time::sleep(wait).await;
        wait = match queue.renew(claim, now()).await {
            Ok(true) => RENEWAL,
            Ok(false) => std::future::pending().await,
            Err(_) => {
                tracing::warn!("campaign_lease_storage_unavailable");
                RENEWAL / 10
            }
        };
    }
}
/// Whether the claim ended with a recorded outcome rather than being released.
async fn execute(
    queue: &dyn Queue,
    smtp: Arc<impl Sender + Transport + 'static>,
    claim: &Claim,
) -> Result<bool, Error> {
    tokio::select! {
        biased;
        ended = process(queue, smtp, claim) => ended,
        never = hold(queue, claim) => match never {},
    }
}
async fn process(
    queue: &dyn Queue,
    smtp: Arc<impl Sender + Transport + 'static>,
    claim: &Claim,
) -> Result<bool, Error> {
    match attempt(queue, smtp, claim).await {
        Ok(Some(outcome)) => {
            persist(|| queue.finish(claim, outcome.clone(), now())).await?;
            Ok(true)
        }
        unsent => {
            abandon(queue, claim).await?;
            unsent.map(|_| false)
        }
    }
}
impl<T: Sender + Transport + 'static> Worker<T> {
    pub async fn run(self, stop: CancellationToken) -> Result<(), std::io::Error> {
        let mut tasks: JoinSet<(i64, Result<bool, Error>)> = JoinSet::new();
        let mut active = HashMap::<i64, Arc<Claim>>::new();
        let mut backoff = crate::workers::backoff::Backoff::new();
        let mut pace = Pace::new(self.interval);
        let mut tick = tokio::time::interval(CHECK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let result = async {
            loop {
                let next = pace.next();
                let look = tokio::select! {
                    biased;
                    _ = stop.cancelled() => return Ok::<_, std::io::Error>(()),
                    joined = tasks.join_next(), if !tasks.is_empty() => {
                        let (id, outcome) = joined
                            .ok_or_else(|| std::io::Error::other("Campaign worker lost task"))?
                            .map_err(std::io::Error::other)?;
                        let claim = active.remove(&id);
                        match outcome {
                            // Only the freed profile or the freed last slot lets another message
                            // start now. A released one would be claimed again without end.
                            Ok(finished) => {
                                let profile = claim.is_some_and(|claim| !pace.waits(claim.profile_id));
                                finished && (profile || tasks.len() + 1 == SLOTS)
                            }
                            Err(_) => {
                                // The durable lease retains ambiguous submission state. Never rerun SMTP here.
                                let delay = backoff.failed();
                                tracing::warn!(retry_seconds = delay.as_secs(), "campaign_outcome_storage_unavailable");
                                false
                            }
                        }
                    },
                    _ = tick.tick() => true,
                    () = tokio::time::sleep_until(next.unwrap_or_else(Instant::now)), if next.is_some() => true,
                };
                if !look || !backoff.ready() {
                    continue;
                }
                tick.reset();
                while tasks.len() < SLOTS && !stop.is_cancelled() {
                    let claim = match self.queue.claim(now(), &pace.waiting()).await {
                        Ok(claim) => {
                            backoff.succeeded();
                            claim
                        }
                        Err(_) => {
                            let delay = backoff.failed();
                            tracing::warn!(
                                retry_seconds = delay.as_secs(),
                                "campaign_queue_storage_unavailable"
                            );
                            break;
                        }
                    };
                    let Some(claim) = claim else { break };
                    let id = claim.result_id;
                    let claim = Arc::new(claim);
                    active.insert(id, claim.clone());
                    pace.start(claim.profile_id);
                    let queue = self.queue.clone();
                    let smtp = self.smtp.clone();
                    tasks.spawn(async move { (id, execute(queue.as_ref(), smtp, &claim).await) });
                }
            }
        }
        .await;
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
        async fn renew(&self, _: &Claim, _: i64) -> Result<bool, Error> {
            panic!("a short message needs no renewal")
        }
        async fn release(&self, _: &Claim, _: i64) -> Result<bool, Error> {
            let mut rejected = self.rejected_releases.lock().unwrap();
            if *rejected > 0 {
                *rejected -= 1;
                return Err(Error::Internal);
            }
            self.writes.lock().unwrap().push("release");
            Ok(!self.marker_stored)
        }
        async fn claim(&self, _: i64, _: &[i64]) -> Result<Option<Claim>, Error> {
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
            profile_id: 1,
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

    /// An endless backlog for each profile; one message at a time per profile, as in storage.
    struct Backlog {
        profiles: Vec<i64>,
        started: Instant,
        active: Mutex<HashMap<i64, i64>>,
        claims: Mutex<Vec<(i64, Duration)>>,
    }
    impl Backlog {
        /// Runs the worker for `time` and returns when each profile's messages started.
        async fn run(
            profiles: &[i64],
            interval: Duration,
            mailer: Paced,
            time: Duration,
        ) -> Vec<(i64, Duration)> {
            let queue = Arc::new(Self {
                profiles: profiles.to_vec(),
                started: Instant::now(),
                active: Mutex::default(),
                claims: Mutex::default(),
            });
            let stop = CancellationToken::new();
            let worker = Worker {
                queue: queue.clone(),
                smtp: Arc::new(mailer),
                interval,
            };
            let running = tokio::spawn(worker.run(stop.clone()));
            tokio::time::sleep(time).await;
            stop.cancel();
            running.await.unwrap().unwrap();
            queue.claims.lock().unwrap().clone()
        }
    }
    #[async_trait::async_trait]
    impl Queue for Backlog {
        async fn renew(&self, _: &Claim, _: i64) -> Result<bool, Error> {
            panic!("a short message needs no renewal")
        }
        async fn release(&self, claim: &Claim, _: i64) -> Result<bool, Error> {
            self.active.lock().unwrap().remove(&claim.profile_id);
            Ok(true)
        }
        async fn claim(&self, _: i64, waiting: &[i64]) -> Result<Option<Claim>, Error> {
            let mut active = self.active.lock().unwrap();
            let free = |id: &&i64| !waiting.contains(id) && !active.contains_key(id);
            let Some(profile) = self.profiles.iter().find(free).copied() else {
                return Ok(None);
            };
            let mut claims = self.claims.lock().unwrap();
            claims.push((profile, self.started.elapsed()));
            let result = claims.len() as i64;
            active.insert(profile, result);
            Ok(Some(Claim {
                result_id: result,
                profile_id: profile,
                ..claim()
            }))
        }
        async fn arm(&self, _: &Claim, _: i64) -> Result<bool, Error> {
            Ok(true)
        }
        async fn finish(
            &self,
            claim: &Claim,
            _: Result<(), DeliveryFailure>,
            _: i64,
        ) -> Result<(), Error> {
            self.active.lock().unwrap().remove(&claim.profile_id);
            Ok(())
        }
    }
    /// A mail server that takes `time` for each message, or has no capacity left.
    struct Paced {
        time: Duration,
        full: bool,
    }
    struct Accepted(Duration);
    #[async_trait::async_trait]
    impl Submission for Accepted {
        async fn submit(self: Box<Self>) -> Result<(), DeliveryFailure> {
            tokio::time::sleep(self.0).await;
            Ok(())
        }
    }
    #[async_trait::async_trait]
    impl Transport for Paced {
        async fn prepare(
            &self,
            _: &Profile,
            _: PreparedMail,
        ) -> Result<Box<dyn Submission>, DeliveryFailure> {
            if self.full {
                return Err(DeliveryFailure::new(
                    FailureKind::Retryable,
                    Stage::Capacity,
                    None,
                ));
            }
            Ok(Box::new(Accepted(self.time)))
        }
    }
    #[async_trait::async_trait]
    impl Sender for Paced {
        fn review(&self, message: &MessageInput) -> Result<ReviewMail, Error> {
            Mailer { panics: false }.review(message)
        }
        fn compose(&self, message: &MessageInput) -> Result<PreparedMail, Error> {
            Mailer { panics: false }.compose(message)
        }
        async fn send(&self, profile: &Profile, mail: PreparedMail) -> Result<(), Error> {
            Mailer { panics: false }.send(profile, mail).await
        }
        async fn connect(&self, profile: &Profile) -> Result<(), Error> {
            Mailer { panics: false }.connect(profile).await
        }
    }
    const MESSAGE: Duration = Duration::from_millis(100);
    fn starts(claims: &[(i64, Duration)], profile: i64) -> Vec<Duration> {
        let own = claims.iter().filter(|(id, _)| *id == profile);
        own.map(|(_, at)| *at).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn each_profile_keeps_the_interval_on_its_own() {
        for (interval, expected) in [(500, 20), (2000, 5), (700, 15)] {
            let interval = Duration::from_millis(interval);
            let mailer = Paced {
                time: MESSAGE,
                full: false,
            };
            let time = Duration::from_millis(9_950);
            let claims = Backlog::run(&[1, 2], interval, mailer, time).await;
            for profile in [1, 2] {
                let starts = starts(&claims, profile);
                assert!(
                    starts.windows(2).all(|pair| pair[1] - pair[0] >= interval),
                    "{starts:?}"
                );
                assert_eq!(starts.len(), expected, "{interval:?}: {starts:?}");
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn without_an_interval_a_profile_sends_its_next_message_at_once() {
        let mailer = Paced {
            time: MESSAGE,
            full: false,
        };
        let time = Duration::from_millis(9_950);
        // More profiles than slots: each finished message frees its slot for another profile.
        let claims = Backlog::run(&[1, 2, 3, 4, 5], Duration::ZERO, mailer, time).await;
        assert!((390..=400).contains(&claims.len()), "{}", claims.len());
    }

    #[tokio::test(start_paused = true)]
    async fn a_released_message_waits_for_the_next_check_instead_of_looping() {
        let mailer = Paced {
            time: MESSAGE,
            full: true,
        };
        let claims = Backlog::run(&[1], Duration::ZERO, mailer, Duration::from_secs(10)).await;
        assert!((19..=21).contains(&claims.len()), "{claims:?}");
    }

    /// One slow message whose renewals fail for a while, as a busy database makes them.
    struct SlowMessage {
        started: Instant,
        busy: std::ops::Range<u64>,
        /// When the claim was still renewed, in seconds.
        renewals: Mutex<Vec<u64>>,
        finished: Mutex<Option<Duration>>,
    }
    #[async_trait::async_trait]
    impl Queue for SlowMessage {
        async fn release(&self, _: &Claim, _: i64) -> Result<bool, Error> {
            Ok(true)
        }
        async fn claim(&self, _: i64, _: &[i64]) -> Result<Option<Claim>, Error> {
            Ok(None)
        }
        async fn renew(&self, _: &Claim, _: i64) -> Result<bool, Error> {
            // Each failing attempt waits for the database first.
            let at = self.started.elapsed().as_secs();
            if self.busy.contains(&at) {
                tokio::time::sleep(Duration::from_secs(5)).await;
                return Err(Error::Internal);
            }
            self.renewals.lock().unwrap().push(at);
            Ok(true)
        }
        async fn arm(&self, _: &Claim, _: i64) -> Result<bool, Error> {
            Ok(true)
        }
        async fn finish(
            &self,
            _: &Claim,
            outcome: Result<(), DeliveryFailure>,
            _: i64,
        ) -> Result<(), Error> {
            assert!(outcome.is_ok());
            *self.finished.lock().unwrap() = Some(self.started.elapsed());
            Ok(())
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_message_keeps_its_lease_through_a_busy_database() {
        let queue = SlowMessage {
            started: Instant::now(),
            busy: 100..160,
            renewals: Mutex::default(),
            finished: Mutex::default(),
        };
        let time = Duration::from_secs(900);
        let mailer = Arc::new(Paced { time, full: false });
        assert!(execute(&queue, mailer, &claim()).await.unwrap());
        assert_eq!(*queue.finished.lock().unwrap(), Some(time));
        let mut renewals = vec![0];
        renewals.extend(queue.renewals.lock().unwrap().iter());
        renewals.push(time.as_secs());
        assert!(
            renewals
                .windows(2)
                .all(|pair| pair[1] - pair[0] < campaign::LEASE as u64),
            "the lease never ran out: {renewals:?}"
        );
    }
}
