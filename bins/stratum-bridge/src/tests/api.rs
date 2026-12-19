use super::*;
use crate::{
    bans::Bans,
    clients::ClientLimits,
    stats::{BridgeInfo, ListenerInfo, Share},
};
use axum::{
    body::{Body, to_bytes},
    http::{Request, header},
    response::Response,
};
use serde_json::Value;
use tenrai_mining::stratum::{Protocol, ShareDifficulty};
use tower::ServiceExt;

const ADDRESS: &str =
    "dtrai1qyq3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zygs45vp8k";

fn state() -> ApiState {
    let stats = Arc::new(Stats::new(BridgeInfo {
        network: "development".into(),
        chain_id: "ab".repeat(48),
        listeners: vec![ListenerInfo {
            port: 28720,
            tls: false,
            protocol: "v1",
            web: false,
        }],
        password: false,
        tag: None,
        start_difficulty: 65_536.0,
        min_difficulty: 1.0,
        max_difficulty: None,
        share_interval: 20,
        dev_fee_percent: 0.0,
        dev_fee_address: None,
    }));
    let admission = ClientAdmission::new(
        ClientLimits {
            total: 8,
            per_ip: 4,
        },
        &ShareDifficulty::from_u64(20),
    )
    .unwrap();
    ApiState {
        stats,
        admission,
        bans: Arc::new(Bans::new(None)),
        explorer: Some("https://explorer.example/".into()),
        control: crate::control::Control::default(),
    }
}

async fn get(app: &Router, path: &str) -> (StatusCode, Response) {
    let response = app
        .clone()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    (response.status(), response)
}

