//! Independent starting times for each sending profile or webhook endpoint of this process.
use std::{collections::HashMap, time::Duration};
use tokio::time::Instant;

pub(crate) struct Pace {
    interval: Duration,
    starts: HashMap<i64, Instant>,
}
impl Pace {
    pub(crate) fn new(interval: Duration) -> Self {
        Self {
            interval,
            starts: HashMap::new(),
        }
    }
    pub(crate) fn waits(&self, id: i64) -> bool {
        self.starts
            .get(&id)
            .is_some_and(|start| *start > Instant::now())
    }
    pub(crate) fn waiting(&self) -> Vec<i64> {
        let ids = self.starts.keys().copied();
        ids.filter(|id| self.waits(*id)).collect()
    }
    /// The next moment at which one of the waiting may continue.
    pub(crate) fn next(&self) -> Option<Instant> {
        let now = Instant::now();
        let starts = self.starts.values().copied();
        starts.filter(|start| *start > now).min()
    }
    /// Counts from the planned start, so small delays do not add up.
    pub(crate) fn start(&mut self, id: i64) {
        let now = Instant::now();
        let interval = self.interval;
        self.starts.retain(|_, start| *start + interval > now);
        if !interval.is_zero() {
            let planned = self.starts.get(&id).copied().unwrap_or(now);
            self.starts.insert(id, planned + interval);
        }
    }
    /// Start nothing for this one until the pause ends.
    pub(crate) fn pause(&mut self, id: i64, pause: Duration) {
        let end = Instant::now() + pause;
        let start = self.starts.entry(id).or_insert(end);
        *start = end.max(*start);
    }
}
