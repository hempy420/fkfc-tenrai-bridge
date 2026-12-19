//! The node in use and its backups.
//!
//! The first node is the main one. Every few seconds the node in use is asked whether it is
//! synced; after three failed checks in a row the bridge moves to the first backup that is synced
//! and serves the same chain, and it returns to the main node once that has been healthy for three
//! checks in a row. Templates, the height and the network figures come from the node in use; a
//! found block that it does not take is offered to the others.

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tenrai_mining::node::NodeClient;
use tenrai_primitives::Hash384;
use tokio::time::{MissedTickBehavior, interval, timeout};

const CHECK_EVERY: Duration = Duration::from_secs(5);
const CHECK_TIMEOUT: Duration = Duration::from_secs(4);
/// Failed checks in a row before the bridge leaves a node.
pub(crate) const FAILS_TO_LEAVE: u32 = 3;
/// Good checks in a row before the bridge returns to the main node.
pub(crate) const GOODS_TO_RETURN: u32 = 3;

pub(crate) struct Nodes {
    clients: Vec<NodeClient>,
    active: AtomicUsize,
}

/// What the checks of one round found, and what follows from it.
#[derive(Debug, Default)]
pub(crate) struct Failover {
    active_fails: u32,
    main_goods: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Move {
    Stay,
    /// To the backup with this index.
    Leave(usize),
    /// Back to the main node.
    Return,
}

impl Failover {
    /// `healthy[i]` is the check of node `i`; `active` is the node in use.
    pub(crate) fn decide(&mut self, active: usize, healthy: &[bool]) -> Move {
        let ok = |index: usize| healthy.get(index).copied().unwrap_or(false);
        if ok(active) {
            self.active_fails = 0;
        } else {
            self.active_fails = self.active_fails.saturating_add(1);
        }
        if active != 0 && ok(0) {
            self.main_goods = self.main_goods.saturating_add(1);
        } else {
            self.main_goods = 0;
        }
        if active != 0 && self.main_goods >= GOODS_TO_RETURN {
            *self = Self::default();
            return Move::Return;
        }
        if self.active_fails >= FAILS_TO_LEAVE
            && let Some(next) = (0..healthy.len()).find(|&index| index != active && ok(index))
        {
            *self = Self::default();
            return Move::Leave(next);
        }
        Move::Stay
    }
}

impl Nodes {
    pub(crate) fn new(clients: Vec<NodeClient>) -> Arc<Self> {
        assert!(!clients.is_empty(), "a bridge has a node");
        Arc::new(Self {
            clients,
            active: AtomicUsize::new(0),
        })
    }

    /// The node in use.
    pub(crate) fn current(&self) -> &NodeClient {
        &self.clients[self.active_index()]
    }

    #[cfg(test)]
    pub(crate) fn main(&self) -> &NodeClient {
        &self.clients[0]
    }

    pub(crate) fn all(&self) -> &[NodeClient] {
        &self.clients
    }

    /// Every node but the one in use, the main one first.
    pub(crate) fn others(&self) -> impl Iterator<Item = &NodeClient> {
        let active = self.active_index();
        self.clients
            .iter()
            .enumerate()
            .filter(move |(index, _)| *index != active)
            .map(|(_, client)| client)
    }

    pub(crate) fn active_index(&self) -> usize {
        self.active
            .load(Ordering::Acquire)
            .min(self.clients.len() - 1)
    }

    pub(crate) fn has_backups(&self) -> bool {
        self.clients.len() > 1
    }

    /// Runs the checks for a bridge with backup nodes; returns at once without any.
    pub(crate) async fn watch(self: Arc<Self>, chain_id: Hash384) {
        if !self.has_backups() {
            return;
        }
        let mut ticker = interval(CHECK_EVERY);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut failover = Failover::default();
        loop {
            ticker.tick().await;
            let active = self.active_index();
            let mut healthy = Vec::with_capacity(self.clients.len());
            for (index, client) in self.clients.iter().enumerate() {
                // Backups are checked only when one may be needed, and the main node while away.
                let needed =
                    index == active || index == 0 || failover.active_fails + 1 >= FAILS_TO_LEAVE;
                healthy.push(needed && is_healthy(client, chain_id).await);
            }
            match failover.decide(active, &healthy) {
                Move::Stay => {}
                Move::Leave(next) => {
                    tracing::warn!(
                        "node {} failed {FAILS_TO_LEAVE} checks in a row: using backup node {}",
                        name(&self.clients[active]),
                        name(&self.clients[next])
                    );
                    self.active.store(next, Ordering::Release);
                }
                Move::Return => {
                    tracing::info!(
                        "main node {} is healthy again: leaving backup node {}",
                        name(&self.clients[0]),
                        name(&self.clients[active])
                    );
                    self.active.store(0, Ordering::Release);
                }
            }
        }
    }
}

pub(crate) fn name(client: &NodeClient) -> String {
    client.url().as_str().trim_end_matches('/').to_owned()
}

/// Answers in time, is synced and serves the bridge's chain.
async fn is_healthy(client: &NodeClient, chain_id: Hash384) -> bool {
    let check = async {
        let synced = client.sync().await.is_ok_and(|status| status.synced);
        synced
            && client
                .info()
                .await
                .is_ok_and(|info| info.chain_id.hash() == chain_id)
    };
    timeout(CHECK_TIMEOUT, check).await.unwrap_or(false)
}

#[cfg(test)]
#[path = "tests/nodes.rs"]
mod tests;
