//! Le compte Smart Life relié à Heim : la session gardée, la synchronisation des appareils et
//! l'écoute des nouveaux.
//!
//! Le QR code n'est scanné qu'une fois. Ensuite, Heim renouvelle lui-même sa session et relit
//! la liste des appareils (avec leurs clés locales) :
//! - quand Tuya annonce par MQTT un appareil ajouté ou renommé ;
//! - au démarrage, puis toutes les 6 h ;
//! - quand un appareil inconnu s'annonce sur le réseau, ou qu'une clé locale est refusée.
//!
//! Le pilotage des appareils reste entièrement local : rien de ce qui est ici n'est nécessaire
//! pour allumer une lampe.
//!
//! La session est dans son propre fichier (`tuya-session.json`, lisible par Heim seul), hors de
//! la base : elle n'est donc ni dans les réglages, ni dans les sauvegardes.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{RwLock, watch};
use tokio::time::Instant;

use super::tuya::{self, TuyaSettings};
use super::tuya_cloud::{Cloud, CloudError, Token, mapping_of, tinytuya_entry};
use crate::Core;

const FILE: &str = "tuya-session.json";
/// Le jeton est renouvelé quand il lui reste moins que ça.
const MARGIN_MS: i64 = 60_000;
const SYNC_EVERY: Duration = Duration::from_secs(6 * 3600);
/// Synchro déclenchée par le réseau local (appareil inconnu, clé refusée) : pas plus souvent.
const LOCAL_EVERY: Duration = Duration::from_secs(300);
/// Un appareil que le compte ne connaît pas (celui du voisin…) n'est pas cherché sans fin.
const LOCAL_TRIES: u8 = 3;
const NOTE_KEY: &str = "tuya.account";
const SETTINGS_PAGE: &str = "#reglages/integrations/tuya";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Aucun compte relié.
    None,
    Connected,
    /// Tuya refuse la session : il faut scanner à nouveau un QR code.
    Reconnect,
}

#[derive(Clone, Serialize, Deserialize)]
struct Session {
    token: Token,
    #[serde(default)]
    refused: bool,
}

#[derive(Default)]
struct Status {
    last_sync: Option<DateTime<Utc>>,
    last_error: Option<String>,
    /// Tuya nous prévient en direct (MQTT connecté).
    live: bool,
    homes: Vec<String>,
}

/// Ce qu'une synchro a trouvé.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub total: usize,
    /// Sous-appareils de passerelle, appareils sans clé locale.
    pub skipped: Vec<String>,
    /// (identifiant, nom) de chaque nouvel appareil.
    pub added: Vec<(String, String)>,
    pub updated: usize,
    /// Retirés de Heim par l'utilisateur : on ne les remet pas.
    pub hidden: usize,
    /// Tous les identifiants du compte.
    pub ids: HashSet<String>,
}

/// Que faire des appareils que l'utilisateur a retirés de Heim ?
#[derive(Debug, Clone, PartialEq)]
pub enum Restore {
    None,
    One(String),
    All,
}

pub struct Account {
    path: PathBuf,
    cloud: Cloud,
    /// Une requête tient le verrou en lecture, un renouvellement en écriture : jamais deux
    /// renouvellements à la fois, ni une requête chiffrée avec un jeton qui vient de changer.
    session: RwLock<Option<Session>>,
    phase: watch::Sender<Phase>,
    status: std::sync::Mutex<Status>,
    /// Une synchro à la fois ; quand la dernière a commencé, et ce qu'elle a donné.
    last: tokio::sync::Mutex<Option<(Instant, Report)>>,
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

/// Écriture à l'abri d'une coupure de courant : le `refresh_token` perdu, tout serait à refaire.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

impl Account {
    pub fn open(data_dir: &Path) -> Arc<Self> {
        Self::with_cloud(data_dir, Cloud::default())
    }

    fn with_cloud(data_dir: &Path, cloud: Cloud) -> Arc<Self> {
        let path = data_dir.join(FILE);
        let session = std::fs::read(&path).ok().and_then(|b| {
            serde_json::from_slice::<Session>(&b)
                .map_err(|_| tracing::warn!("tuya : session Smart Life illisible, ignorée"))
                .ok()
        });
        let phase = match &session {
            None => Phase::None,
            Some(s) if s.refused => Phase::Reconnect,
            Some(_) => Phase::Connected,
        };
        Arc::new(Self {
            path,
            cloud,
            session: RwLock::new(session),
            phase: watch::channel(phase).0,
            status: Default::default(),
            last: Default::default(),
        })
    }

    fn status(&self) -> std::sync::MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn phase(&self) -> Phase {
        *self.phase.borrow()
    }

    /// L'état pour l'interface. Jamais de jeton ici.
    pub fn public(&self) -> Value {
        let s = self.status();
        json!({
            "available": cfg!(feature = "webhook"),
            "state": match self.phase() {
                Phase::None => "none",
                Phase::Connected => "connected",
                Phase::Reconnect => "reconnect",
            },
            "live": s.live,
            "last_sync": s.last_sync,
            "last_error": s.last_error,
        })
    }

    /// Le code utilisateur de la session (sans attendre un renouvellement en cours).
    pub fn user_code(&self) -> Option<String> {
        let s = self.session.try_read().ok()?;
        let code = s.as_ref()?.token.user_code.clone();
        Some(code).filter(|c| !c.is_empty())
    }

    fn save(&self, s: &Session) {
        let bytes = serde_json::to_vec(s).unwrap_or_default();
        if let Err(e) = write_private(&self.path, &bytes) {
            tracing::error!("tuya : session Smart Life non enregistrée : {e}");
        }
    }

    /// Une session toute neuve (QR code validé).
    pub async fn install(&self, token: Token) {
        let s = Session {
            token,
            refused: false,
        };
        let mut slot = self.session.write().await;
        self.save(&s);
        *slot = Some(s);
        *self.status() = Status::default();
        self.phase.send_replace(Phase::Connected);
    }

