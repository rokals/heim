//! Le langage entre Heim et ses plugins (API v1, et v2 pour la météo).
//!
//! Un plugin qui annonce `"api": 1` dans son manifeste parle à Heim par son entrée et sa sortie
//! standard : une ligne, un message JSON. La sortie d'erreur est son journal. Le détail des
//! messages est dans le dépôt des plugins (`docs/PLUGINS.md`), avec un kit Rust.
//!
//! Un plugin ne touche qu'à ce qui est à lui : ses entités, ses appareils, ses données. Heim
//! refuse le reste, quoi que le plugin demande.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};

use crate::Core;
use crate::bus::{Event, IntegrationState};
use crate::devices::{self, DeviceControls};
use crate::model::{Attributes, Domain, EntityMeta};

/// La version du langage que ce Heim comprend.
/// 1 : appareils, pages, notifications. 2 : météo, et lieu de la maison.
pub const API: u32 = 2;
/// Une ligne plus longue vient d'un programme fou : on l'arrête.
const MAX_LINE: usize = 4 * 1024 * 1024;
/// Ce qu'un plugin peut garder dans la base.
pub const MAX_DATA: usize = 2 * 1024 * 1024;
const MAX_ENTITIES: usize = 2000;
const MAX_DEVICES: usize = 1000;
/// Un plugin qui ne lit plus ce qu'on lui envoie est bloqué : on le relance.
const QUEUE: usize = 1024;

/// Une question à un plugin, et où rendre sa réponse.
pub struct Ask {
    pub body: Value,
    pub reply: oneshot::Sender<Result<Value, String>>,
}

/// Où sont les données d'un plugin dans les réglages.
pub fn data_key(id: &str) -> String {
    format!("plugin.{id}")
}

/// Ses entités mises de côté (plugin désinstallé, appareils gardés).
pub fn parked_key(id: &str) -> String {
    format!("plugin.{id}.parked")
}

/// Ce que le plugin dit de lui-même.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Said {
    pub ready: bool,
    pub status: Option<String>,
    pub detail: Option<String>,
}

/// Un ordre pour un appareil du plugin.
pub fn order((entity_id, target): (crate::model::EntityId, crate::model::Target)) -> Value {
    json!({ "type": "command", "entity_id": entity_id, "target": target })
}

pub struct Session<'a> {
    core: &'a Core,
    id: &'a str,
    /// Le nom du plugin, pour les notifications.
    name: String,
    /// Ce que son manifeste annonce, et ce qu'il demande.
    provides: Vec<String>,
    permissions: Vec<String>,
    owned: HashSet<String>,
    pending: HashMap<u64, oneshot::Sender<Result<Value, String>>>,
    next: u64,
    pub said: Said,
}

impl<'a> Session<'a> {
    pub async fn new(
        core: &'a Core,
        id: &'a str,
        name: String,
        manifest: Option<&crate::plugins::Manifest>,
    ) -> Self {
        let owned = core
            .registry
            .snapshot()
            .await
            .into_iter()
            .filter(|e| e.meta.integration == id)
            .map(|e| e.meta.entity_id)
            .collect();
        Session {
            core,
            id,
            name,
            provides: manifest.map(|m| m.provides.clone()).unwrap_or_default(),
            permissions: manifest.map(|m| m.permissions.clone()).unwrap_or_default(),
            owned,
            pending: HashMap::new(),
            next: 0,
            said: Said::default(),
        }
    }

    /// Où est la maison : seulement pour un plugin qui l'a demandé (et montré avant d'installer).
    fn location(&self) -> Value {
        if !self.permissions.iter().any(|p| p == "location") {
            return Value::Null;
        }
        self.core
            .settings
            .get_raw(crate::settings::LOCATION)
            .unwrap_or_default()
    }

    pub fn hello(&self, settings: &Value, dir: &std::path::Path) -> Value {
        json!({
            "type": "hello",
            "api": API,
            "heim": env!("CARGO_PKG_VERSION"),
            "lang": crate::i18n::house_lang(),
            "settings": settings,
            "data": self.core.settings.get_raw(&data_key(self.id)),
            "dir": dir,
            "location": self.location(),
        })
    }

    /// Une question de l'interface, mise en forme pour le plugin.
    pub fn ask(&mut self, a: Ask) -> Value {
        // Les questions dont plus personne n'attend la réponse (délai dépassé).
        self.pending.retain(|_, tx| !tx.is_closed());
        self.next += 1;
        self.pending.insert(self.next, a.reply);
        let mut body = a.body;
        body["type"] = json!("request");
        body["id"] = json!(self.next);
        body
    }

