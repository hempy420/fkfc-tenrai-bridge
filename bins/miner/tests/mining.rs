mod support;
mod templates;

use clap::Parser;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use support::{ADDRESS, Node, free_address, gpu_apis, mine, scratch};
use tenrai_mining::stratum::{
    ClientMessage, ServerMessage, SubscribeResult,
    v2::{self, ClientCodec, ClientEvent},
};
use tenrai_stratum_bridge::{BridgeConfig, Cli};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines},
    net::{
        TcpStream,
        tcp::{OwnedReadHalf, OwnedWriteHalf},
    },
    time::timeout,
};
use tokio_rustls::{
    TlsConnector,
    rustls::{ClientConfig, RootCertStore, pki_types::ServerName},
};
use tokio_util::codec::Framed;

const REPLY_DEADLINE: Duration = Duration::from_secs(90);
const HIGH_FIXED_DIFFICULTY: &str = "d=18446744073709551616";

async fn solo(label: &str, devices: &[&str], tag: &str) {
    let node = Node::start(label).await;
    let mut args = vec!["--node", &node.mining_url, "-a", ADDRESS, "--tag", tag];
    args.extend_from_slice(devices);
    let log = mine(&args).await;
    assert!(log.contains("1 accepted at height"), "{log}");
    let block = node.registered_block(ADDRESS, tag).await;
    assert_eq!(block["reward_address"], ADDRESS);
}

async fn start_bridge(node: &Node, listen_flag: &str, extra: &[&str]) -> String {
    start_bridge_at(&node.mining_url, listen_flag, extra)
}

fn start_bridge_at(node_url: &str, listen_flag: &str, extra: &[&str]) -> String {
    let listen = free_address().to_string();
    let mut args = vec![
        "tenrai-stratum-bridge",
        "--node",
        node_url,
        listen_flag,
        &listen,
        "--tenq-mode",
        "light",
        "--no-api",
    ];
    args.extend_from_slice(extra);
    let config = BridgeConfig::from_cli(&Cli::try_parse_from(args).unwrap()).unwrap();
    tokio::spawn(tenrai_stratum_bridge::run(config));
    listen
}

struct Client {
    lines: Lines<BufReader<OwnedReadHalf>>,
    writer: OwnedWriteHalf,
}

impl Client {
    async fn connect(listen: &str) -> Self {
        let deadline = tokio::time::Instant::now() + REPLY_DEADLINE;
        let stream = loop {
            match TcpStream::connect(listen).await {
                Ok(stream) => break stream,
                Err(_) if tokio::time::Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                Err(error) => panic!("the bridge never listened: {error}"),
            }
        };
        let (reader, writer) = stream.into_split();
        Self {
            lines: BufReader::new(reader).lines(),
            writer,
        }
    }

    async fn send(&mut self, line: &str) {
        self.writer
            .write_all(format!("{line}\n").as_bytes())
            .await
            .unwrap();
    }

    async fn request(&mut self, id: u64, method: &str, params: Value) -> Value {
        let line = json!({"id": id, "method": method, "params": params}).to_string();
        self.send(&line).await;
        loop {
            let message = self.next().await.expect("the bridge closed the connection");
            if message["id"] == id {
                return message;
            }
        }
    }

    async fn notification(&mut self, method: &str) -> Value {
        loop {
            let message = self.next().await.expect("the bridge closed the connection");
            if message["method"] == method {
                return message["params"].clone();
            }
        }
    }

    /// True once the bridge hangs up without answering another request.
    async fn closed(&mut self) -> bool {
        while let Some(message) = self.next().await {
            if !message["method"].is_string() {
                return false;
            }
        }
        true
    }

    async fn next(&mut self) -> Option<Value> {
        let line = timeout(REPLY_DEADLINE, self.lines.next_line())
            .await
            .expect("the bridge did not answer")
            .ok()??;
        Some(serde_json::from_str(&line).unwrap())
    }

