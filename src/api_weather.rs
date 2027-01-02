//! API de la météo : la page, ses réglages, le choix des sources.

use axum::Json;
use axum::extract::State;
use axum::response::IntoResponse;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::Core;
use crate::api::{ApiResult, AppState, bad_request, lang_of};
use crate::weather::{self, ALERTS, Config, FORECAST};

pub async fn get_weather(State(app): State<AppState>) -> impl IntoResponse {
    Json(weather::view(app.core()).await)
}

/// Les plugins qui peuvent tenir un rôle : installés ou dans le store.
pub(crate) async fn choices(core: &Core, role: &str, lang: &str) -> Vec<Value> {
    let installed = core.plugin_settings().installed;
    let mut all = core.plugin_store().await;
    for p in installed.values() {
        if let Some(m) = &p.manifest
            && !all.iter().any(|x| x.id == m.id)
        {
            all.push(m.clone());
        }
    }
    all.iter()
        .filter(|m| m.provides.iter().any(|p| p == role) && m.understood())
        .map(|m| {
            let here = installed.get(&m.id);
            let run = core.plugins.state(&m.id);
            json!({
                "id": m.id,
                "name": m.display_name(lang),
                "description": m.description.get(lang),
                "installed": here.is_some(),
                "enabled": here.is_some_and(|p| p.enabled),
                "waiting": here.is_some_and(|p| p.manifest.is_none()),
                "status": run.as_ref().and_then(|r| r.status.clone()),
                "detail": run.as_ref().and_then(|r| r.detail.clone()),
            })
        })
        .collect()
}

pub async fn get_config(
    State(app): State<AppState>,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    let core = app.core();
    let lang = lang_of(&headers);
    let cfg = weather::config(core);
    Json(json!({
        "config": cfg,
        "limits": weather::WATCHES.iter().map(|(id, r)| (id.to_string(), json!(r))).collect::<Map<_, _>>(),
        "located": core.settings.get_raw(crate::settings::LOCATION).is_some(),
        "forecast": { "current": weather::source_of(core, &cfg, FORECAST), "choices": choices(core, FORECAST, lang).await },
        "alerts": { "current": weather::source_of(core, &cfg, ALERTS), "choices": choices(core, ALERTS, lang).await },
    }))
}

pub async fn put_config(
    State(app): State<AppState>,
    Json(input): Json<Config>,
) -> ApiResult<impl IntoResponse> {
    let core = app.core();
    let old = weather::config(core);
    let mut c = input.validate().map_err(bad_request)?;
    // Les sources se choisissent à part : elles installent et arrêtent des plugins.
    c.forecast = old.forecast;
    c.alerts = old.alerts;
    core.settings.set(weather::KEY, &c).map_err(bad_request)?;
    core.weather.refresh();
    Ok(Json(json!({ "config": c })))
}

#[derive(Deserialize)]
pub struct SourceInput {
    /// « forecast » ou « alerts ».
    role: String,
    /// Le plugin, ou vide pour aucun.
    #[serde(default)]
    id: String,
}

/// Choisit la source d'un rôle. Le plugin doit être installé ; celui qui ne sert plus s'arrête.
pub async fn put_source(
    State(app): State<AppState>,
    Json(input): Json<SourceInput>,
) -> ApiResult<impl IntoResponse> {
    let core = app.core();
    let role = match input.role.as_str() {
        "forecast" => FORECAST,
        "alerts" => ALERTS,
        _ => return Err(bad_request("rôle inconnu")),
    };
    let mut cfg = weather::config(core);
    let before = weather::source_of(core, &cfg, role);
    if !input.id.is_empty() {
        let fits = core
            .plugin_settings()
            .installed
            .get(&input.id)
            .and_then(|p| p.manifest.clone())
            .is_some_and(|m| m.provides.iter().any(|p| p == role));
        if !fits {
            return Err(bad_request("installez d'abord ce plugin"));
        }
    }
    if role == FORECAST {
        cfg.forecast = Some(input.id.clone());
    } else {
        cfg.alerts = Some(input.id.clone());
    }
    core.settings.set(weather::KEY, &cfg).map_err(bad_request)?;
    if !input.id.is_empty() {
        switch(core, &input.id, true).map_err(bad_request)?;
    }
    // L'ancien ne sert plus à rien : inutile qu'il continue d'interroger son service.
    if let Some(old) = before.filter(|b| *b != input.id) {
        let now = [FORECAST, ALERTS].map(|r| weather::source_of(core, &cfg, r));
        let only_sources = core
            .plugin_settings()
            .installed
            .get(&old)
            .and_then(|p| p.manifest.as_ref())
            .is_some_and(|m| m.provides.iter().all(|p| p == FORECAST || p == ALERTS));
        if only_sources && !now.contains(&Some(old.clone())) {
            switch(core, &old, false).map_err(bad_request)?;
        }
    }
    core.weather.refresh();
    Ok(Json(json!({ "ok": true })))
}

/// Allume ou éteint un plugin. Déjà allumé : relancé, pour qu'il redonne tout de suite ses données.
fn switch(core: &Core, id: &str, on: bool) -> Result<(), String> {
    let p = core.edit_plugins(|s| {
        let p = s.installed.get_mut(id).ok_or("plugin retiré")?;
        p.enabled = on;
        Ok(p.clone())
    })?;
    core.apply_external(&p);
    Ok(())
}