    /// Oublie la session, après avoir demandé à Tuya de la révoquer. Vrai si Tuya l'a fait.
    pub async fn disconnect(&self) -> bool {
        let terminal = {
            let s = self.session.read().await;
            s.as_ref()
                .filter(|s| !s.refused)
                .and_then(|s| Some((s.token.clone(), s.token.terminal_id.clone()?)))
        };
        let mut revoked = false;
        if let Some((t, id)) = terminal {
            let body = json!({ "accessToken": t.access_token, "terminalId": id });
            let path = "/v1.0/m/token/terminal/expire";
            let call = self.cloud.call(&t, "POST", path, None, Some(body));
            match tokio::time::timeout(Duration::from_secs(10), call).await {
                Ok(Ok(_)) => revoked = true,
                Ok(Err(e)) => tracing::warn!("tuya : session Smart Life non révoquée : {e}"),
                Err(_) => tracing::warn!("tuya : session Smart Life non révoquée : délai dépassé"),
            }
        }
        let mut slot = self.session.write().await;
        *slot = None;
        let _ = std::fs::remove_file(&self.path);
        *self.status() = Status::default();
        self.phase.send_replace(Phase::None);
        revoked
    }

    /// Renouvelle le jeton s'il arrive à sa fin.
    pub async fn ensure_fresh(self: &Arc<Self>) -> Result<(), CloudError> {
        let access = {
            let s = self.session.read().await;
            let s = usable(&s)?;
            if s.token.expires_at - MARGIN_MS > now_ms() {
                return Ok(());
            }
            s.token.access_token.clone()
        };
        self.renew(access).await
    }

    /// Renouvelle le jeton `access`, sauf si quelqu'un l'a déjà fait entre-temps. Dans sa propre
    /// tâche : une page fermée au mauvais moment ne doit pas perdre le nouveau `refresh_token`.
    async fn renew(self: &Arc<Self>, access: String) -> Result<(), CloudError> {
        let me = self.clone();
        tokio::spawn(async move {
            let mut slot = me.session.write().await;
            let old = usable(&slot)?.token.clone();
            if old.access_token != access {
                return Ok(());
            }
            match me.cloud.renew(&old).await {
                Ok(token) => {
                    let s = Session {
                        token,
                        refused: false,
                    };
                    me.save(&s);
                    *slot = Some(s);
                    tracing::info!("tuya : session Smart Life renouvelée");
                    Ok(())
                }
                Err(e) if e.is_auth() => {
                    tracing::warn!("tuya : session Smart Life refusée : {e}");
                    let s = Session {
                        token: old,
                        refused: true,
                    };
                    me.save(&s);
                    *slot = Some(s);
                    {
                        let mut st = me.status();
                        st.last_error = Some(e.to_string());
                        st.live = false;
                    }
                    me.phase.send_replace(Phase::Reconnect);
                    Err(e)
                }
                // Réseau coupé, Tuya en panne : la session reste, on réessaiera.
                Err(e) => Err(e),
            }
        })
        .await
        .unwrap_or_else(|e| Err(CloudError::Net(e.to_string())))
    }

    async fn call(
        self: &Arc<Self>,
        method: &'static str,
        path: &str,
        query: Option<Value>,
        body: Option<Value>,
    ) -> Result<Value, CloudError> {
        let mut again = true;
        loop {
            self.ensure_fresh().await?;
            let (access, r) = {
                let s = self.session.read().await;
                let t = &usable(&s)?.token;
                let r = self
                    .cloud
                    .call(t, method, path, query.clone(), body.clone())
                    .await;
                (t.access_token.clone(), r)
            };
            match r {
                // Jeton refusé avant l'heure : on le renouvelle, une fois.
                Err(e) if e.is_auth() && again => {
                    again = false;
                    self.renew(access).await?;
                }
                r => return r.map(|(v, _)| v),
            }
        }
    }

    /// Les maisons du compte.
    async fn homes(self: &Arc<Self>) -> Result<Vec<String>, CloudError> {
        let v = self
            .call("GET", "/v1.0/m/life/users/homes", None, None)
            .await?;
        let homes: Vec<String> = v
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|h| h.get("ownerId"))
            .map(|v| v.as_str().map(str::to_string).unwrap_or(v.to_string()))
            .collect();
        self.status().homes = homes.clone();
        Ok(homes)
    }

    /// Tous les appareils du compte, au format tinytuya. `known` : ceux dont on a déjà les
    /// points de données (une requête de moins pour chacun).
    async fn devices(self: &Arc<Self>, known: &HashSet<String>) -> Result<Vec<Value>, CloudError> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for home in self.homes().await? {
            let list = self
                .call(
                    "GET",
                    "/v1.0/m/life/ha/home/devices",
                    Some(json!({ "homeId": home })),
                    None,
                )
                .await?;
            for d in list.as_array().into_iter().flatten() {
                let Some(id) = d.get("id").and_then(Value::as_str) else {
                    continue;
                };
                if !seen.insert(id.to_string()) {
                    continue;
                }
                let status = if known.contains(id) {
                    Value::Null
                } else {
                    let path = format!("/v1.0/m/life/devices/{id}/status");
                    self.call("GET", &path, None, None)
                        .await
                        .unwrap_or_default()
                };
                out.push(tinytuya_entry(d, mapping_of(&status)));
            }
        }
        Ok(out)
    }
}

fn usable(s: &Option<Session>) -> Result<&Session, CloudError> {
    match s {
        Some(s) if !s.refused => Ok(s),
        Some(_) => Err(CloudError::NoSession(
            "le compte Smart Life est à reconnecter",
        )),
        None => Err(CloudError::NoSession("aucun compte Smart Life relié")),
    }
}

