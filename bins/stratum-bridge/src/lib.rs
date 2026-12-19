mod admin;
mod api;
mod bans;
mod candidates;
mod cidr;
mod cli;
mod clients;
mod config;
mod control;
mod devfee;
mod jobs;
mod logbuf;
mod metrics;
mod nodes;
mod rate_limit;
mod report;
mod session;
mod settings;
mod stats;
mod templates;
mod tui;
mod vardiff;

pub use cli::{Cli, parse_cli};
pub use config::BridgeConfig;
pub use control::{Control, Stop};
pub use devfee::{DEFAULT_BASIS_POINTS, DEV_FEE_ADDRESS_MAINNET, parse_percent};
pub use logbuf::LogSink;

use anyhow::{Context, Result, bail};
use candidates::CandidateQueue;
use cidr::IpRange;
use clients::{ClientAdmission, ClientLease, ClientLimits, Refusal};
use config::ListenerConfig;
use session::Transport;
use stats::{BridgeInfo, ListenerInfo, Stats};
use std::{
    collections::BTreeMap,
    net::IpAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use templates::{AllocatorStatus, TemplateAllocator, TemplateSource};
use tenrai_mining::{
    console::{Finds, TALLY_EVERY, Tally},
    node::{NodeChain, NodeClient},
    stratum::{Protocol, ShareDifficulty, format_difficulty},
};
use tenrai_primitives::{
    AddressNetwork, Hash384, params::mining::SESSION_SHARE_BURST, sha384_domain_hash,
};
use tokio::{
    net::TcpListener,
    sync::{Semaphore, watch},
};
use vardiff::VardiffSettings;

/// The version of this fork; the package keeps the version of the upstream release it is built on.
pub const FORK_VERSION: &str = "0.1.0";
const PASSWORD_DOMAIN: &[u8] = b"TRAI_STRATUM_PASSWORD_V1";
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);
const FULL_WARNING_EVERY: Duration = Duration::from_secs(60);
const STOP_GRACE: Duration = Duration::from_millis(300);
const REMEMBERED_WORKERS: usize = 4_096;
const REMEMBERED_FOR: Duration = Duration::from_secs(24 * 3600);

struct Bridge {
    network: AddressNetwork,
    chain_id: Hash384,
    network_name: String,
    tag: Option<String>,
    password: Option<Hash384>,
    allow: Vec<IpRange>,
    found: Arc<Tally>,
    candidates: Arc<CandidateQueue>,
    verification: Arc<Semaphore>,
    verification_budget: rate_limit::CheckBudget,
    admission: Arc<ClientAdmission>,
    /// WebSocket handshakes from a local proxy, admitted only once they name the page's address.
    handshakes: Arc<Semaphore>,
    bans: Arc<bans::Bans>,
    templates: Arc<TemplateAllocator>,
    stats: Arc<Stats>,
    vardiff: VardiffSettings,
    devfee: Option<Arc<devfee::DevFee>>,
    /// The difficulty each worker's last session ended on, for its next one.
    remembered: Mutex<BTreeMap<String, (ShareDifficulty, Instant)>>,
    full_warned: Mutex<Option<Instant>>,
    stop: watch::Sender<bool>,
}

pub async fn run(config: BridgeConfig) -> Result<()> {
    let mut listeners = Vec::with_capacity(config.listeners.len());
    for listener in &config.listeners {
        let socket = TcpListener::bind(listener.address)
            .await
            .with_context(|| format!("cannot listen on {}", listener.address))?;
        listeners.push((socket, *listener));
    }
    serve(listeners, config, Control::default())
        .await
        .map(|_| ())
}

/// Like `run`, with the screen, the kept log and the settings pages; says how the run ended.
pub async fn run_with(config: BridgeConfig, control: Control) -> Result<Stop> {
    let mut listeners = Vec::with_capacity(config.listeners.len());
    for listener in &config.listeners {
        let socket = TcpListener::bind(listener.address)
            .await
            .with_context(|| format!("cannot listen on {}", listener.address))?;
        listeners.push((socket, *listener));
    }
    serve(listeners, config, control).await
}