    async fn subscribe(&mut self) -> String {
        let reply = self
            .request(
                1,
                "mining.subscribe",
                json!([
                    "e2e-client/1",
                    "",
                    tenrai_traidag::TENQ_ALGORITHM_ID,
                    tenrai_traidag::TENQ_SPEC_REVISION
                ]),
            )
            .await;
        assert_eq!(reply["result"]["protocol"], "tenrai-mining-v1");
        reply["result"]["nonce_prefix"].as_str().unwrap().to_owned()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cpu_mining_on_a_node_reaches_a_cut() {
    solo("cpu", &["--cpu-only", "-t", "2"], "e2e cpu").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn opencl_mining_on_a_node_reaches_a_cut() {
    if !gpu_apis().contains("OpenCL") {
        eprintln!("no OpenCL GPU on this machine");
        return;
    }
    solo("opencl", &["--gpu-only", "--no-fallback"], "e2e opencl").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cuda_mining_on_a_node_reaches_a_cut() {
    if !gpu_apis().contains("CUDA") {
        eprintln!("no CUDA GPU on this machine");
        return;
    }
    solo(
        "cuda",
        &["--gpu-only", "--backend", "cuda", "--no-fallback"],
        "e2e cuda",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn hybrid_mining_through_the_bridge_reaches_a_cut() {
    let node = Node::start("bridge").await;
    let listen = start_bridge(&node, "--listen", &[]).await;
    let pool = format!("stratum+tcp://{listen}");
    let mut args = vec!["--stratum", &pool, "-a", ADDRESS, "-w", "rig1", "-t", "2"];
    args.extend(["--tag", "e2e hybrid"]);
    let log = mine(&args).await;
    assert!(log.contains("authorized on"), "{log}");
    node.registered_block(ADDRESS, "e2e hybrid").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn v1_mining_finds_a_block_with_a_harder_share_target() {
    let node = Node::start("bridge-v1-hard-share").await;
    let listen = start_bridge(
        &node,
        "--listen",
        &["--allow-share-difficulty-above-network"],
    )
    .await;
    let pool = format!("stratum+tcp://{listen}");
    let tag = "e2e v1 hard share";
    let log = mine(&[
        "--stratum",
        &pool,
        "-a",
        ADDRESS,
        "--tag",
        tag,
        "--cpu-only",
        "-t",
        "2",
        "-p",
        HIGH_FIXED_DIFFICULTY,
    ])
    .await;
    assert!(log.contains("authorized on"), "{log}");
    node.registered_block(ADDRESS, tag).await;
}

fn certificate(dir: &Path) -> (PathBuf, PathBuf) {
    let (cert, key) = (dir.join("bridge.crt"), dir.join("bridge.key"));
    assert!(tenrai_transport::create_self_signed(&cert, &key, &["localhost".to_owned()],).unwrap());
    (cert, key)
}

async fn handshake(
    config: ClientConfig,
    listen: &str,
) -> std::io::Result<tokio_rustls::client::TlsStream<TcpStream>> {
    let socket = TcpStream::connect(listen).await?;
    TlsConnector::from(Arc::new(config))
        .connect(ServerName::try_from("localhost").unwrap(), socket)
        .await
}

#[tokio::test(flavor = "multi_thread")]
async fn mining_through_a_tls_bridge_reaches_a_cut() {
    let node = Node::start("bridge-tls").await;
    let dir = scratch("tls");
    let (cert, key) = certificate(&dir);
    let listen = start_bridge(
        &node,
        "--listen-tls",
        &[
            "--tls-cert",
            cert.to_str().unwrap(),
            "--tls-key",
            key.to_str().unwrap(),
            "--tag",
            "/e2e-pool/",
        ],
    )
    .await;
    let port = listen.rsplit(':').next().unwrap();
    let pool = format!("stratum+tls://localhost:{port}");
    mine(&[
        "--stratum",
        &pool,
        "--tls-ca",
        cert.to_str().unwrap(),
        "-a",
        ADDRESS,
        "--cpu-only",
        "-t",
        "2",
    ])
    .await;
    node.registered_block(ADDRESS, "/e2e-pool/").await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn v2_mining_finds_a_block_with_a_harder_share_target() {
    let node = Node::start("bridge-v2").await;
    let dir = scratch("v2");
    let (cert, key) = certificate(&dir);
    let listen = start_bridge(
        &node,
        "--listen-v2-tls",
        &[
            "--no-v1",
            "--allow-share-difficulty-above-network",
            "--tls-cert",
            cert.to_str().unwrap(),
            "--tls-key",
            key.to_str().unwrap(),
            "--tag",
            "/e2e-v2/",
        ],
    )
    .await;
    let port = listen.rsplit(':').next().unwrap();
    let log = mine(&[
        "--stratum",
        &format!("stratum2+tls://localhost:{port}"),
        "--tls-ca",
        cert.to_str().unwrap(),
        "-a",
        ADDRESS,
        "--cpu-only",
        "-t",
        "2",
        "-p",
        HIGH_FIXED_DIFFICULTY,
    ])
    .await;
    assert!(
        log.contains("(V2, TLS 1.3 hybrid X25519MLKEM768 key exchange)"),
        "{log}"
    );
    node.registered_block(ADDRESS, "/e2e-v2/").await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_v2_port_speaks_v2_only_over_hybrid_tls() {
    let node = Node::start("bridge-v2-port").await;
    let dir = scratch("v2-port");
    let (cert, key) = certificate(&dir);
    let listen = start_bridge(
        &node,
        "--listen-v2-tls",
        &[
            "--no-v1",
            "--tls-cert",
            cert.to_str().unwrap(),
            "--tls-key",
            key.to_str().unwrap(),
        ],
    )
    .await;
    let mut roots = RootCertStore::empty();
    for certificate in tenrai_transport::read_certificates(&cert).unwrap() {
        roots.add(certificate).unwrap();
    }
    let pinned =
        |alpn: &[u8]| tenrai_transport::client_config(roots.clone(), vec![alpn.to_vec()]).unwrap();

    let deadline = tokio::time::Instant::now() + REPLY_DEADLINE;
    let stream = loop {
        match handshake(pinned(v2::ALPN), &listen).await {
            Ok(stream) => break stream,
            Err(_) if tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            Err(error) => panic!("no V2 handshake: {error}"),
        }
    };
    let mut wire = Framed::new(stream, ClientCodec::default());
    wire.send(ClientMessage::Subscribe {
        id: json!(1),
        agent: "e2e".into(),
        tag: String::new(),
        pow_algorithm_id: tenrai_traidag::TENQ_ALGORITHM_ID,
        spec_revision: tenrai_traidag::TENQ_SPEC_REVISION,
    })
    .await
    .unwrap();
    wire.send(ClientMessage::Authorize {
        id: json!(2),
        login: "rig7".into(),
        password: String::new(),
    })
    .await
    .unwrap();
    let mut answer = async || match timeout(REPLY_DEADLINE, wire.next()).await {
        Ok(Some(Ok(ClientEvent::Message(ServerMessage::Response { id, outcome })))) => {
            (id, outcome)
        }
        other => panic!("no answer: {other:?}"),
    };
    let (id, outcome) = answer().await;
    let subscribed: SubscribeResult = serde_json::from_value(outcome.unwrap()).unwrap();
    assert_eq!((id, subscribed.protocol.as_str()), (json!(1), v2::PROTOCOL));
    assert_eq!(subscribed.nonce_prefix.len(), 4);
    let (id, outcome) = answer().await;
    assert_eq!((id, outcome.unwrap_err().0), (json!(2), 27));

    assert!(
        handshake(pinned(b"tenrai-mining/1"), &listen)
            .await
            .is_err()
    );
    let mut provider = tokio_rustls::rustls::crypto::aws_lc_rs::default_provider();
    provider.kx_groups = vec![tokio_rustls::rustls::crypto::aws_lc_rs::kx_group::X25519];
    let mut classical = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&tokio_rustls::rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots.clone())
        .with_no_client_auth();
    classical.alpn_protocols = vec![v2::ALPN.to_vec()];
    assert!(handshake(classical, &listen).await.is_err());
    let mut plain = TcpStream::connect(&listen).await.unwrap();
    let line = json!({"id": 1, "method": "mining.subscribe", "params": ["e2e", "", tenrai_traidag::TENQ_ALGORITHM_ID, tenrai_traidag::TENQ_SPEC_REVISION]});
    plain
        .write_all(
            format!(
                "{line}
"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut answer = Vec::new();
    let _ = timeout(REPLY_DEADLINE, plain.read_to_end(&mut answer)).await;
    assert!(!answer.starts_with(b"{"), "a V1 line gets no V1 answer");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_bridge_checks_logins_and_closes_on_junk() {
    let node = Node::start("bridge-protocol").await;
    let dir = scratch("bridge-protocol");
    let password = dir.join("bridge.pass");
    std::fs::write(&password, "secret\n").unwrap();
    let listen = start_bridge(
        &node,
        "--listen",
        &["--password-file", password.to_str().unwrap()],
    )
    .await;

    // Missing identity closes the session. A mismatched revision returns a refusal.
    let mut legacy = Client::connect(&listen).await;
    legacy
        .send(&json!({"id": 1, "method": "mining.subscribe", "params": ["legacy", ""]}).to_string())
        .await;
    assert!(legacy.closed().await);
    let mut mismatched = Client::connect(&listen).await;
    let refused = mismatched
        .request(
            1,
            "mining.subscribe",
            json!([
                "wrong",
                "",
                tenrai_traidag::TENQ_ALGORITHM_ID,
                tenrai_traidag::TENQ_SPEC_REVISION - 1
            ]),
        )
        .await;
    assert_eq!(refused["error"][0], 20);
    let unauthorized = mismatched
        .request(2, "mining.authorize", json!([ADDRESS, "secret"]))
        .await;
    assert_eq!(unauthorized["error"][0], 24);

    let mut client = Client::connect(&listen).await;
    client.subscribe().await;
    let refused = client
        .request(2, "mining.authorize", json!([ADDRESS, "wrong"]))
        .await;
    assert_eq!(refused["error"][0], 24);
    assert!(client.closed().await, "a wrong password ends the session");

    let mut client = Client::connect(&listen).await;
    let prefix = client.subscribe().await;
    let no_address = client
        .request(2, "mining.authorize", json!(["rig7", "secret"]))
        .await;
    assert_eq!(no_address["error"][0], 27);
    let authorized = client
        .request(3, "mining.authorize", json!([ADDRESS, "secret,d=4096"]))
        .await;
    assert_eq!(authorized["result"], true);
    let notice = client.notification("mining.notify").await;
    let (share, block) = (
        notice["share_target"].as_str().unwrap(),
        notice["target"].as_str().unwrap(),
    );
    assert!(share >= block, "a share is never harder than a block");

    let malformed = client
        .request(4, "mining.submit", json!(["rig7", notice["job_id"], "zz"]))
        .await;
    assert_eq!(malformed["error"][0], 26);
    let nonce = format!("{}{prefix}", "00".repeat(30));
    let stale = client
        .request(5, "mining.submit", json!(["rig7", "ab".repeat(48), nonce]))
        .await;
    assert_eq!(stale["error"][0], 21);

    client.send("{").await;
    assert!(
        client.closed().await,
        "a malformed request ends the session"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_allow_list_turns_other_addresses_away() {
    let node = Node::start("bridge-allow").await;
    let listen = start_bridge(&node, "--listen", &["--allow", "10.0.0.0/8"]).await;
    let mut client = Client::connect(&listen).await;
    client
        .send(&json!({"id": 1, "method": "mining.subscribe", "params": ["e2e", "", tenrai_traidag::TENQ_ALGORITHM_ID, tenrai_traidag::TENQ_SPEC_REVISION]}).to_string())
        .await;
    assert!(client.closed().await);
}

fn developer_address() -> String {
    tenrai_primitives::Address::new(
        tenrai_traidag::RewardLock::key_mldsa65([7; 40]).expect("a mining lock"),
    )
    .to_text(tenrai_primitives::AddressNetwork::Development)
}

/// Tenrai's miner refuses work that pays another address than its own. So fee work goes only to
/// a miner that agreed to it with the `devfee` password option: a miner that did not keeps mining
/// for itself, even at the test rate of every other block.
#[tokio::test(flavor = "multi_thread")]
async fn a_miner_that_did_not_agree_to_the_developer_fee_gets_no_fee_work() {
    let node = Node::start("bridge-dev-fee").await;
    let developer = developer_address();
    assert_ne!(developer, ADDRESS);
    let listen = free_address().to_string();
    let args = [
        "fkfc-tenrai-bridge",
        "--node",
        &node.mining_url,
        "--listen",
        &listen,
        "--tenq-mode",
        "light",
        "--no-api",
    ];
    let config = BridgeConfig::from_cli(&Cli::try_parse_from(args).unwrap())
        .unwrap()
        .with_test_dev_fee(&developer, 5_000);
    tokio::spawn(tenrai_stratum_bridge::run(config));
    let pool = format!("stratum+tcp://{listen}");
    let tag = "e2e dev fee";
    // Each run stops after its first accepted block. After the first, a fee block would be due.
    for _ in 0..3 {
        let log = mine(&[
            "--stratum",
            &pool,
            "-a",
            ADDRESS,
            "-w",
            "rig1",
            "--cpu-only",
            "-t",
            "2",
            "--tag",
            tag,
        ])
        .await;
        assert!(log.contains("authorized on"), "{log}");
        assert!(!log.contains("pays another address"), "{log}");
    }
    node.registered_block(ADDRESS, tag).await;
    let recent = node.get("/v1/blocks/recent?limit=100").await.unwrap();
    for block in recent["blocks"].as_array().unwrap() {
        assert_ne!(block["reward_address"], developer.as_str());
    }
}

/// A miner that agreed gets fee work once a block is due: the header then pays the developer.
#[tokio::test(flavor = "multi_thread")]
async fn a_miner_that_agreed_gets_work_that_pays_the_developer_once_a_block_is_due() {
    let node = Node::start("bridge-dev-fee-agreed").await;
    let developer = developer_address();
    let listen = free_address().to_string();
    let args = [
        "fkfc-tenrai-bridge",
        "--node",
        &node.mining_url,
        "--listen",
        &listen,
        "--tenq-mode",
        "light",
        "--no-api",
    ];
    let config = BridgeConfig::from_cli(&Cli::try_parse_from(args).unwrap())
        .unwrap()
        .with_test_dev_fee(&developer, 5_000);
    tokio::spawn(tenrai_stratum_bridge::run(config));
    let pool = format!("stratum+tcp://{listen}");
    // One block for the miner makes a fee block due.
    mine(&[
        "--stratum",
        &pool,
        "-a",
        ADDRESS,
        "-w",
        "rig1",
        "--cpu-only",
        "-t",
        "2",
        "--tag",
        "e2e agreed",
    ])
    .await;
    node.registered_block(ADDRESS, "e2e agreed").await;
    let lock_of = |text: &str| {
        tenrai_primitives::Address::parse(text)
            .unwrap()
            .address
            .lock()
    };
    let header_lock = |notice: &Value| {
        let bytes = hex::decode(notice["header"].as_str().unwrap()).unwrap();
        tenrai_traidag::WorkHeader::from_bytes(&bytes)
            .unwrap()
            .reward_lock()
    };
    // Without the option: its own address.
    let mut plain = Client::connect(&listen).await;
    plain.subscribe().await;
    plain
        .request(
            2,
            "mining.authorize",
            json!([format!("{ADDRESS}.plain"), ""]),
        )
        .await;
    assert_eq!(
        header_lock(&plain.notification("mining.notify").await),
        lock_of(ADDRESS)
    );
    // With it: the developer's.
    let mut agreed = Client::connect(&listen).await;
    agreed.subscribe().await;
    agreed
        .request(
            2,
            "mining.authorize",
            json!([format!("{ADDRESS}.agreed"), "devfee"]),
        )
        .await;
    assert_eq!(
        header_lock(&agreed.notification("mining.notify").await),
        lock_of(&developer)
    );
}

/// With the fee off, which is what `--dev-fee-percent 0` gives, every block pays the miner.
#[tokio::test(flavor = "multi_thread")]
async fn without_the_developer_fee_every_block_pays_the_miner() {
    let node = Node::start("bridge-no-dev-fee").await;
    let listen = start_bridge(&node, "--listen", &["--dev-fee-percent", "0"]).await;
    let pool = format!("stratum+tcp://{listen}");
    let tag = "e2e no dev fee";
    for _ in 0..2 {
        mine(&[
            "--stratum",
            &pool,
            "-a",
            ADDRESS,
            "-w",
            "rig1",
            "--cpu-only",
            "-t",
            "2",
            "--tag",
            tag,
        ])
        .await;
    }
    node.registered_block(ADDRESS, tag).await;
    let recent = node.get("/v1/blocks/recent?limit=100").await.unwrap();
    for block in recent["blocks"].as_array().unwrap() {
        if block["miner_tag"] == tag {
            assert_eq!(block["reward_address"], ADDRESS);
        }
    }
}