/// Relit les appareils du compte et les range dans Heim : la même chose après le QR code, sur
/// un message de Tuya, ou à la synchro périodique. `enable` : allume aussi l'intégration.
pub async fn sync(core: &Core, restore: Restore, enable: bool) -> Result<Report, CloudError> {
    let account = &core.tuya_account;
    let asked = Instant::now();
    let mut last = account.last.lock().await;
    // Une synchro partie après notre demande a déjà vu ce qu'on cherche.
    if let Some((started, report)) = last.as_ref()
        && *started > asked
        && !enable
        && restore != Restore::All
    {
        let id_done = match &restore {
            Restore::One(id) => !report.ids.contains(id) || !hidden(core).contains(id),
            _ => true,
        };
        if id_done {
            // Les ajouts ont déjà été annoncés par celui qui l'a lancée.
            return Ok(Report {
                added: Vec::new(),
                ..report.clone()
            });
        }
    }
    let started = Instant::now();
    let known: HashSet<String> = tuya_settings(core)
        .devices
        .iter()
        .filter(|d| !d.mapping.is_empty())
        .map(|d| d.id.clone())
        .collect();
    let list = match account.devices(&known).await {
        Ok(l) => l,
        Err(e) => {
            if !matches!(e, CloudError::NoSession(_)) {
                account.status().last_error = Some(e.to_string());
            }
            return Err(e);
        }
    };
    // Compte déconnecté pendant la lecture : on ne touche plus à rien.
    if account.phase() != Phase::Connected {
        return Err(CloudError::NoSession("aucun compte Smart Life relié"));
    }
    let ids: HashSet<String> = list
        .iter()
        .filter_map(|d| d.get("id")?.as_str().map(str::to_string))
        .collect();
    let total = list.len();
    let names: Vec<(String, String)> = list
        .iter()
        .filter_map(|d| {
            let id = d.get("id")?.as_str()?.to_string();
            let name = d.get("name").and_then(Value::as_str).unwrap_or(&id);
            Some((id.clone(), name.to_string()))
        })
        .collect();
    let devices = tuya::import_tinytuya(&Value::Array(list).to_string()).unwrap_or_default();
    let skipped = names
        .into_iter()
        .filter(|(id, _)| !devices.iter().any(|d| d.id == *id))
        .map(|(_, name)| name)
        .collect();
    let merged = core
        .merge_tuya(devices, true, &restore, enable)
        .map_err(CloudError::Net)?;
    // Retiré de Heim et plus dans le compte : rien à retenir. Réappairé, il sera un nouveau.
    let _ = core.edit_tuya(|s| {
        s.removed.retain(|r| ids.contains(&r.id));
        Ok(())
    });
    let report = Report {
        total,
        skipped,
        added: merged.added,
        updated: merged.updated,
        hidden: merged.hidden,
        ids,
    };
    {
        let mut s = account.status();
        s.last_sync = Some(Utc::now());
        s.last_error = None;
    }
    tracing::info!(
        "tuya : synchro Smart Life : {total} appareil(s), {} ajouté(s), {} mis à jour",
        report.added.len(),
        report.updated
    );
    *last = Some((started, report.clone()));
    Ok(report)
}

fn tuya_settings(core: &Core) -> TuyaSettings {
    core.settings.get(tuya::SETTINGS_KEY).unwrap_or_default()
}

fn hidden(core: &Core) -> HashSet<String> {
    tuya_settings(core)
        .removed
        .into_iter()
        .map(|r| r.id)
        .collect()
}

/// Une synchro que personne n'a demandée à l'écran : les nouveaux sont annoncés.
async fn auto_sync(core: &Core, restore: Restore) -> Result<Report, CloudError> {
    let r = sync(core, restore, false).await?;
    let new = &r.added;
    if let [(id, name)] = new.as_slice() {
        // Caméra, sonnette… : pas de fiche à ouvrir, la page de Tuya dit pourquoi.
        let usable = tuya_settings(core)
            .devices
            .iter()
            .any(|d| d.id == *id && !tuya::map_device(d).is_empty());
        let open = if usable {
            format!("#appareils/tuya:{id}")
        } else {
            SETTINGS_PAGE.to_string()
        };
        note(
            core,
            &format!("tuya.new.{id}"),
            format!("Nouvel appareil Tuya ajouté : {name}"),
            crate::notify::Level::Info,
            &open,
        )
        .await;
    } else if !new.is_empty() {
        let names: Vec<&str> = new.iter().map(|(_, n)| n.as_str()).collect();
        note(
            core,
            &format!("tuya.new.{}", new[0].0),
            format!("Nouveaux appareils Tuya ajoutés : {}", names.join(", ")),
            crate::notify::Level::Info,
            "#appareils",
        )
        .await;
    }
    Ok(r)
}

/// Prévient les admins (centre de notifications et téléphones).
async fn note(core: &Core, key: &str, message: String, level: crate::notify::Level, open: &str) {
    let admins: Vec<String> = core
        .accounts
        .list()
        .into_iter()
        .filter(|u| u.role == crate::accounts::Role::Admin)
        .map(|u| format!("person:{}", u.id))
        .collect();
    let _ = core.notify.send(crate::notify::NotifyRequest {
        title: Some("Tuya".into()),
        message,
        level,
        to: admins,
        action: Some(json!({ "open": open })),
        open: Some(open.into()),
        kind: Some(crate::center::Kind::Device),
        key: Some(key.into()),
        admin: true,
        ..Default::default()
    });
}

/// Les tâches de fond. Sans compte relié, elles dorment : ni requête, ni connexion.
pub fn spawn(core: Core) {
    if !cfg!(feature = "webhook") {
        return;
    }
    let c = core.clone();
    tokio::spawn(async move {
        let mut phase = c.tuya_account.phase.subscribe();
        let mut before = None;
        loop {
            let now = *phase.borrow_and_update();
            match now {
                Phase::Connected => {
                    c.center
                        .resolve(NOTE_KEY, Some("Compte Smart Life reconnecté.".into()));
                    tokio::select! {
                        _ = phase.changed() => {}
                        _ = keep(&c) => {}
                    }
                }
                Phase::Reconnect => {
                    // Au redémarrage, la note est déjà au centre : on ne prévient pas deux fois.
                    if before == Some(Phase::Connected) {
                        note(
                            &c,
                            NOTE_KEY,
                            "Le compte Smart Life est à reconnecter : scannez à nouveau le QR code. Les appareils déjà dans Heim marchent toujours.".into(),
                            crate::notify::Level::Important,
                            SETTINGS_PAGE,
                        )
                        .await;
                    }
                    let _ = phase.changed().await;
                }
                Phase::None => {
                    c.center.resolve(NOTE_KEY, None);
                    let _ = phase.changed().await;
                }
            }
            before = Some(now);
        }
    });
    #[cfg(feature = "webhook")]
    tokio::spawn(async move {
        let mut phase = core.tuya_account.phase.subscribe();
        loop {
            if *phase.borrow_and_update() == Phase::Connected {
                tokio::select! {
                    _ = phase.changed() => {}
                    _ = live::listen(&core) => {}
                }
                core.tuya_account.status().live = false;
            } else {
                let _ = phase.changed().await;
            }
        }
    });
}