/// `--check`: asks the node for everything mining needs, prints what it found and serves nobody.
pub async fn check(config: &BridgeConfig) -> Result<()> {
    const PATIENCE: Duration = Duration::from_secs(10);
    let node = NodeClient::new(&config.node)?;
    let address = nodes::name(&node);
    let info = tokio::time::timeout(PATIENCE, node.info())
        .await
        .map_err(|_| anyhow::anyhow!("node {address} did not answer in 10 s"))?
        .with_context(|| format!("node {address} gave no answer to work with"))?;
    let chain = NodeChain {
        network: info.network,
        chain_id: info.chain_id.hash(),
        height: info.finalized.height,
    };
    if let Some(pinned) = config.chain_id
        && pinned != chain.chain_id
    {
        bail!(
            "node {address} serves chain {}, not --chain-id {pinned}",
            chain.chain_id
        );
    }
    println!(
        "Node {address}: tenraid {}, {} chain {}, height {}",
        info.node_version, chain.network, chain.chain_id, chain.height
    );
    let sync = node
        .sync()
        .await
        .context("the node did not say whether it is synced")?;
    let progress = tenrai_mining::node::sync_progress(&sync);
    if sync.synced {
        println!("Synced, {} peers", sync.peers);
    }
    let payout = tenrai_primitives::Address::new(tenrai_traidag::RewardLock::key_mldsa65([0; 40])?);
    // A node that is not synced hands out work only when it was started to, as a lone test node.
    let template = tokio::time::timeout(PATIENCE, node.mining_template(&chain, &payout, "")).await;
    let template = match template {
        Ok(Ok(template)) => template,
        _ if !sync.synced => {
            bail!("the node is not synced yet ({progress}); miners get work once it is")
        }
        Ok(Err(error)) => return Err(error).context("the node gave no template"),
        Err(_) => bail!("the node gave no template in 10 s"),
    };
    if !sync.synced {
        println!("Not synced ({progress}), but the node hands out work all the same");
    }
    println!(
        "Template OK: registration height {}, network difficulty {}",
        template.registration_height(),
        format_difficulty(&tenrai_mining::stratum::difficulty_of(&template.target()))
    );
    for backup in &config.backup_nodes {
        let client = NodeClient::new(backup)?;
        let state = match tokio::time::timeout(PATIENCE, client.sync()).await {
            Ok(Ok(status)) if status.synced => "synced".to_owned(),
            Ok(Ok(status)) => format!(
                "not synced ({})",
                tenrai_mining::node::sync_progress(&status)
            ),
            Ok(Err(error)) => format!("no answer: {error}"),
            Err(_) => "no answer in 10 s".to_owned(),
        };
        println!("Backup node {}: {state}", nodes::name(&client));
    }
    match devfee::DevFee::for_network(chain.network.address_network(), config.dev_fee_basis_points)?
    {
        Some(fee) => println!(
            "Developer fee {} %, only for miners that agree with devfee in the password: one accepted block in {} of each payout address goes to {}",
            fee.percent(),
            fee.every(),
            fee.address()
        ),
        None => println!("Developer fee off"),
    }
    for listener in &config.listeners {
        println!(
            "Would listen on {} ({}{})",
            listener.address,
            listener.protocol.label(),
            if listener.tls {
                ", TLS"
            } else if listener.web {
                ", WebSocket"
            } else {
                ", plain"
            }
        );
    }
    println!("Node OK, template OK, ready to mine");
    Ok(())
}