async fn json(response: Response) -> Value {
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn the_dashboard_is_a_static_page_with_a_strict_policy() {
    let app = router(state(), true);
    let (status, page) = get(&app, "/").await;
    assert_eq!(status, StatusCode::OK);
    let headers = page.headers();
    assert!(
        headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    assert!(
        headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .starts_with("default-src 'self'")
    );
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    for path in [
        "/app.js",
        "/common.js",
        "/qr.js",
        "/theme.js",
        "/dashboard.css",
        "/tenrai-logo-white.png",
        "/tenrai-logo-technologies-white.png",
        "/favicon.ico",
        "/fkfc-icon-32.png",
        "/admin.js",
        "/fkfc.css",
        "/fkfc-icon-64.png",
        "/fkfc-icon-180.png",
        "/fkfc-icon-192.png",
        "/fkfc-icon-512.png",
        "/manifest.webmanifest",
        "/tenrai-icon-192.png",
        "/tenrai-icon-512.png",
        "/tenrai-apple-touch-icon.png",
        "/fonts/inter-latin.woff2",
        "/fonts/jetbrains-mono-latin.woff2",
    ] {
        assert_eq!(get(&app, path).await.0, StatusCode::OK, "{path}");
    }
    assert!(!DASHBOARD.page.contains("<script>") && !DASHBOARD.page.contains("style="));
}

#[test]
fn the_dashboard_says_it_is_a_fork_and_does_not_wear_tenrais_logo() {
    let page = DASHBOARD.page;
    assert!(page.contains("independent fork"));
    assert!(page.contains("not made, run or endorsed by Tenrai Technologies"));
    assert!(page.contains("Not affiliated with Tenrai Technologies"));
    assert!(!page.contains("tenrai-logo") && !page.contains("&copy;"));
    assert!(!DASHBOARD.manifest.contains("tenrai-icon"));
    assert!(!page.contains("favicon.ico") && page.contains("/fkfc-icon-32.png"));
}

#[tokio::test]
async fn without_the_dashboard_only_statistics_are_served() {
    let app = router(state(), false);
    assert_eq!(get(&app, "/").await.0, StatusCode::NOT_FOUND);
    let (status, response) = get(&app, "/v1/stats").await;
    assert_eq!(status, StatusCode::OK);
    let summary = json(response).await;
    assert_eq!(summary["network"], "development");
    assert_eq!(summary["stratum"]["listeners"][0]["port"], 28720);
    assert_eq!(summary["stratum"]["listeners"][0]["protocol"], "v1");
    assert_eq!(summary["protocols"][0]["protocol"], "v1");
    assert_eq!(summary["protocols"].as_array().unwrap().len(), 1);
    assert_eq!(summary["explorer"], "https://explorer.example/");
}

#[tokio::test]
async fn a_miner_is_looked_up_by_a_plain_address() {
    let state = state();
    let login = format!("{ADDRESS}.rig1");
    state
        .stats
        .connected(&login, ADDRESS, "rig1", "tenrai-miner/0.1.0", Protocol::V2);
    state.stats.share(
        &login,
        Protocol::V2,
        Share::Valid(ShareDifficulty::from_u64(600)),
    );
    let app = router(state, false);

    let (status, response) = get(&app, &format!("/v1/miners/{ADDRESS}")).await;
    assert_eq!(status, StatusCode::OK);
    let miner = json(response).await;
    assert_eq!(miner["workers"][0]["worker"], "rig1");
    assert_eq!(miner["workers"][0]["protocol"], "v2");
    assert_eq!(miner["workers"][0]["shares"]["valid"], 1);

    assert_eq!(
        get(&app, "/v1/miners/dtrai1unknown").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&app, "/v1/miners/%3Cscript%3E").await.0,
        StatusCode::BAD_REQUEST
    );
    let (_, workers) = get(&app, "/v1/workers").await;
    assert_eq!(
        json(workers).await["workers"][0]["agent"],
        "tenrai-miner/0.1.0"
    );
}

#[tokio::test]
async fn an_address_gets_its_verification_words() {
    let app = router(state(), false);
    let (status, response) = get(&app, &format!("/v1/address/{ADDRESS}/words")).await;
    assert_eq!(status, StatusCode::OK);
    let found = json(response).await;
    assert_eq!(found["address"], ADDRESS);
    assert_eq!(
        found["verification_words"],
        tenrai_mining::verification_words(ADDRESS).unwrap()
    );
    let long = "q".repeat(200);
    for bad in ["dtrai1unknown", "%3Cscript%3E", long.as_str()] {
        assert_eq!(
            get(&app, &format!("/v1/address/{bad}/words")).await.0,
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
}

#[tokio::test]
async fn the_block_list_is_capped() {
    let app = router(state(), false);
    let (status, response) = get(&app, "/v1/blocks?limit=100000").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json(response).await["blocks"], serde_json::json!([]));
    assert_eq!(
        get(&app, "/v1/blocks?limit=many").await.0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn the_charts_get_a_point_a_minute() {
    let state = state();
    state.stats.chart();
    let app = router(state, false);
    let (status, response) = get(&app, "/v1/history").await;
    assert_eq!(status, StatusCode::OK);
    let history = json(response).await;
    assert_eq!(history["step_seconds"], 60);
    assert_eq!(history["times"].as_array().unwrap().len(), 1);
    assert_eq!(history["series"]["hashrate"], serde_json::json!([0.0]));
    assert_eq!(
        history["series"]["network_hashrate"],
        serde_json::json!([null])
    );
}

#[tokio::test]
async fn each_address_gets_its_own_chart() {
    let state = state();
    let login = format!("{ADDRESS}.rig1");
    state
        .stats
        .connected(&login, ADDRESS, "rig1", "tenrai-miner/0.1.0", Protocol::V1);
    state.stats.chart();
    let app = router(state, false);
    let (status, response) = get(&app, &format!("/v1/miners/{ADDRESS}/history")).await;
    assert_eq!(status, StatusCode::OK);
    let history = json(response).await;
    assert_eq!(history["times"].as_array().unwrap().len(), 1);
    assert_eq!(history["series"]["hashrate"], serde_json::json!([0.0]));
    assert_eq!(
        get(&app, "/v1/miners/dtrai1unknown/history").await.0,
        StatusCode::NOT_FOUND
    );
}

fn admin_state(password: &str, args: &[&str]) -> (ApiState, std::path::PathBuf) {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let folder = std::env::temp_dir().join(format!(
        "fkfc-admin-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&folder).unwrap();
    let secret = folder.join("admin-password");
    std::fs::write(&secret, format!("{password}\n")).unwrap();
    let settings = folder.join("bridge.json");
    let mut all: Vec<std::ffi::OsString> = vec!["fkfc-tenrai-bridge".into()];
    all.extend(args.iter().map(Into::into));
    all.extend(["--admin-password-file".into(), secret.into_os_string()]);
    let mut cli = <crate::Cli as clap::Parser>::try_parse_from(&all).unwrap();
    cli.settings_file = Some(settings.clone());
    let control =
        crate::control::Control::from_cli(&cli, all, crate::logbuf::LogSink::default()).unwrap();
    (ApiState { control, ..state() }, settings)
}

async fn send(
    app: &Router,
    method: &str,
    path: &str,
    password: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(path);
    if let Some(password) = password {
        request = request.header(header::AUTHORIZATION, format!("Bearer {password}"));
    }
    let body = match body {
        Some(body) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        }
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn without_an_admin_password_the_settings_pages_are_off() {
    let app = router(state(), true);
    let (status, answer) = send(&app, "GET", "/v1/admin", None, None).await;
    assert_eq!(
        (status, &answer["enabled"]),
        (StatusCode::OK, &Value::Bool(false))
    );
    for (method, path) in [
        ("GET", "/v1/settings"),
        ("GET", "/v1/log"),
        ("POST", "/v1/restart"),
    ] {
        let (status, _) = send(&app, method, path, Some("anything at all"), None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    let change = serde_json::json!({"changes": {"autoban": true}});
    let (status, _) = send(&app, "POST", "/v1/settings", Some("x"), Some(change)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_settings_pages_need_the_admin_password() {
    let (state, settings) = admin_state("open sesame 42", &[]);
    let app = router(state, true);
    let (_, answer) = send(&app, "GET", "/v1/admin", None, None).await;
    assert_eq!(answer["enabled"], true);
    let change = serde_json::json!({"changes": {"start-difficulty": "4096"}});
    for password in [None, Some("wrong password")] {
        for (method, path, body) in [
            ("GET", "/v1/settings", None),
            ("GET", "/v1/log", None),
            ("POST", "/v1/restart", None),
            ("POST", "/v1/settings", Some(change.clone())),
        ] {
            let (status, answer) = send(&app, method, path, password, body).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
            assert!(answer["items"].is_null() && answer["lines"].is_null());
        }
    }
    assert!(!settings.exists());
}

#[tokio::test]
async fn a_setting_is_changed_checked_and_shown_through_the_dashboard() {
    let password = "open sesame 42";
    let (state, settings) = admin_state(password, &["--max-clients", "100"]);
    let app = router(state, true);
    let (status, answer) = send(&app, "GET", "/v1/settings", Some(password), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer["restart_needed"], false);
    let item = |answer: &Value, key: &str| {
        answer["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["key"] == key)
            .unwrap()
            .clone()
    };
    assert_eq!(item(&answer, "max-clients")["locked"], true);
    assert_eq!(item(&answer, "start-difficulty")["value"], "1048576");
    assert!(
        answer["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| { !item["key"].as_str().unwrap().contains("password") })
    );

    let wrong = serde_json::json!({"changes": {"dev-fee-percent": "50"}});
    let (status, answer) = send(&app, "POST", "/v1/settings", Some(password), Some(wrong)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(answer["error"].as_str().unwrap().contains("developer fee"));
    assert!(!settings.exists());

    let right = serde_json::json!({"changes": {"start-difficulty": "4096", "autoban": true}});
    let (status, answer) = send(&app, "POST", "/v1/settings", Some(password), Some(right)).await;
    assert_eq!(
        (status, &answer["saved"]),
        (StatusCode::OK, &Value::Bool(true))
    );
    let (_, answer) = send(&app, "GET", "/v1/settings", Some(password), None).await;
    assert_eq!(item(&answer, "start-difficulty")["value"], "4096");
    assert_eq!(item(&answer, "autoban")["value"], true);
    assert_eq!(answer["restart_needed"], true);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(saved["start-difficulty"], "4096");
}

#[tokio::test]
async fn the_log_page_shows_the_kept_lines_and_a_restart_is_passed_on() {
    use std::io::Write;
    let password = "open sesame 42";
    let (state, _) = admin_state(password, &[]);
    state.control.logs.set_console(false);
    writeln!(state.control.logs.writer(), "INFO first line").unwrap();
    writeln!(state.control.logs.writer(), "INFO second line").unwrap();
    let control = state.control.clone();
    let app = router(state, true);
    let (status, answer) = send(&app, "GET", "/v1/log?lines=1", Some(password), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer["lines"], serde_json::json!(["INFO second line"]));
    let (status, answer) = send(&app, "POST", "/v1/restart", Some(password), None).await;
    assert_eq!(
        (status, &answer["restarting"]),
        (StatusCode::OK, &Value::Bool(true))
    );
    let stop = tokio::time::timeout(std::time::Duration::from_secs(5), control.requested()).await;
    assert_eq!(stop.unwrap(), crate::control::Stop::Restart);
}