/// Le délai avant un nouvel essai, qui double jusqu'à `max`.
struct Backoff(Duration, Duration);

impl Backoff {
    fn new(max: u64) -> Self {
        Self(Duration::from_secs(5), Duration::from_secs(max))
    }
    fn next(&mut self) -> Duration {
        let d = self.0;
        self.0 = (d * 2).min(self.1);
        d
    }
}

/// Garde la session en vie et relit le compte de temps en temps.
async fn keep(core: &Core) {
    // Le QR code vient d'être lu (la synchro est déjà en route), ou Heim démarre.
    tokio::time::sleep(Duration::from_secs(10)).await;
    let account = &core.tuya_account;
    let mut renew_wait = Backoff::new(900);
    let mut wait = Backoff::new(900);
    let mut next_sync = Instant::now();
    let mut last_local: Option<Instant> = None;
    let mut tries: HashMap<String, u8> = HashMap::new();
    loop {
        if let Err(e) = account.ensure_fresh().await {
            let d = renew_wait.next();
            tracing::warn!("tuya : session Smart Life : {e} — nouvel essai dans {d:?}");
            account.status().last_error = Some(e.to_string());
            tokio::time::sleep(d).await;
            continue;
        }
        renew_wait = Backoff::new(900);
        let s = tuya_settings(core);
        // Tuya éteint dans Heim : on garde la session en vie, sans rien lire.
        if s.enabled {
            let now = Instant::now();
            if now >= next_sync {
                match auto_sync(core, Restore::None).await {
                    Ok(_) => {
                        wait = Backoff::new(900);
                        next_sync = now + SYNC_EVERY;
                        tries.clear();
                    }
                    Err(e) => {
                        let d = wait.next();
                        tracing::warn!("tuya : synchro Smart Life : {e} — nouvel essai dans {d:?}");
                        next_sync = now + d;
                    }
                }
            } else if last_local.is_none_or(|t| now - t >= LOCAL_EVERY) {
                let seen: Vec<String> = core
                    .tuya_seen
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .keys()
                    .cloned()
                    .collect();
                let refused = std::mem::take(
                    &mut *core.tuya_refused.lock().unwrap_or_else(|e| e.into_inner()),
                );
                if local_reason(&s, &seen, &refused, &mut tries) {
                    last_local = Some(now);
                    if let Err(e) = auto_sync(core, Restore::None).await {
                        tracing::warn!("tuya : synchro Smart Life : {e}");
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}

/// Le réseau local donne-t-il une raison de relire le compte ? Un appareil inconnu qui
/// s'annonce, ou une clé refusée (appareil réappairé). Trois essais par appareil, pas plus.
fn local_reason(
    s: &TuyaSettings,
    seen: &[String],
    refused: &BTreeSet<String>,
    tries: &mut HashMap<String, u8>,
) -> bool {
    let mut go = false;
    let unknown = seen.iter().filter(|id| {
        !s.devices.iter().any(|d| d.id == **id) && !s.removed.iter().any(|r| r.id == **id)
    });
    for id in unknown.chain(refused) {
        let n = tries.entry(id.clone()).or_default();
        if *n < LOCAL_TRIES {
            *n += 1;
            go = true;
        }
    }
    go
}

/// Ce que Tuya annonce et qui nous intéresse.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(not(feature = "webhook"), allow(dead_code))]
enum News {
    Added(String),
    Renamed(String),
    Deleted(String),
}

#[cfg_attr(not(feature = "webhook"), allow(dead_code))]
fn parse_news(payload: &[u8]) -> Option<News> {
    let v: Value = serde_json::from_slice(payload).ok()?;
    let data = v.get("data")?;
    let id = data.pointer("/bizData/devId")?.as_str()?.to_string();
    match data.get("bizCode")?.as_str()? {
        "bindUser" => Some(News::Added(id)),
        "nameUpdate" => Some(News::Renamed(id)),
        "delete" => Some(News::Deleted(id)),
        _ => None,
    }
}

#[cfg_attr(not(feature = "webhook"), allow(dead_code))]
async fn on_news(core: Core, news: News) {
    match news {
        News::Added(id) => {
            // Tuya prévient un peu avant que l'appareil soit lisible.
            for wait in [2, 5, 15, 40] {
                tokio::time::sleep(Duration::from_secs(wait)).await;
                match auto_sync(&core, Restore::One(id.clone())).await {
                    Ok(r) if r.ids.contains(&id) => return,
                    Ok(_) => {}
                    Err(CloudError::NoSession(_)) => return,
                    Err(e) => tracing::warn!("tuya : nouvel appareil : {e}"),
                }
            }
        }
        News::Renamed(_) => {
            tokio::time::sleep(Duration::from_secs(2)).await;
            if let Err(e) = auto_sync(&core, Restore::None).await {
                tracing::warn!("tuya : appareil renommé : {e}");
            }
        }
        News::Deleted(id) => {
            let Some(d) = tuya_settings(&core)
                .devices
                .into_iter()
                .find(|d| d.id == id)
            else {
                return;
            };
            note(
                &core,
                &format!("tuya.deleted.{id}"),
                format!(
                    "« {} » a été retiré de Smart Life. Il reste dans Heim tant que vous ne l'en retirez pas.",
                    d.name
                ),
                crate::notify::Level::Info,
                SETTINGS_PAGE,
            )
            .await;
        }
    }
}

/// L'écoute de Tuya par MQTT : seulement le sujet de chaque maison (ajouts, noms, retraits). Les
/// états des appareils arrivent déjà par le réseau local.
#[cfg(feature = "webhook")]
mod live {
    use super::*;
    use bytes::BytesMut;
    use rumqttc::{Connect, ConnectReturnCode, Packet, QoS, Subscribe, SubscribeFilter};
    use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
    use tokio_rustls::rustls;

    const MAX_PACKET: usize = 256 * 1024;
    const PING: Duration = Duration::from_secs(45);

    pub struct Config {
        pub host: String,
        pub port: u16,
        pub tls: bool,
        pub client_id: String,
        pub username: String,
        pub password: String,
        pub expires: Duration,
        /// Le sujet d'une maison, avec `{ownerId}` à remplacer.
        pub topic: String,
    }

    pub fn parse_config(v: &Value) -> Option<Config> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        let url = s("url")?;
        let (scheme, rest) = url.split_once("://")?;
        let tls = match scheme {
            "ssl" | "tls" | "mqtts" => true,
            "tcp" | "mqtt" => false,
            _ => return None,
        };
        let rest = rest.trim_end_matches('/');
        let (host, port) = match rest.rsplit_once(':') {
            Some((h, p)) => (h, p.parse().ok()?),
            None => (rest, if tls { 8883 } else { 1883 }),
        };
        let expires = v
            .get("expireTime")
            .and_then(|e| e.as_u64().or_else(|| e.as_str()?.parse().ok()))
            .unwrap_or(7200);
        Some(Config {
            host: host.to_string(),
            port,
            tls,
            client_id: s("clientId").filter(|c| !c.is_empty())?,
            username: s("username").unwrap_or_default(),
            password: s("password").unwrap_or_default(),
            expires: Duration::from_secs(expires.clamp(180, 86_400) - 60),
            topic: v.pointer("/topic/ownerId/sub")?.as_str()?.to_string(),
        })
    }

    trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
    impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

    /// Un client MQTT réduit à ce qu'il faut ici : se connecter, s'abonner, recevoir.
    struct Link {
        stream: Box<dyn Stream>,
        buf: BytesMut,
    }

    impl Link {
        async fn open(c: &Config) -> Result<Self, String> {
            let tcp = tokio::net::TcpStream::connect((c.host.as_str(), c.port))
                .await
                .map_err(|e| e.to_string())?;
            let stream: Box<dyn Stream> = if c.tls {
                Box::new(tls(&c.host, tcp).await?)
            } else {
                Box::new(tcp)
            };
            let mut link = Link {
                stream,
                buf: BytesMut::with_capacity(4096),
            };
            let mut hello = Connect::new(&c.client_id);
            hello.keep_alive = 60;
            hello.set_login(&c.username, &c.password);
            link.send(&Packet::Connect(hello)).await?;
            match link.next().await? {
                Packet::ConnAck(a) if a.code == ConnectReturnCode::Success => Ok(link),
                Packet::ConnAck(a) => Err(format!("connexion refusée : {:?}", a.code)),
                _ => Err("réponse MQTT inattendue".into()),
            }
        }

        async fn send(&mut self, p: &Packet) -> Result<(), String> {
            let mut out = BytesMut::new();
            p.write(&mut out, MAX_PACKET).map_err(|e| e.to_string())?;
            self.stream
                .write_all(&out)
                .await
                .map_err(|e| e.to_string())?;
            self.stream.flush().await.map_err(|e| e.to_string())
        }

        /// Le paquet suivant. Peut être abandonné en route sans rien perdre (`select!`).
        async fn next(&mut self) -> Result<Packet, String> {
            loop {
                match Packet::read(&mut self.buf, MAX_PACKET) {
                    Ok(p) => return Ok(p),
                    Err(rumqttc::Error::InsufficientBytes(_)) => {}
                    Err(e) => return Err(e.to_string()),
                }
                let n = self.stream.read_buf(&mut self.buf).await;
                if n.map_err(|e| e.to_string())? == 0 {
                    return Err("connexion fermée par Tuya".into());
                }
            }
        }
    }

    /// Les mêmes autorités de certification que les requêtes HTTPS de Heim.
    async fn tls(host: &str, tcp: tokio::net::TcpStream) -> Result<impl Stream + use<>, String> {
        let roots = rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let c = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let name =
            rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
        tokio_rustls::TlsConnector::from(Arc::new(c))
            .connect(name, tcp)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn listen(core: &Core) {
        let mut wait = Backoff::new(300);
        let mut dropped = false;
        loop {
            if !tuya_settings(core).enabled {
                tokio::time::sleep(Duration::from_secs(10)).await;
                continue;
            }
            let started = Instant::now();
            let r = connection(core, dropped).await;
            core.tuya_account.status().live = false;
            match r {
                // Identifiants bientôt périmés, maison ajoutée : on en redemande tout de suite.
                Ok(()) => {
                    wait = Backoff::new(300);
                    dropped = false;
                }
                // Toujours avec des identifiants neufs : les anciens ne resservent pas.
                Err(e) => {
                    if started.elapsed() > Duration::from_secs(600) {
                        wait = Backoff::new(300);
                    }
                    let d = wait.next();
                    tracing::info!("tuya : annonces Smart Life coupées ({e}), reprise dans {d:?}");
                    dropped = true;
                    tokio::time::sleep(d).await;
                }
            }
        }
    }

    async fn connection(core: &Core, resync: bool) -> Result<(), String> {
        let account = &core.tuya_account;
        let homes = account.homes().await.map_err(|e| e.to_string())?;
        // Le préfixe du SDK officiel, qui sert à Tuya à reconnaître le type de client.
        let link = format!(
            "tuya-device-sharing-sdk-python.{}",
            super::super::tuya_cloud::uuid4()
        );
        let v = account
            .call(
                "POST",
                "/v1.0/m/life/ha/access/config",
                None,
                Some(json!({ "linkId": link })),
            )
            .await
            .map_err(|e| e.to_string())?;
        let c = parse_config(&v).ok_or("réponse Tuya illisible")?;
        if !c.tls && !cfg!(test) {
            // Les identifiants passeraient en clair : la synchro périodique suffira.
            return Err("Tuya propose une connexion non chiffrée".into());
        }
        let mut link = tokio::time::timeout(Duration::from_secs(20), Link::open(&c))
            .await
            .map_err(|_| "délai dépassé".to_string())??;
        let topics = homes.iter().map(|h| SubscribeFilter {
            path: c.topic.replace("{ownerId}", h),
            qos: QoS::AtMostOnce,
        });
        let mut sub = Subscribe::new_many(topics);
        sub.pkid = 1;
        if !homes.is_empty() {
            link.send(&Packet::Subscribe(sub)).await?;
        }
        tracing::info!("tuya : à l'écoute des nouveaux appareils Smart Life");
        account.status().live = true;
        if resync {
            // Un appareil a pu être ajouté pendant la coupure.
            let core = core.clone();
            tokio::spawn(async move {
                let _ = auto_sync(&core, Restore::None).await;
            });
        }
        let end = tokio::time::sleep(c.expires);
        tokio::pin!(end);
        let mut ping = tokio::time::interval_at(Instant::now() + PING, PING);
        let mut heard = Instant::now();
        loop {
            tokio::select! {
                p = link.next() => {
                    heard = Instant::now();
                    match p? {
                        Packet::Publish(p) => {
                            if let Some(n) = parse_news(&p.payload) {
                                tokio::spawn(on_news(core.clone(), n));
                            }
                        }
                        Packet::SubAck(a)
                            if a.return_codes.contains(&rumqttc::SubscribeReasonCode::Failure) =>
                        {
                            tracing::warn!("tuya : Tuya refuse l'écoute d'une maison");
                        }
                        Packet::Disconnect => return Err("connexion fermée par Tuya".into()),
                        _ => {}
                    }
                }
                _ = &mut end => {
                    let _ = link.send(&Packet::Disconnect).await;
                    return Ok(());
                }
                _ = ping.tick() => {
                    if !tuya_settings(core).enabled || account.status().homes != homes {
                        let _ = link.send(&Packet::Disconnect).await;
                        return Ok(());
                    }
                    if heard.elapsed() > PING * 2 + Duration::from_secs(20) {
                        return Err("Tuya ne répond plus".into());
                    }
                    link.send(&Packet::PingReq).await?;
                }
            }
        }
    }
}

#[cfg(all(test, feature = "webhook"))]
mod tests {
    use super::super::tuya_cloud::{encrypt, request_keys};
    use super::*;
    use axum::extract::{Path as UrlPath, State};
    use axum::http::HeaderMap;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use std::sync::Mutex;

    /// Un faux Tuya : mêmes adresses, réponses chiffrées comme les vraies.
    #[derive(Default)]
    struct Fake {
        refresh: String,
        serial: u32,
        renewals: u32,
        /// « refus » : session révoquée ; « panne » : erreur 500.
        mood: &'static str,
        devices: Vec<Value>,
        mqtt_port: u16,
        revoked: bool,
        logins: u32,
    }
    type Shared = Arc<Mutex<Fake>>;

    fn seal_answer(h: &HeaderMap, refresh: &str, result: Value) -> Json<Value> {
        let rid = h["X-requestId"].to_str().unwrap();
        let (_, secret) = request_keys(rid, refresh);
        let enc = encrypt(&result.to_string(), &secret, *b"ABCDEFGHJKMN");
        Json(json!({ "success": true, "t": now_ms(), "result": enc }))
    }

    /// Le jeton et le `refresh_token` qui a servi à signer doivent aller ensemble.
    fn check(f: &Fake, h: &HeaderMap) -> Result<(), Json<Value>> {
        if h["X-token"].to_str().unwrap() != format!("access-secret-{}", f.serial) {
            return Err(Json(
                json!({ "success": false, "t": now_ms(), "code": 1010, "msg": "token expired" }),
            ));
        }
        Ok(())
    }

    async fn server(f: Shared) -> String {
        let app = Router::new()
            .route(
                "/v1.0/m/token/{refresh}",
                get(
                    |State(f): State<Shared>, UrlPath(r): UrlPath<String>, h: HeaderMap| async move {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        let mut f = f.lock().unwrap();
                        f.renewals += 1;
                        if f.mood == "panne" {
                            return Err(axum::http::StatusCode::BAD_GATEWAY);
                        }
                        if f.mood == "refus" || r != f.refresh {
                            return Ok(Json(json!({ "success": false, "t": now_ms(), "code": 1012, "msg": "token status invalid" })));
                        }
                        let old = f.refresh.clone();
                        f.serial += 1;
                        f.refresh = format!("refresh-secret-{}", f.serial);
                        Ok(seal_answer(&h, &old, json!({
                            "accessToken": format!("access-secret-{}", f.serial),
                            "refreshToken": f.refresh, "expireTime": 7200, "uid": "u" })))
                    },
                ),
            )
            .route(
                "/v1.0/m/life/users/homes",
                get(|State(f): State<Shared>, h: HeaderMap| async move {
                    let f = f.lock().unwrap();
                    if let Err(e) = check(&f, &h) {
                        return e;
                    }
                    seal_answer(&h, &f.refresh, json!([{ "ownerId": 42, "name": "Maison" }]))
                }),
            )
            .route(
                "/v1.0/m/life/ha/home/devices",
                get(|State(f): State<Shared>, h: HeaderMap| async move {
                    let f = f.lock().unwrap();
                    if let Err(e) = check(&f, &h) {
                        return e;
                    }
                    seal_answer(&h, &f.refresh, json!(f.devices))
                }),
            )
            .route(
                "/v1.0/m/life/devices/{id}/status",
                get(|State(f): State<Shared>, h: HeaderMap| async move {
                    let f = f.lock().unwrap();
                    seal_answer(&h, &f.refresh, json!({ "dpStatusRelationDTOS": [
                        { "dpId": 1, "statusCode": "switch_1", "valueType": "Boolean", "valueDesc": "{}" }] }))
                }),
            )
            .route(
                "/v1.0/m/life/ha/access/config",
                post(|State(f): State<Shared>, h: HeaderMap, Json(b): Json<Value>| async move {
                    let mut f = f.lock().unwrap();
                    let rid = h["X-requestId"].to_str().unwrap();
                    let (_, secret) = request_keys(rid, &f.refresh);
                    let body = super::super::tuya_cloud::decrypt(b["encdata"].as_str().unwrap(), &secret).unwrap();
                    assert!(body.contains("linkId"));
                    f.logins += 1;
                    let id = format!("client-{}", f.logins);
                    seal_answer(&h, &f.refresh, json!({
                        "url": format!("tcp://127.0.0.1:{}", f.mqtt_port), "clientId": id,
                        "username": "u", "password": "mqtt-secret", "expireTime": 7200,
                        "topic": { "ownerId": { "sub": "cloud/home/{ownerId}/in" }, "devId": { "sub": "x" } } }))
                }),
            )
            .route(
                "/v1.0/m/token/terminal/expire",
                post(|State(f): State<Shared>, h: HeaderMap| async move {
                    let mut f = f.lock().unwrap();
                    f.revoked = true;
                    seal_answer(&h, &f.refresh, json!(true))
                }),
            )
            .with_state(f);
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        url
    }

    fn token(url: &str, expires_in_ms: i64) -> Token {
        Token {
            access_token: "access-secret-0".into(),
            refresh_token: "refresh-secret-0".into(),
            endpoint: url.into(),
            uid: "u".into(),
            expires_at: now_ms() + expires_in_ms,
            user_code: "code".into(),
            terminal_id: Some("term".into()),
        }
    }

    fn fake() -> Shared {
        Arc::new(Mutex::new(Fake {
            refresh: "refresh-secret-0".into(),
            ..Default::default()
        }))
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("heim-tuya-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn device(id: &str, name: &str, key: &str) -> Value {
        json!({ "id": id, "name": name, "localKey": key, "category": "cz", "productId": "inconnu" })
    }

    fn core(name: &str) -> Core {
        Core::start(&crate::Config {
            data_dir: dir(name),
            http_addr: "127.0.0.1:0".parse().unwrap(),
            token: None,
            demo: false,
            zigbee2mqtt: None,
            broker: false,
        })
        .unwrap()
    }

    #[tokio::test]
    async fn renews_once_for_two_requests_and_survives_a_restart() {
        let f = fake();
        let url = server(f.clone()).await;
        let d = dir("renew");
        let a = Account::open(&d);
        a.install(token(&url, 30_000)).await;
        let (x, y) = tokio::join!(a.homes(), a.homes());
        assert_eq!(
            (x.unwrap(), y.unwrap()),
            (vec!["42".into()], vec!["42".into()])
        );
        assert_eq!(f.lock().unwrap().renewals, 1);
        // Relue au démarrage, avec le nouveau refresh_token.
        let b = Account::open(&d);
        assert_eq!(b.phase(), Phase::Connected);
        assert!(b.homes().await.is_ok());
        assert_eq!(f.lock().unwrap().renewals, 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let m = std::fs::metadata(d.join(FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(m & 0o777, 0o600);
        }
    }

    #[tokio::test]
    async fn a_token_rejected_early_is_renewed() {
        let f = fake();
        let url = server(f.clone()).await;
        let a = Account::open(&dir("early"));
        let mut t = token(&url, 3_600_000);
        t.access_token = "vieux".into();
        a.install(t).await;
        assert!(a.homes().await.is_ok());
        assert_eq!(f.lock().unwrap().renewals, 1);
    }

    #[tokio::test]
    async fn network_failure_keeps_the_session_refusal_does_not() {
        let f = fake();
        let url = server(f.clone()).await;
        let d = dir("refus");
        let a = Account::open(&d);
        a.install(token(&url, 0)).await;
        f.lock().unwrap().mood = "panne";
        let e = a.ensure_fresh().await.unwrap_err();
        assert!(!e.is_auth());
        assert_eq!(a.phase(), Phase::Connected);
        // Serveur injoignable : l'erreur ne montre pas l'adresse, qui contient le jeton.
        let gone = Account::open(&dir("gone"));
        gone.install(token("http://127.0.0.1:1", 0)).await;
        let e = gone.ensure_fresh().await.unwrap_err();
        assert!(!e.to_string().contains("secret"), "{e}");
        assert_eq!(gone.phase(), Phase::Connected);

        f.lock().unwrap().mood = "refus";
        assert!(a.ensure_fresh().await.unwrap_err().is_auth());
        assert_eq!(a.phase(), Phase::Reconnect);
        assert_eq!(a.public()["state"], "reconnect");
        assert!(!a.public().to_string().contains("secret"));
        // Plus aucune requête ensuite, même après un redémarrage.
        let n = f.lock().unwrap().renewals;
        let b = Account::open(&d);
        assert_eq!(b.phase(), Phase::Reconnect);
        assert!(b.homes().await.is_err());
        assert_eq!(f.lock().unwrap().renewals, n);
    }

    #[tokio::test]
    async fn sync_adds_updates_and_respects_removals() {
        let f = fake();
        let url = server(f.clone()).await;
        let core = core("sync");
        f.lock().unwrap().devices = vec![
            device("a", "Prise", "0123456789abcdef"),
            device("b", "Prise", "0123456789abcdef"),
        ];
        core.tuya_account.install(token(&url, 3_600_000)).await;
        let r = sync(&core, Restore::All, true).await.unwrap();
        assert_eq!((r.added.len(), r.updated), (2, 0));
        let s = tuya_settings(&core);
        assert!(s.enabled);
        // Même nom : des entités différentes.
        assert_eq!(s.devices[1].name, "Prise 2");
        assert_ne!(
            tuya::map_device(&s.devices[0])[0].meta.entity_id,
            tuya::map_device(&s.devices[1])[0].meta.entity_id
        );
        // Rien de neuf : rien n'est réécrit.
        let r = sync(&core, Restore::None, false).await.unwrap();
        assert_eq!((r.added.len(), r.updated), (0, 0));
        // Clé changée et renommé dans Smart Life : l'entité garde son identifiant.
        let before = tuya::map_device(&s.devices[0])[0].meta.entity_id.clone();
        f.lock().unwrap().devices[0] = device("a", "Cafetière", "fedcba9876543210");
        assert_eq!(sync(&core, Restore::None, false).await.unwrap().updated, 1);
        let s = tuya_settings(&core);
        assert_eq!(s.devices[0].key, "fedcba9876543210");
        assert_eq!(s.devices[0].name, "Cafetière");
        assert_eq!(tuya::map_device(&s.devices[0])[0].meta.entity_id, before);
        // Renommé dans Heim : ce nom-là reste. Retiré de Heim : il ne revient pas tout seul.
        core.edit_tuya(|s| {
            s.devices[0].name = "Café du matin".into();
            let b = s.devices.pop().unwrap();
            s.removed.push(tuya::Removed {
                id: b.id,
                name: b.name,
            });
            Ok(())
        })
        .unwrap();
        f.lock().unwrap().devices[0] = device("a", "Machine", "fedcba9876543210");
        let r = sync(&core, Restore::None, false).await.unwrap();
        assert_eq!((r.added.len(), r.hidden), (0, 1));
        let s = tuya_settings(&core);
        assert_eq!(
            (s.devices.len(), s.devices[0].name.as_str()),
            (1, "Café du matin")
        );
        // Remis un par un, depuis la page Tuya.
        let r = sync(&core, Restore::One("autre".into()), false)
            .await
            .unwrap();
        assert_eq!((r.added.len(), r.hidden), (0, 1));
        let r = sync(&core, Restore::One("b".into()), false).await.unwrap();
        assert_eq!((r.added.len(), r.hidden), (1, 0));
        // Retiré de Heim, puis supprimé de Smart Life : oublié.
        core.edit_tuya(|s| {
            s.removed.push(tuya::Removed {
                id: "fantome".into(),
                name: "Fantôme".into(),
            });
            Ok(())
        })
        .unwrap();
        sync(&core, Restore::None, false).await.unwrap();
        assert!(tuya_settings(&core).removed.is_empty());

        assert!(core.tuya_account.disconnect().await);
        assert!(f.lock().unwrap().revoked);
        assert!(!core.data_dir.join(FILE).exists());
        assert_eq!(tuya_settings(&core).devices.len(), 2);
        // Une sauvegarde (la base seule) ne contient aucun jeton.
        let copy = core.data_dir.join("copie.db");
        core.store.backup_blocking(&copy).unwrap();
        let bytes = std::fs::read(&copy).unwrap();
        assert!(!bytes.windows(13).any(|w| w == b"access-secret"));
    }

    /// Bout en bout : Tuya annonce un appareil par MQTT, il arrive dans Heim, une seule fois.
    #[tokio::test]
    async fn bind_user_message_adds_the_device_once() {
        let f = fake();
        let url = server(f.clone()).await;
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let broker = crate::broker::Broker::new(None);
        broker
            .apply(crate::broker::BrokerSettings {
                enabled: true,
                port,
                ..Default::default()
            })
            .await
            .unwrap();
        f.lock().unwrap().mqtt_port = port;
        let core = core("bind");
        core.edit_tuya(|s| {
            s.enabled = true;
            Ok(())
        })
        .unwrap();
        core.tuya_account.install(token(&url, 3_600_000)).await;
        for _ in 0..500 {
            if core.tuya_account.public()["live"] == true {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(core.tuya_account.public()["live"], true);
        tokio::time::sleep(Duration::from_millis(200)).await;
        f.lock().unwrap().devices = vec![device("neuf", "Lampe neuve", "0123456789abcdef")];
        let mut o = rumqttc::MqttOptions::new("tuya", "127.0.0.1", port);
        o.set_keep_alive(Duration::from_secs(5));
        let (c, mut ev) = rumqttc::AsyncClient::new(o, 10);
        tokio::spawn(async move { while ev.poll().await.is_ok() {} });
        let msg = json!({ "protocol": 20, "data": { "bizCode": "bindUser", "bizData": { "devId": "neuf" } } });
        for _ in 0..2 {
            c.publish(
                "cloud/home/42/in",
                rumqttc::QoS::AtLeastOnce,
                false,
                msg.to_string(),
            )
            .await
            .unwrap();
        }
        tokio::time::sleep(Duration::from_secs(4)).await;
        let s = tuya_settings(&core);
        assert_eq!(s.devices.len(), 1);
        assert_eq!(s.devices[0].name, "Lampe neuve");
        let notes = core
            .center
            .list(&crate::center::Viewer {
                account: None,
                admin: true,
            })
            .iter()
            .filter(|n| format!("{n:?}").contains("Lampe neuve"))
            .count();
        assert_eq!(notes, 1);
        assert_eq!(f.lock().unwrap().logins, 1);
    }

    #[test]
    fn news_and_local_reasons() {
        let m = |code: &str| {
            json!({ "protocol": 20, "data": { "bizCode": code, "bizData": { "devId": "x" } } })
                .to_string()
        };
        assert_eq!(
            parse_news(m("bindUser").as_bytes()),
            Some(News::Added("x".into()))
        );
        assert_eq!(
            parse_news(m("nameUpdate").as_bytes()),
            Some(News::Renamed("x".into()))
        );
        assert_eq!(
            parse_news(m("delete").as_bytes()),
            Some(News::Deleted("x".into()))
        );
        assert_eq!(parse_news(m("online").as_bytes()), None);
        assert_eq!(parse_news(b"n'importe quoi"), None);

        let mut s = TuyaSettings::default();
        s.removed.push(tuya::Removed {
            id: "parti".into(),
            name: String::new(),
        });
        let mut tries = HashMap::new();
        let none = BTreeSet::new();
        assert!(!local_reason(&s, &["parti".into()], &none, &mut tries));
        for want in [true, true, true, false] {
            assert_eq!(
                local_reason(&s, &["voisin".into()], &none, &mut tries),
                want
            );
        }
        assert!(local_reason(
            &s,
            &[],
            &BTreeSet::from(["cle".to_string()]),
            &mut tries
        ));

        let c = live::parse_config(&json!({ "url": "ssl://m1.tuyaeu.com:8883", "clientId": "c",
            "expireTime": 7200, "topic": { "ownerId": { "sub": "t/{ownerId}" } } }))
        .unwrap();
        assert_eq!(
            (c.host.as_str(), c.port, c.tls),
            ("m1.tuyaeu.com", 8883, true)
        );
        assert_eq!(c.expires, Duration::from_secs(7140));
    }
}