async fn serve(
    listeners: Vec<(TcpListener, ListenerConfig)>,
    config: BridgeConfig,
    control: Control,
) -> Result<Stop> {
    tracing::info!(
        "fkfc-tenrai-bridge {FORK_VERSION} (a fork of tenrai-stratum-bridge {})",
        env!("CARGO_PKG_VERSION")
    );
    let node = NodeClient::new(&config.node)?;
    let chain = node.wait_for_chain(config.chain_id).await?;
    tracing::info!(
        "node {} serves the {} chain {} at height {}",
        node.url(),
        chain.network,
        chain.chain_id,
        chain.height
    );
    let mut clients = vec![node.clone()];
    for backup in &config.backup_nodes {
        clients.push(NodeClient::new(backup)?);
    }
    let nodes = nodes::Nodes::new(clients);
    if nodes.has_backups() {
        let backups: Vec<_> = nodes.all()[1..].iter().map(nodes::name).collect();
        tracing::info!(
            "backup nodes, used in this order while the main node is down or not synced: {}",
            backups.join(", ")
        );
        tokio::spawn(Arc::clone(&nodes).watch(chain.chain_id));
    }
    let admission = ClientAdmission::new(
        ClientLimits {
            total: config.max_clients,
            per_ip: config.max_clients_per_ip,
        },
        &config.vardiff.shares_per_minute(),
    )
    .context("the client limits do not fit the share rate")?;
    let bans = Arc::new(bans::Bans::new(config.ban.clone()));
    let network = chain.network.address_network();
    let devfee = match &config.dev_fee_test {
        Some((address, rate)) => Some(devfee::DevFee::for_test(address, network, *rate)?),
        None => devfee::DevFee::for_network(network, config.dev_fee_basis_points)?,
    }
    .map(Arc::new);
    let stats = Arc::new(Stats::new(bridge_info(
        &config,
        &chain,
        &listeners,
        devfee.as_deref(),
    )?));
    let templates = TemplateAllocator::start(TemplateSource {
        nodes: Arc::clone(&nodes),
        chain,
        tenq_mode: config.tenq_mode,
        tenq_prefetch: config.tenq_prefetch,
    })?;
    let mut allocator_status = templates.status();
    tokio::spawn(report::follow_network(
        Arc::clone(&stats),
        templates.latest(),
        Arc::clone(&nodes),
    ));
    tokio::spawn(report::log_every(
        config.stats_interval,
        Arc::clone(&stats),
        Arc::clone(&admission),
        Arc::clone(&bans),
    ));
    if let Some(bind) = config.api_bind {
        let state = api::ApiState {
            stats: Arc::clone(&stats),
            admission: Arc::clone(&admission),
            bans: Arc::clone(&bans),
            explorer: config.explorer_url.clone(),
            control: control.clone(),
        };
        let address = api::serve(bind, state, config.dashboard)
            .await
            .with_context(|| format!("cannot serve statistics on {bind}"))?;
        if config.dashboard {
            tracing::info!("dashboard on http://{address}/, statistics under /v1/");
            if control.admin_enabled() {
                tracing::info!(
                    "settings and log pages on the dashboard, for whoever has the admin password"
                );
            }
        } else {
            tracing::info!("statistics on http://{address}/v1/stats");
        }
    }
    if let Some(bind) = config.metrics_bind {
        let (stats, admission, bans) = (
            Arc::clone(&stats),
            Arc::clone(&admission),
            Arc::clone(&bans),
        );
        let address = tenrai_metrics::serve(bind, move || {
            metrics::render(
                &stats.summary(admission.connections(), bans.active()),
                &stats.workers(),
            )
        })
        .await
        .with_context(|| format!("cannot serve metrics on {bind}"))?;
        tracing::info!("metrics on http://{address}/metrics");
    }
    let found = Arc::new(Tally::new(Finds::Blocks));
    let candidates = CandidateQueue::start(
        Arc::clone(&nodes),
        Arc::clone(&found),
        Arc::clone(&stats),
        templates.registration_height_source(),
        candidates::CandidateSettings {
            workers: config.candidate_concurrency,
            capacity: config.candidate_queue,
            devfee: devfee.clone(),
            block_dir: config.block_dir.clone(),
        },
    );
    let verification_per_minute = config
        .vardiff
        .shares_per_minute()
        .checked_mul_u64(u64::from(config.max_clients))
        .context("the share rate is too high for this many clients")?;
    let verification_burst = u32::try_from(config.verify_concurrency.saturating_mul(2))
        .unwrap_or(u32::MAX)
        .clamp(
            SESSION_SHARE_BURST,
            SESSION_SHARE_BURST.saturating_mul(config.max_clients),
        );
    let bridge = Arc::new(Bridge {
        network: chain.network.address_network(),
        chain_id: chain.chain_id,
        network_name: chain.network.to_string(),
        tag: config.tag.clone(),
        password: config.password.as_deref().map(password_digest),
        allow: config.allow.clone(),
        found,
        candidates,
        verification: Arc::new(Semaphore::new(config.verify_concurrency)),
        verification_budget: rate_limit::CheckBudget::new(
            &verification_per_minute,
            verification_burst,
            config.verify_concurrency,
        )
        .context("the share rate is too high for this many clients")?,
        admission,
        handshakes: Arc::new(Semaphore::new(config.max_clients as usize)),
        bans,
        templates,
        stats,
        vardiff: config.vardiff.clone(),
        devfee: devfee.clone(),
        remembered: Mutex::new(BTreeMap::new()),
        full_warned: Mutex::new(None),
        stop: watch::channel(false).0,
    });
    log_settings(&config);
    match &devfee {
        Some(fee) => tracing::info!(
            "developer fee {} %, only for miners that agree with devfee in the password: of each payout address's accepted blocks, one in {} is mined to {} (--dev-fee-percent 0 turns it off)",
            fee.percent(),
            fee.every(),
            fee.address()
        ),
        None => tracing::info!("developer fee off"),
    }
    for (listener, settings) in listeners {
        let protocol = settings.protocol;
        let transport = config.transport(&settings);
        let (scheme, security) = match &transport {
            Transport::Tls(_) => (
                protocol.scheme(true),
                format!(", {}", tenrai_transport::TLS_POLICY),
            ),
            Transport::Web(_) => ("ws", ", for web pages".to_owned()),
            Transport::Plain => (protocol.scheme(false), String::new()),
        };
        tracing::info!(
            "listening on {scheme}://{} ({}{security})",
            listener.local_addr()?,
            protocol.label()
        );
        tokio::spawn(accept(listener, protocol, transport, Arc::clone(&bridge)));
    }
    let screen = control.screen.then(|| {
        let screen = tui::Screen {
            control: control.clone(),
            stats: Arc::clone(&bridge.stats),
            admission: Arc::clone(&bridge.admission),
            bans: Arc::clone(&bridge.bans),
        };
        std::thread::spawn(move || screen.run())
    });
    let reporter = Arc::clone(&bridge);
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(TALLY_EVERY);
        loop {
            ticker.tick().await;
            reporter.found.log();
        }
    });
    loop {
        tokio::select! {
            changed = allocator_status.changed() => {
                if changed.is_err() {
                    bail!("the template allocator status channel closed");
                }
                if let AllocatorStatus::Stopped(reason) = allocator_status.borrow().clone() {
                    bail!("template allocator stopped: {reason}");
                }
            }
            reason = stop_reason() => {
                tracing::info!("stopping: {reason}");
                bridge.stop.send_replace(true);
                tokio::time::sleep(STOP_GRACE).await;
                bridge.found.log();
                close_screen(&control, screen).await;
                return Ok(Stop::Stopped);
            }
            stop = control.requested() => {
                match stop {
                    Stop::Restart => tracing::info!("stopping: restart asked for on a settings page"),
                    Stop::Stopped => tracing::info!("stopping: quit on the screen"),
                }
                bridge.stop.send_replace(true);
                tokio::time::sleep(STOP_GRACE).await;
                bridge.found.log();
                close_screen(&control, screen).await;
                return Ok(stop);
            }
        }
    }
}

