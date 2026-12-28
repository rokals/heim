//! Les plugins : store, installation, mise à jour, réglages, page, journal, suppression.

use axum::Json;
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::response::IntoResponse;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::Core;
use crate::api::{ApiResult, AppState, bad_request, not_found};
use crate::plugin_host;
use crate::plugins::{self, Installed, Manifest};
use crate::settings::{self, Zigbee2MqttSettings};

fn lang(headers: &axum::http::HeaderMap) -> String {
    crate::api::lang_of(headers).to_string()
}

/// Un plugin tel que l'interface le montre (store ou installé).
fn view(m: &Manifest, lang: &str) -> Value {
    json!({
        "id": m.id,
        "name": m.display_name(lang),
        "category": m.category,
        "author": m.author,
        "description": m.description.get(lang),
        "icon": m.icon.clone().unwrap_or_else(|| "grid".into()),
        "memory_mb": m.memory_mb,
        "memory_note": m.memory_note.as_ref().map(|n| n.get(lang)),
        "version": m.version,
        "builtin": m.builtin,
        "homepage": m.homepage,
        "permissions": m.permissions,
        "native": m.native(),
        "too_new": !m.understood(),
        "available": m.builtin || m.understood() && (plugins::arch_key().is_some_and(|k| m.binaries.contains_key(k)) || m.manifest_url.is_some()),
    })
}

/// Mémoire et processeur d'un plugin externe, d'après le dernier relevé de la box.
fn usage(core: &Core, id: &str) -> Value {
    let snap = core.perf.last();
    let name = format!("plugin:{id}");
    snap.processes
        .iter()
        .find(|p| p.name == name)
        .map(|p| json!({ "memory": p.memory, "cpu": p.cpu }))
        .unwrap_or(Value::Null)
}

fn installed_view(core: &Core, p: &Installed, store: &[Manifest], lang: &str) -> Value {
    // Pas encore téléchargé : le store en dit déjà l'essentiel.
    let m = p
        .manifest
        .clone()
        .or_else(|| store.iter().find(|m| m.id == p.id).cloned());
    let mut v = m
        .as_ref()
        .map(|m| view(m, lang))
        .unwrap_or_else(|| json!({ "id": p.id, "name": p.id }));
    v["installed"] = json!(true);
    v["enabled"] = json!(p.enabled);
    v["official"] = json!(p.official);
    v["source"] = json!(p.source);
    if !p.builtin {
        let defs = m.as_ref().map(|m| m.settings.clone()).unwrap_or_default();
        v["settings_schema"] = json!(
            defs.iter()
                .map(|d| json!({
                    "key": d.key, "type": d.kind, "label": d.label.get(lang),
                    "help": d.help.as_ref().map(|h| h.get(lang)), "required": d.required,
                    "default": d.default, "options": d.options,
                }))
                .collect::<Vec<_>>()
        );
        v["settings"] = json!(plugins::public_settings(&defs, &p.settings));
        v["run"] = json!(core.plugins.state(&p.id));
        v["usage"] = usage(core, &p.id);
        v["waiting"] = json!(p.manifest.is_none() || !core.plugins.has_binary(&p.id));
        v["trouble"] = json!(
            core.plugins
                .trouble
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&p.id)
                .map(|t| crate::i18n::tr(lang, t).into_owned())
        );
    }
    v
}

pub async fn list(
    State(app): State<AppState>,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    let core = app.core();
    let lang = lang(&headers);
    let s = core.plugin_settings();
    let store = core.plugin_store().await;
    let updates = core.plugin_updates().await;
    let installed: Vec<Value> = s
        .installed
        .values()
        .map(|p| {
            let mut v = installed_view(core, p, &store, &lang);
            v["update"] = json!(
                updates
                    .iter()
                    .find(|u| u.id == p.id)
                    .and_then(|u| u.manifest.version.clone())
            );
            v
        })
        .collect();
    let catalog: Vec<Value> = store
        .iter()
        .map(|m| {
            let mut v = view(m, &lang);
            v["installed"] = json!(s.has(&m.id));
            v["official"] = json!(!m.community);
            v
        })
        .collect();
    Json(json!({
        "installed": installed,
        "store": catalog,
        "categories": plugins::CATEGORIES,
        "arch": plugins::arch_key(),
        "auto_update": s.auto_update,
    }))
}

#[derive(Deserialize)]
pub struct SourceInput {
    source: String,
}

