//! The optional developer fee of this fork.
//!
//! Tenrai pays every work block to the address in its own header, and a miner finds work blocks
//! often, so the fee needs no split inside a block: for each payout address, one accepted block in
//! every `10000 / basis points` (200 at the default 0.5 %) is mined to the developer address
//! instead. The ledger counts only blocks the node accepted, is kept per payout address so every
//! address pays for its own blocks, and starts from zero when the bridge starts: the fee is never
//! taken before the blocks it is a share of were paid to the miner.
//!
//! `--dev-fee-percent 0` turns it off. The address is public, so anyone can check what it received.

use anyhow::{Result, bail};
use std::{
    collections::BTreeMap,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use tenrai_primitives::{Address, AddressNetwork, AuthProfile};
use tenrai_traidag::RewardLock;

/// Where the fee goes on mainnet. Other networks have no fee.
pub const DEV_FEE_ADDRESS_MAINNET: &str =
    "trai1qyq7wk9wu00e4dd5gs5eska6xxu8grma9vw8uwprz0ud4the4f5z8c5hkl55l49w62pstvqqwm";
/// 0.5 %.
pub const DEFAULT_BASIS_POINTS: u32 = 50;
/// The setting takes 0 to 5 %.
pub const MAX_BASIS_POINTS: u32 = 500;
const FULL: u64 = 10_000;
/// One ledger per payout address; an address past this many pays no fee.
const MAX_LEDGERS: usize = 65_536;

pub(crate) struct DevFee {
    payout: RewardLock,
    address: String,
    basis_points: u32,
    ledgers: Mutex<BTreeMap<String, Ledger>>,
    fee_blocks: AtomicU64,
    miner_blocks: AtomicU64,
}

#[derive(Clone, Copy, Default)]
struct Ledger {
    /// Accepted blocks paid to the miner's own address.
    miner: u64,
    /// Accepted blocks paid to the developer address.
    fee: u64,
    /// A session of this address mines its fee block now.
    turn: bool,
}

impl Ledger {
    /// The next block is the developer's once the miner's own blocks cover it:
    /// at 0.5 %, after 199, 398, ... blocks of the miner's own.
    fn due(self, basis_points: u32) -> bool {
        let rate = u64::from(basis_points);
        u128::from(self.miner) * u128::from(rate)
            >= (u128::from(self.fee) + 1) * u128::from(FULL - rate)
    }
}

/// `--dev-fee-percent`: 0 to 5 in steps of 0.01.
pub fn parse_percent(text: &str) -> Result<u32, String> {
    let wrong = || {
        format!(
            "the developer fee is a percentage from 0 to {}",
            MAX_BASIS_POINTS / 100
        )
    };
    let percent: f64 = text
        .trim()
        .trim_end_matches('%')
        .parse()
        .map_err(|_| wrong())?;
    if !percent.is_finite() || percent < 0.0 {
        return Err(wrong());
    }
    let points = (percent * 100.0).round();
    if points > f64::from(MAX_BASIS_POINTS) || (points - percent * 100.0).abs() > 1e-6 {
        return Err(wrong());
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Ok(points as u32)
}

impl DevFee {
    /// None when the fee is off: set to 0, or a network without a developer address.
    pub(crate) fn for_network(network: AddressNetwork, basis_points: u32) -> Result<Option<Self>> {
        if basis_points == 0 {
            return Ok(None);
        }
        let address = match network {
            AddressNetwork::Mainnet => DEV_FEE_ADDRESS_MAINNET,
            _ => "",
        };
        if address.is_empty() {
            return Ok(None);
        }
        Self::new(address, network, basis_points).map(Some)
    }

    /// For end-to-end tests on a development chain: any address and any share below the whole.
    pub(crate) fn for_test(
        address: &str,
        network: AddressNetwork,
        basis_points: u32,
    ) -> Result<Self> {
        if network == AddressNetwork::Mainnet {
            bail!("the test developer fee is not for mainnet");
        }
        Self::with_rate(address, network, basis_points.clamp(1, 9_999))
    }

    pub(crate) fn new(address: &str, network: AddressNetwork, basis_points: u32) -> Result<Self> {
        if basis_points == 0 || basis_points > MAX_BASIS_POINTS {
            bail!(
                "the developer fee is between 0.01 and {} %",
                MAX_BASIS_POINTS / 100
            );
        }
        Self::with_rate(address, network, basis_points)
    }

    fn with_rate(address: &str, network: AddressNetwork, basis_points: u32) -> Result<Self> {
        let Some(payout) = Address::parse_for_network(address, network)
            .ok()
            .filter(|payout| payout.lock().auth_profile() != AuthProfile::NativeV1)
        else {
            bail!("the developer fee address {address} is not a mining address of this network");
        };
        Ok(Self {
            payout: payout.lock(),
            address: address.to_owned(),
            basis_points,
            ledgers: Mutex::new(BTreeMap::new()),
            fee_blocks: AtomicU64::new(0),
            miner_blocks: AtomicU64::new(0),
        })
    }

    pub(crate) const fn payout(&self) -> RewardLock {
        self.payout
    }

    pub(crate) fn address(&self) -> &str {
        &self.address
    }

    pub(crate) fn percent(&self) -> f64 {
        f64::from(self.basis_points) / 100.0
    }

    /// One block in this many is the developer's (200 at 0.5 %).
    pub(crate) fn every(&self) -> u64 {
        FULL.div_ceil(u64::from(self.basis_points))
    }

    /// Accepted blocks paid to the developer address since the bridge started.
    pub(crate) fn fee_blocks(&self) -> u64 {
        self.fee_blocks.load(Ordering::Relaxed)
    }

    /// Accepted blocks paid to the miners' own addresses since the bridge started.
    pub(crate) fn miner_blocks(&self) -> u64 {
        self.miner_blocks.load(Ordering::Relaxed)
    }

    /// True when the caller's session mines the address's next block for the developer. One
    /// session per address holds the turn until its fee block is accepted (`accepted`), or gives it
    /// back with `release_turn` when it leaves or the block is not accepted.
    pub(crate) fn take_turn(&self, miner_address: &str) -> bool {
        if miner_address == self.address {
            return false;
        }
        self.with_ledger(miner_address, false, |ledger, rate| {
            let take = !ledger.turn && ledger.due(rate);
            ledger.turn |= take;
            take
        })
        .unwrap_or(false)
    }

    pub(crate) fn release_turn(&self, miner_address: &str) {
        self.with_ledger(miner_address, false, |ledger, _| ledger.turn = false);
    }

    /// The node accepted a block of `miner_address`'s session, paid to the developer or not.
    pub(crate) fn accepted(&self, miner_address: &str, fee: bool) {
        if fee {
            self.fee_blocks.fetch_add(1, Ordering::Relaxed);
        } else {
            self.miner_blocks.fetch_add(1, Ordering::Relaxed);
        }
        if miner_address == self.address {
            return;
        }
        self.with_ledger(miner_address, true, |ledger, _| {
            if fee {
                ledger.fee = ledger.fee.saturating_add(1);
                ledger.turn = false;
            } else {
                ledger.miner = ledger.miner.saturating_add(1);
            }
        });
    }

    fn with_ledger<T>(
        &self,
        miner_address: &str,
        create: bool,
        change: impl FnOnce(&mut Ledger, u32) -> T,
    ) -> Option<T> {
        let mut ledgers = self
            .ledgers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !ledgers.contains_key(miner_address) {
            if !create || ledgers.len() >= MAX_LEDGERS {
                return None;
            }
            ledgers.insert(miner_address.to_owned(), Ledger::default());
        }
        ledgers
            .get_mut(miner_address)
            .map(|ledger| change(ledger, self.basis_points))
    }
}

#[cfg(test)]
#[path = "tests/devfee.rs"]
mod tests;