/// Has the screen give the terminal back before the program ends or starts again.
async fn close_screen(control: &Control, screen: Option<std::thread::JoinHandle<()>>) {
    control.close();
    if let Some(screen) = screen {
        let _ = tokio::task::spawn_blocking(move || screen.join()).await;
    }
}

/// Waits for a stop signal and says which one came, so the log shows why the bridge stopped.
#[cfg(unix)]
async fn stop_reason() -> &'static str {
    use tokio::signal::unix::{SignalKind, signal};
    let (Ok(mut terminate), Ok(mut interrupt), Ok(mut hangup), Ok(mut quit)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
        signal(SignalKind::hangup()),
        signal(SignalKind::quit()),
    ) else {
        let _ = tenrai_platform::stop_requested().await;
        return "a stop signal";
    };
    tokio::select! {
        _ = terminate.recv() => "SIGTERM (systemd, or kill)",
        _ = interrupt.recv() => "Ctrl-C (SIGINT)",
        _ = hangup.recv() => "SIGHUP (the terminal closed)",
        _ = quit.recv() => "SIGQUIT",
    }
}

#[cfg(not(unix))]
async fn stop_reason() -> &'static str {
    let _ = tenrai_platform::stop_requested().await;
    "Ctrl-C"
}

async fn accept(
    listener: TcpListener,
    protocol: Protocol,
    transport: Transport,
    bridge: Arc<Bridge>,
) {
    loop {
        let (socket, peer) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(error) => {
                tracing::warn!("cannot accept a connection: {error}");
                tokio::time::sleep(ACCEPT_BACKOFF).await;
                continue;
            }
        };
        if let Err(error) = socket.set_nodelay(true) {
            tracing::debug!("{peer} refused: cannot enable TCP_NODELAY: {error}");
            continue;
        }
        if let Transport::Web(origins) = &transport
            && peer.ip().is_loopback()
        {
            tokio::spawn(session::run_proxied(
                socket,
                peer,
                protocol,
                origins.clone(),
                Arc::clone(&bridge),
            ));
            continue;
        }
        let Some(lease) = bridge.lease(peer) else {
            continue;
        };
        tokio::spawn(session::run(
            socket,
            peer,
            lease,
            protocol,
            transport.clone(),
            Arc::clone(&bridge),
        ));
    }
}

