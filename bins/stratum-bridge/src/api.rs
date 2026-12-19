use crate::{
    bans::Bans,
    clients::ClientAdmission,
    stats::{BlockView, MinerView, Stats, Summary, WorkerView},
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::get,
};
use serde::{Deserialize, Serialize};
use std::{io, net::SocketAddr, sync::Arc};
use tenrai_mining::{api::Dashboard, history::HistoryView};

const MAX_BLOCKS: usize = 100;
const MAX_ADDRESS_BYTES: usize = 128;
const DASHBOARD: Dashboard = Dashboard {
    page: include_str!("../dashboard/index.html"),
    script: include_str!("../dashboard/app.js"),
    manifest: include_str!("../dashboard/manifest.webmanifest"),
};

#[derive(Clone)]
pub(crate) struct ApiState {
    pub(crate) stats: Arc<Stats>,
    pub(crate) admission: Arc<ClientAdmission>,
    pub(crate) bans: Arc<Bans>,
    pub(crate) explorer: Option<String>,
    pub(crate) control: crate::control::Control,
}

#[derive(Serialize)]
struct Overview {
    #[serde(flatten)]
    summary: Summary,
    explorer: Option<String>,
}

#[derive(Serialize)]
struct Workers {
    workers: Vec<WorkerView>,
}

#[derive(Serialize)]
struct Blocks {
    blocks: Vec<BlockView>,
}

#[derive(Serialize)]
struct AddressView {
    api_version: u8,
    address: String,
    verification_words: String,
}

#[derive(Deserialize)]
struct BlocksQuery {
    limit: Option<usize>,
}

pub(crate) async fn serve(
    bind: SocketAddr,
    state: ApiState,
    dashboard: bool,
) -> io::Result<SocketAddr> {
    tenrai_mining::api::serve(bind, router(state, dashboard)).await
}

fn router(state: ApiState, dashboard: bool) -> Router {
    let routes = Router::new()
        .route("/v1/stats", get(summary))
        .route("/v1/workers", get(workers))
        .route("/v1/miners/{address}", get(miner))
        .route("/v1/miners/{address}/history", get(miner_history))
        .route("/v1/address/{address}/words", get(address))
        .route("/v1/blocks", get(blocks))
        .route("/v1/history", get(history))
        .merge(crate::admin::routes())
        .with_state(state);
    let routes = if dashboard {
        FORK_ICONS
            .iter()
            .fold(routes, |routes, (path, bytes)| {
                routes.route(path, get(move || icon(bytes)))
            })
            .route(
                "/admin.js",
                get(|| text("text/javascript; charset=utf-8", ADMIN_SCRIPT)),
            )
            .route(
                "/fkfc.css",
                get(|| text("text/css; charset=utf-8", FORK_STYLE)),
            )
    } else {
        routes
    };
    tenrai_mining::api::finish(routes, dashboard.then_some(DASHBOARD))
}

/// The fork's own icons: the page, its tab and its home-screen entry show these, not Tenrai's.
const ADMIN_SCRIPT: &str = include_str!("../dashboard/admin.js");
const FORK_STYLE: &str = include_str!("../dashboard/fkfc.css");

async fn text(kind: &'static str, body: &'static str) -> impl axum::response::IntoResponse {
    ([(axum::http::header::CONTENT_TYPE, kind)], body)
}

const FORK_ICONS: [(&str, &[u8]); 5] = [
    (
        "/fkfc-icon-32.png",
        include_bytes!("../dashboard/icons/fkfc-icon-32.png"),
    ),
    (
        "/fkfc-icon-64.png",
        include_bytes!("../dashboard/icons/fkfc-icon-64.png"),
    ),
    (
        "/fkfc-icon-180.png",
        include_bytes!("../dashboard/icons/fkfc-icon-180.png"),
    ),
    (
        "/fkfc-icon-192.png",
        include_bytes!("../dashboard/icons/fkfc-icon-192.png"),
    ),
    (
        "/fkfc-icon-512.png",
        include_bytes!("../dashboard/icons/fkfc-icon-512.png"),
    ),
];

async fn icon(bytes: &'static [u8]) -> impl axum::response::IntoResponse {
    (
        [
            (axum::http::header::CONTENT_TYPE, "image/png"),
            (axum::http::header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        bytes,
    )
}

async fn summary(State(state): State<ApiState>) -> Json<Overview> {
    Json(Overview {
        summary: state
            .stats
            .summary(state.admission.connections(), state.bans.active()),
        explorer: state.explorer,
    })
}

async fn workers(State(state): State<ApiState>) -> Json<Workers> {
    Json(Workers {
        workers: state.stats.workers(),
    })
}

async fn miner(
    State(state): State<ApiState>,
    Path(address): Path<String>,
) -> Result<Json<MinerView>, StatusCode> {
    if address.len() > MAX_ADDRESS_BYTES || !address.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(StatusCode::BAD_REQUEST);
    }
    state
        .stats
        .miner(&address)
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

async fn address(Path(address): Path<String>) -> Result<Json<AddressView>, StatusCode> {
    if address.len() > MAX_ADDRESS_BYTES {
        return Err(StatusCode::BAD_REQUEST);
    }
    let verification_words =
        tenrai_mining::verification_words(&address).ok_or(StatusCode::BAD_REQUEST)?;
    Ok(Json(AddressView {
        api_version: 1,
        address,
        verification_words,
    }))
}

async fn miner_history(
    State(state): State<ApiState>,
    Path(address): Path<String>,
) -> Result<Json<HistoryView>, StatusCode> {
    if address.len() > MAX_ADDRESS_BYTES || !address.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(StatusCode::BAD_REQUEST);
    }
    state
        .stats
        .miner_history(&address)
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

async fn history(State(state): State<ApiState>) -> Result<Json<HistoryView>, StatusCode> {
    state
        .stats
        .history()
        .map(Json)
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)
}

async fn blocks(State(state): State<ApiState>, Query(query): Query<BlocksQuery>) -> Json<Blocks> {
    let limit = query.limit.unwrap_or(MAX_BLOCKS).min(MAX_BLOCKS);
    Json(Blocks {
        blocks: state.stats.blocks(limit),
    })
}

#[cfg(test)]
#[path = "tests/api.rs"]
mod tests;