/// Lit le manifeste d'un dépôt externe, sans rien installer (pour l'avertissement).
pub async fn preview(
    State(app): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(input): Json<SourceInput>,
) -> ApiResult<impl IntoResponse> {
    let core = app.core();
    let (m, url) = core
        .plugins
        .fetch_manifest(&input.source)
        .await
        .map_err(bad_request)?;
    let mut v = view(&m, &lang(&headers));
    v["source"] = json!(url);
    v["official"] = json!(false);
    v["installed"] = json!(core.plugin_settings().has(&m.id));
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct InstallInput {
    /// Un plugin du store (intégré ou officiel).
    #[serde(default)]
    id: Option<String>,
    /// Ou un dépôt externe.
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    settings: Map<String, Value>,
}

pub async fn install(
    State(app): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(input): Json<InstallInput>,
) -> ApiResult<impl IntoResponse> {
    let core = app.core();
    let lang = lang(&headers);
    let store = core.plugin_store().await;
    let entry = match (&input.id, &input.source) {
        (Some(id), _) => {
            let m = store
                .iter()
                .find(|m| &m.id == id)
                .cloned()
                .ok_or_else(|| not_found(id))?;
            if m.builtin {
                install_builtin(core, id).map_err(bad_request)?
            } else {
                let url = m
                    .manifest_url
                    .ok_or_else(|| bad_request("plugin du store sans manifeste"))?;
                core.install_external(None, url, !m.community, &input.settings)
                    .await
                    .map_err(bad_request)?
            }
        }
        (None, Some(src)) => {
            let (m, url) = core
                .plugins
                .fetch_manifest(src)
                .await
                .map_err(bad_request)?;
            // Le dépôt d'un plugin du store, ajouté à la main : c'est bien l'officiel.
            let official = store.iter().any(|s| {
                s.id == m.id && !s.community && s.manifest_url.as_deref() == Some(url.as_str())
            });
            core.install_external(Some(m), url, official, &input.settings)
                .await
                .map_err(bad_request)?
        }
        (None, None) => return Err(bad_request("indiquez un plugin ou un dépôt")),
    };
    let name = entry
        .manifest
        .as_ref()
        .or_else(|| store.iter().find(|m| m.id == entry.id))
        .map_or_else(|| entry.id.clone(), |m| m.display_name(&lang));
    core.bus.publish(crate::bus::Event::Log {
        kind: "system".into(),
        message: format!(
            "Plugin {name} installé{}",
            if entry.official {
                ""
            } else {
                " (dépôt externe)"
            }
        ),
        entity_id: None,
        actor: None,
    });
    Ok(Json(installed_view(core, &entry, &store, &lang)))
}

fn install_builtin(core: &Core, id: &str) -> Result<Installed, String> {
    let entry = core.edit_plugins(|s| {
        if s.has(id) {
            return Err("déjà installé".into());
        }
        let p = crate::plugin_care::builtin(id);
        s.installed.insert(id.into(), p.clone());
        Ok(p)
    })?;
    enable_builtin(core, id, true);
    core.apply_discovery();
    Ok(entry)
}

/// Met un plugin à jour maintenant.
pub async fn upgrade(
    State(app): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let core = app.core().clone();
    // À part : une page fermée au milieu ne doit pas laisser le plugin entre deux versions.
    let c = core.clone();
    let p = tokio::spawn(async move { c.update_external(&id).await })
        .await
        .map_err(|e| bad_request(e.to_string()))?
        .map_err(bad_request)?;
    let store = core.plugins.store(None).await;
    Ok(Json(installed_view(&core, &p, &store, &lang(&headers))))
}

#[derive(Deserialize)]
pub struct PluginOptions {
    auto_update: bool,
}

pub async fn put_settings(
    State(app): State<AppState>,
    Json(input): Json<PluginOptions>,
) -> ApiResult<impl IntoResponse> {
    app.core()
        .edit_plugins(|s| {
            s.auto_update = input.auto_update;
            Ok(())
        })
        .map_err(bad_request)?;
    Ok(Json(json!({ "auto_update": input.auto_update })))
}

#[derive(Deserialize)]
pub struct PageQuery {
    /// Les blocs que le plugin ajoute à la fiche de cet appareil.
    #[serde(default)]
    device: Option<String>,
}

/// La page d'un plugin : des blocs, que l'interface dessine.
pub async fn page(
    State(app): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<PageQuery>,
) -> ApiResult<impl IntoResponse> {
    let body = json!({ "method": "page", "device": q.device, "lang": lang(&headers) });
    let mut page = plugin_host::request(app.core(), &id, body, Duration::from_secs(25))
        .await
        .map_err(bad_request)?;
    plugin_host::draw_qr(&mut page);
    Ok(Json(page))
}

#[derive(Deserialize)]
pub struct PageAction {
    action: String,
    #[serde(default)]
    params: Map<String, Value>,
    #[serde(default)]
    device: Option<String>,
}

/// Un bouton ou un formulaire de cette page. Certains prennent du temps (appairage).
pub async fn action(
    State(app): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<PageAction>,
) -> ApiResult<impl IntoResponse> {
    let body = json!({
        "method": "action", "action": input.action, "params": input.params,
        "device": input.device, "lang": lang(&headers),
    });
    let r = plugin_host::request(app.core(), &id, body, Duration::from_secs(200))
        .await
        .map_err(bad_request)?;
    Ok(Json(r))
}

/// Allume ou éteint une connexion intégrée (comme son interrupteur dans Connexions).
fn enable_builtin(core: &Core, id: &str, on: bool) {
    match id {
        crate::screen::PLUGIN_ID => {
            let mut s: crate::screen::ScreenSettings = core
                .settings
                .get(crate::screen::SETTINGS_KEY)
                .unwrap_or_default();
            s.enabled = on;
            let _ = core.settings.set(crate::screen::SETTINGS_KEY, &s);
            if let Err(e) = crate::screen::request_overlay(&core.data_dir, &s) {
                tracing::warn!("écran : {e}");
            }
            core.apply_screen();
        }
        "zigbee2mqtt" => {
            if let Some(mut z) = core
                .settings
                .get::<Zigbee2MqttSettings>(settings::ZIGBEE2MQTT)
            {
                z.enabled = on && !z.host.trim().is_empty();
                let _ = core.settings.set(settings::ZIGBEE2MQTT, &z);
                core.apply_zigbee_settings();
            }
            if !on {
                let mut l: crate::zigbee_local::LocalSettings = core
                    .settings
                    .get(crate::zigbee_local::SETTINGS_KEY)
                    .unwrap_or_default();
                if l.enabled {
                    l.enabled = false;
                    let _ = core.settings.set(crate::zigbee_local::SETTINGS_KEY, &l);
                    let z = core.zigbee_local.clone();
                    tokio::spawn(async move {
                        let _ = z.stop().await;
                    });
                }
            }
        }
        _ => {}
    }
}

#[derive(Deserialize)]
pub struct RemoveQuery {
    /// Vrai : avec ses appareils, ses clés et ses réglages. Sinon, ils reviendront avec lui.
    #[serde(default)]
    erase: bool,
}

pub async fn uninstall(
    State(app): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<RemoveQuery>,
) -> ApiResult<impl IntoResponse> {
    let core = app.core().clone();
    let p = core
        .plugin_settings()
        .installed
        .remove(&id)
        .ok_or_else(|| not_found(&id))?;
    if !p.builtin {
        let i = id.clone();
        tokio::spawn(async move { core.uninstall_external(&i, q.erase).await })
            .await
            .map_err(|e| bad_request(e.to_string()))?
            .map_err(bad_request)?;
        return Ok(Json(json!({ "removed": id, "erased": q.erase })));
    }
    core.edit_plugins(|s| {
        let needed = |p: &Installed| p.manifest.as_ref().is_some_and(|m| !m.native());
        if id == "mqtt_discovery" && s.installed.values().any(needed) {
            return Err("des plugins externes s'en servent : désinstallez-les d'abord".to_string());
        }
        s.installed.remove(&id);
        Ok(())
    })
    .map_err(bad_request)?;
    enable_builtin(&core, &id, false);
    core.apply_discovery();
    Ok(Json(json!({ "removed": id, "erased": false })))
}

#[derive(Deserialize)]
pub struct UpdateInput {
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    settings: Option<Map<String, Value>>,
}

pub async fn update(
    State(app): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<UpdateInput>,
) -> ApiResult<impl IntoResponse> {
    let core = app.core();
    let lang = lang(&headers);
    if !core.plugin_settings().has(&id) {
        return Err(not_found(&id));
    }
    let p = core
        .edit_plugins(|s| {
            let p = s.installed.get_mut(&id).ok_or("plugin inconnu")?;
            let defs = p
                .manifest
                .as_ref()
                .map(|m| m.settings.clone())
                .unwrap_or_default();
            if let Some(new) = &input.settings {
                // Un mot de passe laissé masqué (« •••••• ») garde l'ancien.
                let mut merged = new.clone();
                for d in defs.iter().filter(|d| d.kind == "password") {
                    if merged.get(&d.key).and_then(Value::as_str) == Some("••••••")
                        && let Some(old) = p.settings.get(&d.key)
                    {
                        merged.insert(d.key.clone(), old.clone());
                    }
                }
                p.settings = plugins::clean_settings(&defs, &merged)?;
            }
            if let Some(on) = input.enabled {
                if on && !p.builtin {
                    plugins::clean_settings(&defs, &p.settings)?;
                }
                p.enabled = on;
            }
            Ok(p.clone())
        })
        .map_err(bad_request)?;
    if p.builtin {
        if input.enabled.is_some() {
            enable_builtin(core, &id, p.enabled);
        }
    } else {
        core.apply_external(&p);
    }
    core.apply_discovery();
    let store = core.plugins.store(None).await;
    Ok(Json(installed_view(core, &p, &store, &lang)))
}

pub async fn restart(
    State(app): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let core = app.core();
    let s = core.plugin_settings();
    let p = s.installed.get(&id).ok_or_else(|| not_found(&id))?;
    if p.builtin {
        return Err(bad_request("connexion intégrée : rien à relancer"));
    }
    core.apply_external(p);
    Ok(Json(json!({ "restarted": id })))
}

pub async fn log(State(app): State<AppState>, Path(id): Path<String>) -> impl IntoResponse {
    Json(json!({ "lines": app.core().plugins.log(&id) }))
}