impl Bridge {
    /// Admits a miner by --allow, bans and the connection limits; a refusal is counted and logged.
    fn lease(&self, peer: std::net::SocketAddr) -> Option<ClientLease> {
        if let Err(reason) = self.admit(peer.ip()) {
            tracing::debug!("{peer} refused: {reason}");
            self.stats.refused();
            return None;
        }
        match self.admission.try_admit(peer.ip()) {
            Ok(lease) => Some(lease),
            Err(refusal) => {
                self.refused(peer, refusal);
                None
            }
        }
    }

    fn admit(&self, ip: IpAddr) -> Result<(), &'static str> {
        if !self.allow.is_empty() && !self.allow.iter().any(|range| range.contains(ip)) {
            return Err("the address is not in --allow");
        }
        if self.bans.is_banned(ip) {
            return Err("banned");
        }
        Ok(())
    }

    fn refused(&self, peer: std::net::SocketAddr, refusal: Refusal) {
        self.stats.refused();
        match refusal {
            Refusal::Full => {
                let now = Instant::now();
                let Ok(mut warned) = self.full_warned.lock() else {
                    return;
                };
                if warned.is_none_or(|at| now.duration_since(at) >= FULL_WARNING_EVERY) {
                    *warned = Some(now);
                    tracing::warn!("refusing miners: all --max-clients connections are in use");
                }
            }
            Refusal::PerIp => tracing::debug!("{peer} refused: --max-clients-per-ip reached"),
            Refusal::TooFast => tracing::debug!("{peer} refused: reconnecting too fast"),
        }
    }

    /// Keeps the difficulty a worker's session ended on.
    fn remember(&self, login: &str, difficulty: &ShareDifficulty) {
        let Ok(mut remembered) = self.remembered.lock() else {
            return;
        };
        let now = Instant::now();
        if remembered.len() >= REMEMBERED_WORKERS && !remembered.contains_key(login) {
            remembered.retain(|_, (_, at)| now.duration_since(*at) < REMEMBERED_FOR);
            if remembered.len() >= REMEMBERED_WORKERS {
                let oldest = remembered
                    .iter()
                    .min_by_key(|(_, (_, at))| *at)
                    .map(|(login, _)| login.clone());
                if let Some(oldest) = oldest {
                    remembered.remove(&oldest);
                }
            }
        }
        remembered.insert(login.to_owned(), (difficulty.clone(), now));
    }

    /// The difficulty the worker's last session ended on, within the last day.
    fn recall(&self, login: &str) -> Option<ShareDifficulty> {
        let remembered = self.remembered.lock().ok()?;
        let (difficulty, at) = remembered.get(login)?;
        (at.elapsed() < REMEMBERED_FOR).then(|| difficulty.clone())
    }

    fn password_matches(&self, given: &str) -> bool {
        self.password.as_ref().is_none_or(|expected| {
            bool::from(expected.as_bytes().ct_eq(password_digest(given).as_bytes()))
        })
    }
}

