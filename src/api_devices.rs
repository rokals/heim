//! Routes de la v0.6 : Tuya et Matter.

use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{ApiResult, AppState, bad_request};
use crate::integrations::tuya_account::{self, Restore};
use crate::integrations::{matter, tuya};

// ---- Tuya -------------------------------------------------------------------------

/// Les clés locales ne ressortent jamais : on dit seulement si elles sont là.
fn public_tuya(s: &tuya::TuyaSettings) -> Value {
    let devices: Vec<Value> = s
        .devices
        .iter()
        .map(|d| {
            let mapped = tuya::map_device(d);
            json!({
                "id": d.id,
                "name": d.name,
                "ip": d.ip,
                "version": d.version,
                "category": d.category,
                "product_name": d.product_name,
                "has_key": d.key.len() == 16,
                "supported": !mapped.is_empty(),
                "entities": mapped.iter().map(|m| m.meta.entity_id.clone()).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({ "enabled": s.enabled, "devices": devices })
}

pub async fn get_tuya(State(app): State<AppState>) -> impl IntoResponse {
    let s: tuya::TuyaSettings = app
        .core()
        .settings
        .get(tuya::SETTINGS_KEY)
        .unwrap_or_default();
    Json(public_tuya(&s))
}

#[derive(Deserialize)]
pub struct DeviceInput {
    id: String,
    #[serde(default)]
    name: String,
    /// Vide ou absent : on garde la clé actuelle.
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    ip: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    category: Option<String>,
}

#[derive(Deserialize)]
pub struct TuyaInput {
    enabled: bool,
    devices: Vec<DeviceInput>,
}

pub async fn put_tuya(
    State(app): State<AppState>,
    Json(input): Json<TuyaInput>,
) -> ApiResult<impl IntoResponse> {
    let core = app.core();
    core.edit_tuya(|s| edit_list(s, input))
        .map_err(bad_request)?;
    core.apply_tuya_settings();
    let s: tuya::TuyaSettings = core.settings.get(tuya::SETTINGS_KEY).unwrap_or_default();
    Ok(Json(public_tuya(&s)))
}

/// La liste envoyée par l'interface : ce qu'elle ne dit pas est gardé.
fn edit_list(current: &mut tuya::TuyaSettings, input: TuyaInput) -> Result<(), String> {
    let mut devices = Vec::new();
    for d in input.devices {
        let id = d.id.trim().to_string();
        if id.is_empty() {
            return Err("chaque appareil doit avoir un identifiant".into());
        }
        let old = current.devices.iter().find(|o| o.id == id);
        let key = match d
            .key
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
        {
            Some(k) => k,
            None => old.map(|o| o.key.clone()).unwrap_or_default(),
        };
        if key.len() != 16 {
            return Err(format!(
                "{} : la clé locale doit faire 16 caractères",
                if d.name.is_empty() { &id } else { &d.name }
            ));
        }
        let ip = d.ip.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if let Some(ip) = &ip
            && ip.parse::<std::net::Ipv4Addr>().is_err()
        {
            return Err(format!("adresse IP « {ip} » invalide"));
        }
        let version = d.version.filter(|v| !v.is_empty());
        if let Some(v) = &version
            && crate::integrations::tuya_proto::Version::parse(v).is_none()
        {
            return Err(format!("version « {v} » inconnue (3.3, 3.4 ou 3.5)"));
        }
        devices.push(tuya::TuyaDevice {
            name: if d.name.trim().is_empty() {
                old.map(|o| o.name.clone()).unwrap_or_else(|| id.clone())
            } else {
                d.name.trim().to_string()
            },
            key,
            ip,
            version,
            category: d
                .category
                .filter(|c| !c.is_empty())
                .or_else(|| old.and_then(|o| o.category.clone())),
            product_name: old.and_then(|o| o.product_name.clone()),
            mapping: old.map(|o| o.mapping.clone()).unwrap_or_default(),
            product_id: old.and_then(|o| o.product_id.clone()),
            profile: old.and_then(|o| o.profile.clone()),
            profile_mapping: old.map(|o| o.profile_mapping.clone()).unwrap_or_default(),
            cloud_name: old.and_then(|o| o.cloud_name.clone()),
            slug: old.and_then(|o| o.slug.clone()),
            id,
        });
    }
    // Retirés de la liste : la synchro Smart Life ne doit pas les remettre toute seule.
    for o in &current.devices {
        if !devices.iter().any(|d| d.id == o.id) {
            current.removed.retain(|r| r.id != o.id);
            current.removed.push(tuya::Removed {
                id: o.id.clone(),
                name: o.name.clone(),
            });
        }
    }
    current
        .removed
        .retain(|r| !devices.iter().any(|d: &tuya::TuyaDevice| d.id == r.id));
    current.enabled = input.enabled;
    current.devices = devices;
    Ok(())
}

/// Ajoute (ou met à jour) les appareils d'un `devices.json` de tinytuya.
pub async fn import_tuya(
    State(app): State<AppState>,
    body: String,
) -> ApiResult<impl IntoResponse> {
    let imported = tuya::import_tinytuya(&body).map_err(bad_request)?;
    let core = app.core();
    let m = core
        .merge_tuya(imported, false, &Restore::All, true)
        .map_err(bad_request)?;
    let s: tuya::TuyaSettings = core.settings.get(tuya::SETTINGS_KEY).unwrap_or_default();
    let mut out = public_tuya(&s);
    out["added"] = json!(m.added.len());
    out["updated"] = json!(m.updated);
    Ok(Json(out))
}

#[derive(Deserialize)]
pub struct TuyaQrInput {
    pub user_code: String,
    #[serde(default)]
    pub qrcode: Option<String>,
}

/// Connexion Smart Life, étape 1 : le QR code à scanner.
pub async fn tuya_qr(
    State(app): State<AppState>,
    Json(input): Json<TuyaQrInput>,
) -> ApiResult<impl IntoResponse> {
    use crate::integrations::tuya_cloud as cloud;
    let code = cloud::check_user_code(&input.user_code).map_err(bad_request)?;
    let qr = cloud::Cloud::default()
        .qr_start(&code)
        .await
        .map_err(|e| bad_request(e.to_string()))?;
    // Tuya l'a accepté : gardé pour tous les écrans.
    app.core()
        .edit_tuya(|s| {
            s.user_code = Some(code.clone());
            Ok(())
        })
        .map_err(bad_request)?;
    let svg = cloud::qr_svg(&cloud::qr_payload(&qr)).map_err(bad_request)?;
    Ok(Json(json!({ "qrcode": qr, "svg": svg })))
}

/// Étape 2 : l'appli a-t-elle validé ? Si oui, les clés de tous les appareils sont reprises.
pub async fn tuya_qr_poll(
    State(app): State<AppState>,
    Json(input): Json<TuyaQrInput>,
) -> ApiResult<impl IntoResponse> {
    use crate::integrations::tuya_cloud as cloud;
    let code = cloud::check_user_code(&input.user_code).map_err(bad_request)?;
    let qr = input
        .qrcode
        .ok_or_else(|| bad_request("QR code manquant"))?;
    let c = cloud::Cloud::default();
    let Some(token) = c.qr_result(&qr, &code).await.map_err(bad_request)? else {
        return Ok(Json(json!({ "pending": true })));
    };
    // Gardée avant tout le reste : ce QR code ne resservira pas.
    let core = app.core();
    core.tuya_account.install(token).await;
    let r = tuya_account::sync(core, Restore::All, true)
        .await
        .map_err(|e| bad_request(e.to_string()))?;
    Ok(Json(synced(core, &r)))
}

/// Les appareils, et ce que la synchro a changé.
fn synced(core: &crate::Core, r: &tuya_account::Report) -> Value {
    let s: tuya::TuyaSettings = core.settings.get(tuya::SETTINGS_KEY).unwrap_or_default();
    let mut out = public_tuya(&s);
    out["cloud_devices"] = json!(r.total);
    out["skipped"] = json!(r.skipped.len());
    out["skipped_names"] = json!(r.skipped);
    out["added"] = json!(r.added.len());
    out["updated"] = json!(r.updated);
    out["removed"] = json!(r.hidden);
    out
}

/// Le compte Smart Life relié : état, dernière synchro, dernière erreur. Jamais de jeton.
pub async fn tuya_cloud_status(State(app): State<AppState>) -> impl IntoResponse {
    let core = app.core();
    let s: tuya::TuyaSettings = core.settings.get(tuya::SETTINGS_KEY).unwrap_or_default();
    let mut out = core.tuya_account.public();
    out["removed"] = json!(s.removed);
    out["user_code"] = json!(s.user_code.or_else(|| core.tuya_account.user_code()));
    Json(out)
}

#[derive(Deserialize, Default)]
pub struct SyncInput {
    /// Remet aussi les appareils retirés de Heim.
    #[serde(default)]
    restore: bool,
    /// N'en remet qu'un.
    #[serde(default)]
    restore_id: Option<String>,
}

pub async fn tuya_cloud_sync(
    State(app): State<AppState>,
    input: Option<Json<SyncInput>>,
) -> ApiResult<impl IntoResponse> {
    let Json(input) = input.unwrap_or_default();
    let restore = match input.restore_id {
        Some(id) => Restore::One(id),
        None if input.restore => Restore::All,
        None => Restore::None,
    };
    let core = app.core();
    let r = tuya_account::sync(core, restore, false)
        .await
        .map_err(|e| bad_request(e.to_string()))?;
    Ok(Json(synced(core, &r)))
}

/// Déconnecte le compte : la session est révoquée puis effacée, les appareils et leurs clés
/// restent.
pub async fn tuya_cloud_disconnect(State(app): State<AppState>) -> impl IntoResponse {
    let revoked = app.core().tuya_account.disconnect().await;
    Json(json!({ "ok": true, "revoked": revoked }))
}

/// Les appareils Tuya qui s'annoncent sur le réseau (adresse IP, version).
pub async fn scan_tuya(State(app): State<AppState>) -> impl IntoResponse {
    let core = app.core();
    let found: Vec<tuya::Announce> = if core.tuya_running() {
        tokio::time::sleep(Duration::from_secs(6)).await;
        core.tuya_seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect()
    } else {
        tuya::scan(6).await
    };
    Json(found)
}

// ---- Matter -----------------------------------------------------------------------

fn matter_url(app: &AppState) -> Option<String> {
    let s: matter::MatterSettings = app
        .core()
        .settings
        .get(matter::SETTINGS_KEY)
        .unwrap_or_default();
    (!s.url.trim().is_empty()).then(|| matter::normalize_url(&s.url))
}

pub async fn get_matter(State(app): State<AppState>) -> impl IntoResponse {
    let s: matter::MatterSettings = app
        .core()
        .settings
        .get(matter::SETTINGS_KEY)
        .unwrap_or_default();
    let mut out = json!({ "enabled": s.enabled, "url": s.url });
    if let Some(url) = matter_url(&app).filter(|_| s.enabled) {
        match matter::server_info(&url).await {
            Ok(info) => {
                out["server"] = info;
                if let Ok(nodes) =
                    matter::request(&url, "get_nodes", json!({}), Duration::from_secs(10)).await
                {
                    out["nodes"] = json!(matter::summarize(
                        nodes.as_array().map(Vec::as_slice).unwrap_or(&[])
                    ));
                }
            }
            Err(e) => out["error"] = json!(e),
        }
    }
    Json(out)
}

pub async fn put_matter(
    State(app): State<AppState>,
    Json(s): Json<matter::MatterSettings>,
) -> ApiResult<impl IntoResponse> {
    if s.enabled && s.url.trim().is_empty() {
        return Err(bad_request("indiquez l'adresse du serveur Matter"));
    }
    let url = matter::normalize_url(&s.url);
    if s.enabled {
        matter::server_info(&url).await.map_err(bad_request)?;
    }
    let core = app.core();
    core.settings
        .set(matter::SETTINGS_KEY, &s)
        .map_err(bad_request)?;
    core.apply_matter_settings();
    Ok(Json(
        json!({ "enabled": s.enabled, "url": s.url, "normalized": url }),
    ))
}

#[derive(Deserialize)]
pub struct CommissionInput {
    code: String,
}

/// Appairage par code (« MT:… » ou les 11 chiffres), pour un appareil déjà sur le réseau :
/// par exemple partagé depuis Apple Maison, Google Home ou Home Assistant.
pub async fn commission(
    State(app): State<AppState>,
    Json(input): Json<CommissionInput>,
) -> ApiResult<impl IntoResponse> {
    let url = matter_url(&app).ok_or_else(|| bad_request("serveur Matter non configuré"))?;
    let code: String = input
        .code
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    if code.is_empty() {
        return Err(bad_request("code d'appairage vide"));
    }
    let node = matter::request(
        &url,
        "commission_with_code",
        json!({ "code": code, "network_only": true }),
        Duration::from_secs(180),
    )
    .await
    .map_err(|e| bad_request(format!("appairage impossible : {e}")))?;
    Ok(Json(
        json!({ "node": matter::summarize(std::slice::from_ref(&node)) }),
    ))
}

#[derive(Deserialize)]
pub struct RemoveInput {
    node_id: u64,
}

pub async fn remove_node(
    State(app): State<AppState>,
    Json(input): Json<RemoveInput>,
) -> ApiResult<impl IntoResponse> {
    let url = matter_url(&app).ok_or_else(|| bad_request("serveur Matter non configuré"))?;
    matter::request(
        &url,
        "remove_node",
        json!({ "node_id": input.node_id }),
        Duration::from_secs(60),
    )
    .await
    .map_err(bad_request)?;
    Ok(Json(json!({ "removed": input.node_id })))
}

#[derive(serde::Deserialize)]
pub struct ProfileInput {
    /// Utiliser la fiche tuya-local de cet appareil (vrai) ou s'en passer (faux).
    #[serde(rename = "use")]
    on: bool,
}

/// Utiliser (et rechercher tout de suite) la fiche tuya-local d'un appareil, ou s'en passer.
pub async fn tuya_profile(
    State(app): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<ProfileInput>,
) -> ApiResult<impl IntoResponse> {
    let core = app.core();
    core.edit_tuya(|s| {
        let d = s
            .devices
            .iter_mut()
            .find(|d| d.id == id)
            .ok_or_else(|| format!("appareil Tuya inconnu : {id}"))?;
        if input.on {
            d.profile = None;
        } else {
            d.profile = Some("off".into());
            d.profile_mapping.clear();
        }
        Ok(())
    })
    .map_err(bad_request)?;
    if input.on {
        core.resolve_tuya_profiles(Some(&id)).await;
    }
    core.apply_tuya_settings();
    let s: tuya::TuyaSettings = core.settings.get(tuya::SETTINGS_KEY).unwrap_or_default();
    let d = s.devices.iter().find(|d| d.id == id);
    Ok(Json(serde_json::json!({
        "profile": d.and_then(|d| d.profile.clone()),
        "product_id": d.and_then(|d| d.product_id.clone()),
    })))
}

/// Le diagnostic d'un appareil Tuya, à copier : points de données, valeurs, derniers échanges.
pub async fn tuya_diagnostic(
    State(app): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let core = app.core();
    let s: tuya::TuyaSettings = core.settings.get(tuya::SETTINGS_KEY).unwrap_or_default();
    let d = s
        .devices
        .iter()
        .find(|d| d.id == id)
        .ok_or_else(|| bad_request(format!("appareil Tuya inconnu : {id}")))?;
    let values = crate::devices::lock(&core.controls)
        .get(&format!("tuya:{id}"))
        .map(|c| c.values.clone())
        .unwrap_or_default();
    let version = core
        .tuya_seen
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .map(|a| a.version.clone());
    let text = tuya::diagnostic(d, version.as_deref(), &values);
    Ok(Json(json!({ "text": text })))
}