    /// Ce qui, sur le bus, concerne ce plugin.
    pub fn from_bus(&self, ev: Event) -> Option<Value> {
        match ev {
            Event::CommandRequested {
                integration,
                entity_id,
                target,
                ..
            } if integration == self.id => Some(order((entity_id, target))),
            Event::DeviceSet {
                integration,
                device_id,
                values,
            } if integration == self.id => {
                Some(json!({ "type": "device_set", "device_id": device_id, "values": values }))
            }
            Event::SettingsChanged { key } if key == crate::api_boards::APPEARANCE_KEY => {
                Some(json!({ "type": "lang", "lang": crate::i18n::house_lang() }))
            }
            Event::SettingsChanged { key }
                if key == crate::settings::LOCATION
                    && self.permissions.iter().any(|p| p == "location") =>
            {
                Some(json!({ "type": "location", "location": self.location() }))
            }
            _ => None,
        }
    }

    /// Un message du plugin. `Err` : à écrire dans son journal.
    pub async fn on_message(&mut self, mut v: Value) -> Result<(), String> {
        let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        let need = |v: &Value, k: &str| text(v, k).ok_or_else(|| format!("« {k} » manque"));
        let kind = need(&v, "type")?;
        match kind.as_str() {
            "ready" => {
                self.said.ready = true;
                self.publish_status();
            }
            "entity" => self.entity(v["entity"].take()).await?,
            "state" => {
                let id = self.own(&v)?;
                let attrs = attributes(&mut v);
                let available = v["available"].as_bool().unwrap_or(true);
                self.core
                    .registry
                    .report(id, v["value"].take(), attrs, available)
                    .await;
            }
            "seen" => {
                let id = self.own(&v)?;
                self.core.registry.seen(id, attributes(&mut v)).await;
            }
            "available" => {
                let id = self.own(&v)?;
                let on = v["available"].as_bool().unwrap_or(false);
                self.core.registry.set_available(id, on).await;
            }
            "remove_entity" => {
                let id = self.own(&v)?;
                self.owned.remove(&id);
                self.core.registry.remove(&id).await;
            }
            "retain_entities" => {
                let keep: HashSet<String> =
                    serde_json::from_value(v["entity_ids"].take()).map_err(|e| e.to_string())?;
                let gone: Vec<String> = self.owned.difference(&keep).cloned().collect();
                for id in gone {
                    self.owned.remove(&id);
                    self.core.registry.remove(&id).await;
                }
            }
            "device" => self.device(v["device"].take())?,
            "values" => {
                let id = need(&v, "device_id")?;
                let values = v["values"].as_object().cloned().unwrap_or_default();
                if let Some(d) = devices::lock(&self.core.controls)
                    .get_mut(&id)
                    .filter(|d| d.integration == self.id)
                {
                    d.values.extend(values);
                }
            }
            "remove_device" => {
                let id = need(&v, "device_id")?;
                let mut all = devices::lock(&self.core.controls);
                if all.get(&id).is_some_and(|d| d.integration == self.id) {
                    all.remove(&id);
                }
            }
            "event" => {
                let device_id = need(&v, "device_id")?;
                self.core.bus.publish(Event::DeviceEvent {
                    integration: self.id.into(),
                    name: text(&v, "name").unwrap_or_else(|| device_id.clone()),
                    device_id,
                    event: need(&v, "event")?,
                });
            }
            "status" => {
                self.said.status = Some(need(&v, "status")?);
                self.said.detail = text(&v, "detail");
                self.publish_status();
            }
            "save" => {
                let data = v["data"].take();
                self.core.settings.set_raw(&data_key(self.id), data)?;
            }
            "weather" => self.core.weather.receive(self.id, &self.provides, &mut v)?,
            "page_changed" => self.core.settings.touch(&data_key(self.id)),
            "notify" => self.notify(&v["note"])?,
            "resolve" => {
                let key = format!("{}.{}", self.id, need(&v, "key")?);
                self.core.center.resolve(&key, text(&v, "message"));
            }
            "reply" => {
                let tx = v["id"].as_u64().and_then(|id| self.pending.remove(&id));
                if let Some(tx) = tx {
                    let _ = tx.send(match text(&v, "error") {
                        Some(e) => Err(e),
                        None => Ok(v["ok"].take()),
                    });
                }
            }
            // Un plugin plus récent que nous : ce qu'on ne connaît pas ne gêne pas le reste.
            other => {
                return Err(format!(
                    "message inconnu de cette version de Heim : {other}"
                ));
            }
        }
        Ok(())
    }

    /// L'entité dont parle ce message, si elle est bien à ce plugin.
    fn own(&self, v: &Value) -> Result<String, String> {
        let id = v
            .get("entity_id")
            .and_then(Value::as_str)
            .ok_or("« entity_id » manque")?;
        if !self.owned.contains(id) {
            return Err(format!("{id} : entité inconnue de ce plugin"));
        }
        Ok(id.to_string())
    }