fn password_digest(password: &str) -> Hash384 {
    sha384_domain_hash(PASSWORD_DOMAIN, &[password.as_bytes()])
}

fn bridge_info(
    config: &BridgeConfig,
    chain: &NodeChain,
    listeners: &[(TcpListener, ListenerConfig)],
    devfee: Option<&devfee::DevFee>,
) -> Result<BridgeInfo> {
    let listeners = listeners
        .iter()
        .map(|(listener, settings)| {
            Ok(ListenerInfo {
                port: listener.local_addr()?.port(),
                tls: settings.tls,
                protocol: settings.protocol.name(),
                web: settings.web,
            })
        })
        .collect::<std::io::Result<_>>()?;
    Ok(BridgeInfo {
        network: chain.network.to_string(),
        chain_id: chain.chain_id.to_hex(),
        listeners,
        password: config.password.is_some(),
        tag: config.tag.clone(),
        start_difficulty: config.vardiff.start.as_f64(),
        min_difficulty: config.vardiff.min.as_f64(),
        max_difficulty: config.vardiff.max.as_ref().map(ShareDifficulty::as_f64),
        share_interval: config.vardiff.share_interval.as_secs(),
        dev_fee_percent: devfee.map_or(0.0, devfee::DevFee::percent),
        dev_fee_address: devfee.map(|fee| fee.address().to_owned()),
    })
}

fn log_settings(config: &BridgeConfig) {
    let vardiff = &config.vardiff;
    let max = match (&vardiff.max, vardiff.allow_above_network) {
        (Some(limit), true) => format_difficulty(limit),
        (Some(limit), false) => format!(
            "the lower of {} and the network difficulty",
            format_difficulty(limit)
        ),
        (None, false) => "the network difficulty".to_owned(),
        (None, true) => "the maximum representable difficulty".to_owned(),
    };
    tracing::info!(
        "share difficulty starts at {}, stays between {} and {max}, aiming at one share every {} s",
        format_difficulty(&vardiff.start),
        format_difficulty(&vardiff.min),
        vardiff.share_interval.as_secs()
    );
    let password = if config.password.is_some() {
        "required"
    } else {
        "not required"
    };
    tracing::info!(
        "up to {} miners, {} per address; password {password}",
        config.max_clients,
        config.max_clients_per_ip
    );
    if !config.allow.is_empty() {
        let ranges: Vec<_> = config.allow.iter().map(ToString::to_string).collect();
        tracing::info!("accepting miners only from {}", ranges.join(", "));
    }
    match &config.ban {
        Some(ban) => tracing::info!(
            "autoban on: {}s for {}% invalid shares in a batch of {}, or {} bad requests",
            ban.duration.as_secs(),
            ban.invalid_percent,
            ban.check_shares,
            ban.strikes
        ),
        None => tracing::info!("autoban off"),
    }
    if let Some(tag) = &config.tag {
        tracing::info!("every block is tagged \"{tag}\"");
    }
}
