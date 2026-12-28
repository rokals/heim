//! Le centre de notifications (la cloche) : lire, marquer lu, retirer, régler.

use axum::Json;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use serde_json::json;

use crate::accounts::Role;
use crate::api::{ApiResult, AppState, Caller, bad_request};
use crate::center::{CenterSettings, SETTINGS_KEY, Viewer};

fn viewer(caller: &Option<axum::Extension<Caller>>) -> Viewer {
    match caller {
        Some(axum::Extension(c)) => Viewer {
            account: c.user.as_ref().map(|u| u.id.clone()),
            admin: c.role == Role::Admin,
        },
        None => Viewer {
            account: None,
            admin: false,
        },
    }
}

pub async fn get_center(
    State(app): State<AppState>,
    caller: Option<axum::Extension<Caller>>,
) -> impl IntoResponse {
    let v = viewer(&caller);
    let c = &app.core().center;
    Json(json!({
        "notes": c.list(&v),
        "unread": c.unread(&v),
        "seen_at": c.seen_at(&v),
    }))
}

pub async fn mark_seen(
    State(app): State<AppState>,
    caller: Option<axum::Extension<Caller>>,
) -> impl IntoResponse {
    app.core().center.mark_seen(&viewer(&caller));
    Json(json!({ "ok": true }))
}

pub async fn dismiss(
    State(app): State<AppState>,
    caller: Option<axum::Extension<Caller>>,
    Path(id): Path<u64>,
) -> impl IntoResponse {
    let n = app.core().center.dismiss(Some(id), &viewer(&caller));
    Json(json!({ "removed": n }))
}

pub async fn dismiss_all(
    State(app): State<AppState>,
    caller: Option<axum::Extension<Caller>>,
) -> impl IntoResponse {
    let n = app.core().center.dismiss(None, &viewer(&caller));
    Json(json!({ "removed": n }))
}

pub async fn get_settings(State(app): State<AppState>) -> impl IntoResponse {
    let s: CenterSettings = app.core().settings.get(SETTINGS_KEY).unwrap_or_default();
    Json(s)
}

pub async fn put_settings(
    State(app): State<AppState>,
    Json(mut input): Json<CenterSettings>,
) -> ApiResult<impl IntoResponse> {
    for (i, r) in input.energy.iter_mut().enumerate() {
        if r.id.trim().is_empty() {
            r.id = format!("r{}", chrono::Utc::now().timestamp_millis() + i as i64);
        }
    }
    input.validate().map_err(bad_request)?;
    app.core()
        .settings
        .set(SETTINGS_KEY, &input)
        .map_err(bad_request)?;
    Ok(Json(input))
}

/// Les mises à jour à faire, épinglées en haut de l'onglet Système : Heim, les extensions
/// (plugins du store), les fichiers système de la box.
pub async fn pinned(State(app): State<AppState>) -> impl IntoResponse {
    let core = app.core();
    let mut list = Vec::new();
    let up = core.updater.status();
    if let Some(latest) = up.latest.as_ref().filter(|_| up.available) {
        list.push(json!({
            "kind": "heim",
            "title": format!("Heim {}", latest.version),
            "message": format!("Version installée : {}", up.current),
            "installing": up.installing,
            "can_install": up.can_install,
            "blocker": up.install_blocker,
            "open": "#reglages/systeme",
        }));
    }
    for u in core.plugin_updates().await {
        list.push(json!({
            "kind": "plugin",
            "id": u.id,
            "title": format!("{} {}", u.name, u.manifest.version.unwrap_or_default()),
            "message": format!("Version installée : {}", u.have),
            "open": format!("#reglages/integrations/plugin:{}", u.id),
        }));
    }
    let sys = crate::sysfiles::status(&core.data_dir);
    if sys["managed"] == true && sys["status"] == "failed" {
        list.push(json!({
            "kind": "system",
            "title": "Fichiers système de la box",
            "message": sys["message"].as_str().unwrap_or("la dernière mise à jour n'a pas abouti"),
            "open": "#reglages/systeme",
        }));
    }
    Json(list)
}