    async fn entity(&mut self, mut raw: Value) -> Result<(), String> {
        let o = raw.as_object_mut().ok_or("« entity » manque")?;
        // Ces choix-là sont ceux de Heim et de l'utilisateur.
        for k in ["plan", "user_edited", "hidden"] {
            o.remove(k);
        }
        o.insert("integration".into(), json!(self.id));
        let meta: EntityMeta =
            serde_json::from_value(raw).map_err(|e| format!("entité illisible : {e}"))?;
        let id = meta.entity_id.clone();
        let allowed = matches!(
            meta.domain,
            Domain::Light | Domain::Switch | Domain::Sensor | Domain::BinarySensor | Domain::Siren
        );
        if !allowed || !valid_entity_id(&id, meta.domain) {
            return Err(format!("{id} : identifiant d'entité invalide"));
        }
        if !self.owned.contains(&id) {
            if self.owned.len() >= MAX_ENTITIES {
                return Err("trop d'entités".into());
            }
            if let Some(e) = self.core.registry.get(&id).await
                && e.meta.integration != self.id
            {
                return Err(format!(
                    "{id} : ce nom est déjà pris par {}",
                    e.meta.integration
                ));
            }
            self.owned.insert(id);
        }
        self.core.registry.upsert(meta).await;
        Ok(())
    }

    fn device(&self, raw: Value) -> Result<(), String> {
        #[derive(serde::Deserialize)]
        struct Device {
            device_id: String,
            #[serde(default)]
            name: String,
            #[serde(default)]
            controls: Vec<Value>,
            #[serde(default)]
            values: Map<String, Value>,
            #[serde(default)]
            info: Map<String, Value>,
            #[serde(default)]
            events: Vec<String>,
            #[serde(default)]
            page: bool,
        }
        let d: Device =
            serde_json::from_value(raw).map_err(|e| format!("appareil illisible : {e}"))?;
        let mut all = devices::lock(&self.core.controls);
        match all.get(&d.device_id) {
            Some(old) if old.integration != self.id => {
                return Err(format!(
                    "{} : cet appareil est à {}",
                    d.device_id, old.integration
                ));
            }
            None if all.values().filter(|x| x.integration == self.id).count() >= MAX_DEVICES => {
                return Err("trop d'appareils".into());
            }
            _ => {}
        }
        all.insert(
            d.device_id.clone(),
            DeviceControls {
                integration: self.id.into(),
                device_id: d.device_id,
                name: d.name,
                controls: d.controls,
                values: d.values,
                info: d.info,
                events: d.events,
                page: d.page,
            },
        );
        Ok(())
    }

    /// Prévient les administrateurs (cloche de Heim et téléphones).
    fn notify(&self, note: &Value) -> Result<(), String> {
        let message = note["message"].as_str().ok_or("« message » manque")?;
        let page = format!("#reglages/integrations/plugin:{}", self.id);
        let open = match note["open"].as_str() {
            Some("devices") => "#appareils".to_string(),
            Some(o) if o.starts_with("device:") => format!("#appareils/{}", &o[7..]),
            _ => page,
        };
        let key = note["key"].as_str().filter(|k| !k.is_empty());
        let to = self.core.admins();
        let _ = self.core.notify.send(crate::notify::NotifyRequest {
            title: Some(self.name.clone()),
            message: message.chars().take(500).collect(),
            level: if note["level"] == "important" {
                crate::notify::Level::Important
            } else {
                crate::notify::Level::Info
            },
            to,
            action: Some(json!({ "open": open })),
            open: Some(open),
            kind: Some(crate::center::Kind::Device),
            key: key.map(|k| format!("{}.{k}", self.id)),
            admin: true,
            ..Default::default()
        });
        Ok(())
    }

    fn publish_status(&self) {
        let state = match self.said.status.as_deref() {
            Some("starting") => IntegrationState::Starting,
            Some("disconnected") => IntegrationState::Disconnected,
            Some("failed") => IntegrationState::Failed,
            // Rien à joindre encore : ce n'est pas une panne.
            Some("setup") => IntegrationState::Stopped,
            _ => IntegrationState::Connected,
        };
        self.core
            .bus
            .integration_status(self.id, state, self.said.detail.clone());
    }
}

fn attributes(v: &mut Value) -> Attributes {
    match v.get_mut("attributes").map(Value::take) {
        Some(Value::Object(o)) => o,
        _ => Attributes::new(),
    }
}

