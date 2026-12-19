use crate::{
    devfee::DevFee,
    jobs::Job,
    nodes::{Nodes, name},
    stats::{BlockStatus, FoundBlock, Stats},
};
use std::{
    collections::{BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use tenrai_mining::{console::Tally, node::Submission};
use tenrai_primitives::Hash384;
use tenrai_traidag::WorkHeader;
use tokio::{
    sync::Notify,
    time::{Duration, sleep},
};

const COMPLETED_CANDIDATES: usize = 4_096;
const CANDIDATE_RETRY_INITIAL_MILLIS: u64 = 100;
const CANDIDATE_RETRY_MAX_DELAY: Duration = Duration::from_millis(1_600);
const CANDIDATE_RETRY_MAX_SHIFT: u32 = 4;

/// Newest blocks go to the node first; when full, the oldest gives way: it has the least window left.
struct Waiting<T> {
    items: Mutex<VecDeque<T>>,
    ready: Notify,
    capacity: usize,
}

impl<T> Waiting<T> {
    fn new(capacity: usize) -> Self {
        Self {
            items: Mutex::new(VecDeque::new()),
            ready: Notify::new(),
            capacity: capacity.max(1),
        }
    }

    /// Returns the item that gave way.
    fn push(&self, item: T) -> Option<T> {
        let mut items = self
            .items
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let evicted = (items.len() >= self.capacity)
            .then(|| items.pop_front())
            .flatten();
        items.push_back(item);
        drop(items);
        self.ready.notify_one();
        evicted
    }

    async fn pop(&self) -> T {
        loop {
            let ready = self.ready.notified();
            tokio::pin!(ready);
            ready.as_mut().enable();
            let newest = self
                .items
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .pop_back();
            if let Some(item) = newest {
                return item;
            }
            ready.await;
        }
    }
}

pub(crate) struct CandidateSettings {
    /// Blocks sent to the node at once.
    pub(crate) workers: usize,
    /// Blocks that may wait for the node.
    pub(crate) capacity: usize,
    pub(crate) devfee: Option<Arc<DevFee>>,
    /// Where refused blocks are saved.
    pub(crate) block_dir: Option<PathBuf>,
}

pub(crate) struct CandidateQueue {
    waiting: Waiting<Candidate>,
    state: Mutex<CandidateState>,
    found: Arc<Tally>,
    stats: Arc<Stats>,
    devfee: Option<Arc<DevFee>>,
    block_dir: Option<PathBuf>,
}

struct Candidate {
    found: FoundBlock,
    /// The address of the session that found the block; the block pays it unless it is a
    /// developer fee block.
    owner: String,
    job: Job,
    header: WorkHeader,
}

#[derive(Default)]
struct CandidateState {
    pending: BTreeSet<Hash384>,
    completed: BTreeSet<Hash384>,
    completion_order: VecDeque<Hash384>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CandidateEnqueue {
    Queued,
    Duplicate,
    Closed,
}

impl CandidateQueue {
    pub(crate) fn start(
        nodes: Arc<Nodes>,
        found: Arc<Tally>,
        stats: Arc<Stats>,
        registration_height: Arc<AtomicU64>,
        settings: CandidateSettings,
    ) -> Arc<Self> {
        let CandidateSettings {
            workers,
            capacity,
            devfee,
            block_dir,
        } = settings;
        let queue = Arc::new(Self {
            waiting: Waiting::new(capacity),
            state: Mutex::new(CandidateState::default()),
            found: Arc::clone(&found),
            stats: Arc::clone(&stats),
            devfee,
            block_dir,
        });
        for _ in 0..workers {
            tokio::spawn(run_worker(
                Arc::clone(&queue),
                Arc::clone(&nodes),
                Arc::clone(&found),
                Arc::clone(&stats),
                Arc::clone(&registration_height),
            ));
        }
        queue
    }

    pub(crate) fn enqueue(
        &self,
        login: &str,
        address: &str,
        worker: &str,
        job: Job,
        header: WorkHeader,
    ) -> CandidateEnqueue {
        let id = header.block_id();
        let Ok(mut state) = self.state.lock() else {
            return CandidateEnqueue::Closed;
        };
        if !state.reserve(id) {
            return CandidateEnqueue::Duplicate;
        }
        drop(state);

        let dev_fee = job.pays_developer();
        let paid = match (&self.devfee, dev_fee) {
            (Some(fee), true) => fee.address(),
            _ => address,
        };
        let candidate = Candidate {
            found: FoundBlock {
                login: login.to_owned(),
                address: paid.to_owned(),
                worker: worker.to_owned(),
                id,
                height: job.anchor_height(),
                dev_fee,
            },
            owner: address.to_owned(),
            job,
            header,
        };
        if let Some(evicted) = self.waiting.push(candidate) {
            self.settle(&evicted, false);
            let reason = "newer blocks took its place while the node was busy";
            self.stats.block(
                &evicted.found,
                BlockStatus::Rejected,
                Some(reason.to_owned()),
            );
            self.found.rejected(reason.to_owned());
            self.finish(evicted.found.id);
        }
        CandidateEnqueue::Queued
    }

    async fn next(&self) -> Candidate {
        self.waiting.pop().await
    }

    fn finish(&self, id: Hash384) {
        if let Ok(mut state) = self.state.lock() {
            state.finish(id);
        }
    }

    /// Tells the developer fee ledger how a block ended. Only accepted blocks count; a fee block
    /// that was not accepted gives the turn back, so the next block of that address is tried again.
    fn settle(&self, candidate: &Candidate, accepted: bool) {
        let Some(fee) = &self.devfee else { return };
        if accepted {
            fee.accepted(&candidate.owner, candidate.found.dev_fee);
            if candidate.found.dev_fee {
                tracing::info!(
                    "block {} at height {} from {} was the developer fee block ({} of {} accepted blocks, {} %)",
                    &candidate.found.id.to_hex()[..16],
                    candidate.found.height,
                    candidate.found.worker,
                    fee.fee_blocks(),
                    fee.fee_blocks() + fee.miner_blocks(),
                    fee.percent()
                );
            }
        } else if candidate.found.dev_fee {
            fee.release_turn(&candidate.owner);
        }
    }
}

impl CandidateState {
    fn reserve(&mut self, id: Hash384) -> bool {
        if self.pending.contains(&id) || self.completed.contains(&id) {
            return false;
        }
        self.pending.insert(id)
    }

    fn finish(&mut self, id: Hash384) {
        self.pending.remove(&id);
        if !self.completed.insert(id) {
            return;
        }
        self.completion_order.push_back(id);
        while self.completion_order.len() > COMPLETED_CANDIDATES {
            if let Some(expired) = self.completion_order.pop_front() {
                self.completed.remove(&expired);
            }
        }
    }
}

async fn run_worker(
    queue: Arc<CandidateQueue>,
    nodes: Arc<Nodes>,
    found: Arc<Tally>,
    stats: Arc<Stats>,
    registration_height: Arc<AtomicU64>,
) {
    loop {
        let candidate = queue.next().await;
        let block = &candidate.found;
        let mut accepted = false;
        let answer = submit(
            &nodes,
            &candidate.header,
            candidate.job.body(),
            candidate.job.registration_window_end(),
            &registration_height,
        )
        .await;
        tracing::debug!(
            "block {} at height {} from {}: {answer:?}",
            &block.id.to_hex()[..16],
            block.height,
            block.worker
        );
        match answer {
            // A duplicate acknowledges a retry of the same queued candidate.
            CandidateSubmission::Submitted(Submission::Accepted | Submission::Known) => {
                stats.block(block, BlockStatus::Accepted, None);
                found.accepted(true, Some(block.height));
                accepted = true;
            }
            CandidateSubmission::Submitted(Submission::Stale(reason)) => {
                stats.block(block, BlockStatus::Stale, Some(reason));
                found.stale();
            }
            CandidateSubmission::Expired => {
                let reason = "the registration window closed while the node was busy";
                stats.block(block, BlockStatus::Stale, Some(reason.to_owned()));
                found.stale();
            }
            CandidateSubmission::Submitted(Submission::Rejected(reason)) => {
                if let Some(folder) = &queue.block_dir {
                    save_refused(folder, &candidate, &reason);
                }
                stats.block(block, BlockStatus::Rejected, Some(reason.clone()));
                found.rejected(reason);
            }
        };
        queue.settle(&candidate, accepted);
        queue.finish(block.id);
    }
}

/// At most this many refused blocks are kept; a node that refuses everything cannot fill the disk.
const MAX_SAVED_BLOCKS: usize = 200;

/// Writes a refused block as `<height>-<id>.json`: what the node was sent and why it said no.
fn save_refused(folder: &Path, candidate: &Candidate, reason: &str) {
    let block = &candidate.found;
    let saved = (|| -> std::io::Result<Option<PathBuf>> {
        std::fs::create_dir_all(folder)?;
        if std::fs::read_dir(folder)?.count() >= MAX_SAVED_BLOCKS {
            return Ok(None);
        }
        let id = block.id.to_hex();
        let path = folder.join(format!("{}-{}.json", block.height, &id[..16]));
        let document = serde_json::json!({
            "block_id": id,
            "height": block.height,
            "worker": block.worker,
            "address": block.address,
            "dev_fee": block.dev_fee,
            "reason": reason,
            "header_hex": hex::encode(candidate.header.encode()),
            "body_hex": hex::encode(candidate.job.body().encode()),
        });
        std::fs::write(&path, format!("{document:#}\n"))?;
        Ok(Some(path))
    })();
    match saved {
        Ok(Some(path)) => tracing::info!("refused block saved as {}", path.display()),
        Ok(None) => tracing::debug!(
            "refused block not saved: {} holds {MAX_SAVED_BLOCKS} already",
            folder.display()
        ),
        Err(error) => tracing::warn!(
            "cannot save a refused block in {}: {error}",
            folder.display()
        ),
    }
}

#[derive(Debug)]
enum CandidateSubmission {
    Submitted(Submission),
    Expired,
}

enum SubmissionDecision {
    Terminal(Submission),
    Retry(tenrai_mining::node::NodeError),
}

struct CandidateRetry {
    registration_window_end: u64,
    failures: u32,
}

enum RetryDecision {
    Retry { attempt: u32, delay: Duration },
    Expired,
}

impl CandidateRetry {
    const fn new(registration_window_end: u64) -> Self {
        Self {
            registration_window_end,
            failures: 0,
        }
    }

    const fn registration_window_open(&self, registration_height: u64) -> bool {
        registration_height <= self.registration_window_end
    }

    fn after_failure(&mut self, registration_height: u64) -> RetryDecision {
        if !self.registration_window_open(registration_height) {
            return RetryDecision::Expired;
        }
        self.failures = self.failures.saturating_add(1);
        RetryDecision::Retry {
            attempt: self.failures,
            delay: candidate_retry_delay(self.failures),
        }
    }
}

fn submission_decision(
    answer: Result<Submission, tenrai_mining::node::NodeError>,
) -> SubmissionDecision {
    match answer {
        Ok(answer) => SubmissionDecision::Terminal(answer),
        Err(error) => SubmissionDecision::Retry(error),
    }
}

async fn submit(
    nodes: &Nodes,
    header: &WorkHeader,
    body: &tenrai_traidag::WorkBody,
    registration_window_end: u64,
    registration_height: &AtomicU64,
) -> CandidateSubmission {
    // Keep the candidate's queue reservation during retries.
    let mut retry = CandidateRetry::new(registration_window_end);
    loop {
        if !retry.registration_window_open(registration_height.load(Ordering::Acquire)) {
            return CandidateSubmission::Expired;
        }
        match submission_decision(nodes.current().submit(header, body).await) {
            SubmissionDecision::Terminal(answer) => return CandidateSubmission::Submitted(answer),
            SubmissionDecision::Retry(error) => {
                // The node in use did not answer: the block is offered to the other nodes before
                // the next try. Only a yes counts from them: a backup that is behind would call a
                // good block stale, and the node in use may still take it on the next try.
                for other in nodes.others() {
                    if let Ok(answer @ (Submission::Accepted | Submission::Known)) =
                        other.submit(header, body).await
                    {
                        tracing::info!(
                            "node {} did not answer for a block ({error}); node {} took it",
                            name(nodes.current()),
                            name(other)
                        );
                        return CandidateSubmission::Submitted(answer);
                    }
                }
                match retry.after_failure(registration_height.load(Ordering::Acquire)) {
                    RetryDecision::Retry { attempt, delay } => {
                        tracing::debug!(
                            "candidate submission retry {attempt} in {}ms: {error}",
                            delay.as_millis()
                        );
                        sleep(delay).await;
                    }
                    RetryDecision::Expired => return CandidateSubmission::Expired,
                }
            }
        }
    }
}

fn candidate_retry_delay(attempt: u32) -> Duration {
    let shift = attempt.saturating_sub(1).min(CANDIDATE_RETRY_MAX_SHIFT);
    Duration::from_millis(CANDIDATE_RETRY_INITIAL_MILLIS * (1_u64 << shift))
        .min(CANDIDATE_RETRY_MAX_DELAY)
}

#[cfg(test)]
#[path = "tests/candidates.rs"]
mod tests;
