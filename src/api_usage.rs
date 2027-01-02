//! API des consommations : les pages électricité et eau, et leurs réglages.

use axum::Json;
use axum::extract::State;
use axum::response::IntoResponse;
use serde_json::json;

use crate::api::{ApiResult, AppState, bad_request};
use crate::usage::{self, Config};

pub async fn get_usage(State(app): State<AppState>) -> impl IntoResponse {
    Json(usage::view(app.core()).await)
}

pub async fn get_config(State(app): State<AppState>) -> impl IntoResponse {
    let core = app.core();
    let cfg = usage::config(core);
    let found = usage::suggest(&cfg, &core.registry.snapshot().await);
    Json(json!({ "config": cfg, "found": found }))
}

pub async fn put_config(
    State(app): State<AppState>,
    Json(input): Json<Config>,
) -> ApiResult<impl IntoResponse> {
    let core = app.core();
    let old = usage::config(core);
    let c = input.validate().map_err(bad_request)?;
    core.settings.set(usage::KEY, &c).map_err(bad_request)?;
    for l in &old.lines {
        // Un autre type sous le même nom : ses litres ne s'ajoutent pas à des kWh.
        if !c.lines.iter().any(|n| n.id == l.id && n.kind == l.kind) {
            core.usage.forget(core, &l.id);
        }
    }
    let found = usage::suggest(&c, &core.registry.snapshot().await);
    Ok(Json(json!({ "config": c, "found": found })))
}