fn valid_entity_id(id: &str, domain: Domain) -> bool {
    id.strip_prefix(domain.prefix())
        .and_then(|r| r.strip_prefix('.'))
        .is_some_and(|r| {
            (1..=120).contains(&r.len())
                && r.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
}

/// Une ligne, sans jamais garder plus de `MAX_LINE` en mémoire. `None` : fin.
pub async fn read_line(
    r: &mut (impl AsyncBufRead + Unpin),
    buf: &mut Vec<u8>,
) -> Result<Option<String>, String> {
    loop {
        let chunk = r.fill_buf().await.map_err(|e| e.to_string())?;
        if chunk.is_empty() {
            return Ok(None);
        }
        let end = chunk.iter().position(|b| *b == b'\n');
        buf.extend_from_slice(&chunk[..end.unwrap_or(chunk.len())]);
        let used = end.map_or(chunk.len(), |e| e + 1);
        r.consume(used);
        if end.is_some() {
            let line = String::from_utf8_lossy(buf).into_owned();
            buf.clear();
            return Ok(Some(line));
        }
        if buf.len() > MAX_LINE {
            return Err("message trop long".into());
        }
    }
}

/// Écrit au plugin sans jamais faire attendre Heim : la file pleine, le plugin est bloqué.
pub struct Mouth(mpsc::Sender<Value>, tokio::task::JoinHandle<()>);

impl Mouth {
    pub fn new(mut stdin: tokio::process::ChildStdin) -> Self {
        let (tx, mut rx) = mpsc::channel::<Value>(QUEUE);
        let task = tokio::spawn(async move {
            while let Some(v) = rx.recv().await {
                let line = format!("{v}\n");
                if stdin.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
                let _ = stdin.flush().await;
            }
        });
        Mouth(tx, task)
    }

    pub fn say(&self, v: Value) -> Result<(), String> {
        self.0
            .try_send(v)
            .map_err(|_| "le plugin ne lit plus ce que Heim lui envoie".into())
    }
}

impl Drop for Mouth {
    fn drop(&mut self) {
        self.1.abort();
    }
}

/// Pose une question à un plugin et attend sa réponse.
pub async fn request(
    core: &Core,
    id: &str,
    body: Value,
    timeout: Duration,
) -> Result<Value, String> {
    let tx = core
        .plugins
        .asker(id)
        .ok_or("ce plugin ne tourne pas : allumez-le d'abord")?;
    let (reply, rx) = oneshot::channel();
    tx.send(Ask { body, reply })
        .await
        .map_err(|_| "ce plugin ne tourne pas : allumez-le d'abord")?;
    match tokio::time::timeout(timeout, rx).await {
        Ok(Ok(r)) => r,
        Ok(Err(_)) => Err("le plugin s'est arrêté avant de répondre".into()),
        Err(_) => Err("le plugin ne répond pas".into()),
    }
}

/// Les textes à montrer en QR code : c'est Heim qui dessine, le plugin n'envoie que du texte.
pub fn draw_qr(page: &mut Value) {
    let Some(blocks) = page.get_mut("blocks").and_then(Value::as_array_mut) else {
        return;
    };
    for b in blocks {
        if b["kind"] == "qr" {
            let svg = b["text"]
                .as_str()
                .and_then(|t| qrcode::QrCode::new(t.as_bytes()).ok())
                .map(|c| {
                    c.render::<qrcode::render::svg::Color>()
                        .min_dimensions(240, 240)
                        .quiet_zone(true)
                        .build()
                });
            b["svg"] = json!(svg);
        }
        draw_qr(b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_ids_are_checked() {
        assert!(valid_entity_id("light.salon_2", Domain::Light));
        assert!(!valid_entity_id("switch.salon", Domain::Light));
        assert!(!valid_entity_id("light.", Domain::Light));
        assert!(!valid_entity_id("light.Salon é", Domain::Light));
    }

    #[tokio::test]
    async fn lines_are_cut_and_bounded() {
        let mut r = tokio::io::BufReader::with_capacity(4, &b"{\"a\":1}\n{\"b\":2}\nreste"[..]);
        let mut buf = Vec::new();
        assert_eq!(
            read_line(&mut r, &mut buf).await.unwrap().unwrap(),
            "{\"a\":1}"
        );
        assert_eq!(
            read_line(&mut r, &mut buf).await.unwrap().unwrap(),
            "{\"b\":2}"
        );
        assert!(read_line(&mut r, &mut buf).await.unwrap().is_none());
        let big = vec![b'x'; MAX_LINE + 10];
        let mut r = tokio::io::BufReader::new(&big[..]);
        assert!(read_line(&mut r, &mut Vec::new()).await.is_err());
    }

    #[test]
    fn qr_codes_are_drawn_here() {
        let mut p = json!({"blocks": [{"kind": "details", "blocks": [{"kind": "qr", "text": "salut", "svg": "<script>"}]}]});
        draw_qr(&mut p);
        let svg = p["blocks"][0]["blocks"][0]["svg"].as_str().unwrap();
        assert!(svg.contains("<svg") && !svg.contains("script"));
    }
}
