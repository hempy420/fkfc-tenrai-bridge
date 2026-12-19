//! The dashboard's settings and log pages. Everything here but `/v1/admin` needs the admin
//! password, sent as `Authorization: Bearer <password>`; another site's page cannot send that
//! header here, because cross-origin requests are allowed for plain reads only.

use crate::{
    api::ApiState,
    control::{Access, Stop},
};
use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::time::Duration;

const MAX_LOG_LINES: usize = 2_000;
/// A wrong password is answered slowly.
const WRONG_PAUSE: Duration = Duration::from_millis(700);
/// The answer to a restart leaves before the bridge stops.
const RESTART_AFTER: Duration = Duration::from_millis(400);

pub(crate) fn routes() -> Router<ApiState> {
    Router::new()
        .route("/v1/admin", get(status))
        .route("/v1/settings", get(settings).post(change))
        .route("/v1/restart", post(restart))
        .route("/v1/log", get(log))
}

fn refuse(status: StatusCode, reason: &str) -> Response {
    (status, Json(json!({ "error": reason }))).into_response()
}

fn refusal(status: StatusCode, reason: &str) -> Box<Response> {
    Box::new(refuse(status, reason))
}

async fn allow(state: &ApiState, headers: &HeaderMap) -> Result<(), Box<Response>> {
    let given = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    match state.control.access(given) {
        Access::Granted => Ok(()),
        Access::Off => Err(refusal(
            StatusCode::FORBIDDEN,
            "the settings pages are off; start the bridge with --admin-password-file",
        )),
        Access::Locked => Err(refusal(
            StatusCode::TOO_MANY_REQUESTS,
            "too many wrong passwords; wait five minutes",
        )),
        Access::Wrong => {
            if given.is_some() {
                tokio::time::sleep(WRONG_PAUSE).await;
                tracing::warn!("a wrong admin password was given on the dashboard");
            }
            Err(refusal(
                StatusCode::UNAUTHORIZED,
                "the admin password is needed",
            ))
        }
    }
}

/// Whether the pages can be used at all; says nothing else.
async fn status(State(state): State<ApiState>) -> Json<Value> {
    Json(json!({ "enabled": state.control.admin_enabled() }))
}

async fn settings(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    if let Err(refusal) = allow(&state, &headers).await {
        return *refusal;
    }
    let Some(file) = &state.control.settings else {
        return refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "the bridge has no settings file it can write",
        );
    };
    match file.view() {
        Ok(items) => Json(json!({
            "file": file.path().display().to_string(),
            "restart_needed": file.restart_needed(),
            "can_restart": cfg!(unix),
            "items": items,
        }))
        .into_response(),
        Err(reason) => refuse(StatusCode::INTERNAL_SERVER_ERROR, &reason),
    }
}

#[derive(Deserialize)]
struct Change {
    changes: Map<String, Value>,
    #[serde(default)]
    restart: bool,
}

async fn change(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(change): Json<Change>,
) -> Response {
    if let Err(refusal) = allow(&state, &headers).await {
        return *refusal;
    }
    let Some(file) = state.control.settings.clone() else {
        return refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "the bridge has no settings file it can write",
        );
    };
    let keys: Vec<_> = change.changes.keys().cloned().collect();
    let changes = change.changes;
    // The check reads files and may write a certificate.
    let saved = tokio::task::spawn_blocking(move || file.apply(&changes)).await;
    match saved {
        Ok(Ok(())) => {
            tracing::info!("settings changed on the dashboard: {}", keys.join(", "));
            if change.restart {
                restart_soon(&state);
            }
            Json(json!({ "saved": true, "restarting": change.restart })).into_response()
        }
        Ok(Err(reason)) => refuse(StatusCode::UNPROCESSABLE_ENTITY, &reason),
        Err(_) => refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the settings check failed",
        ),
    }
}

async fn restart(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    if let Err(refusal) = allow(&state, &headers).await {
        return *refusal;
    }
    restart_soon(&state);
    Json(json!({ "restarting": true })).into_response()
}

fn restart_soon(state: &ApiState) {
    let control = state.control.clone();
    tokio::spawn(async move {
        tokio::time::sleep(RESTART_AFTER).await;
        control.request(Stop::Restart);
    });
}

#[derive(Deserialize)]
struct LogQuery {
    lines: Option<usize>,
}

async fn log(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Query(query): Query<LogQuery>,
) -> Response {
    if let Err(refusal) = allow(&state, &headers).await {
        return *refusal;
    }
    let count = query.lines.unwrap_or(300).clamp(1, MAX_LOG_LINES);
    Json(json!({ "lines": state.control.logs.lines(count) })).into_response()
}
