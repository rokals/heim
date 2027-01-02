//! La vie des plugins : installés, mis à jour (seuls, la nuit, pour les officiels), retirés.
//!
//! Retirer un plugin ne casse rien par surprise : on choisit de garder ses appareils (leurs
//! noms, pièces, clés et réglages sont mis de côté et reviennent si on le réinstalle) ou de
//! tout effacer.
//!
//! Tuya et Matter étaient dans Heim jusqu'à la 0.24 : leurs réglages sont repris ici, une fois.

use std::time::Duration;

use chrono::{Local, NaiveDate, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::Core;
use crate::center::{Kind, NewNote};
use crate::integrations::mqtt_discovery;
use crate::model::EntityMeta;
use crate::notify::Level;
use crate::plugin_host::{data_key, parked_key, request};
use crate::plugins::{self, Installed, Manifest, PluginsSettings, SETTINGS_KEY};

/// L'heure des mises à jour : la carte Zigbee est faite à 3 h.
const NIGHT: u32 = 4;
/// Ce qui était intégré à Heim, et le fichier de session qui allait avec.
const FORMERLY_BUILTIN: [(&str, Option<&str>); 2] =
    [("tuya", Some("tuya-session.json")), ("matter", None)];
const MIGRATED_KEY: &str = "plugins.migrated";
/// La météo est arrivée avec la 0.31 : son plugin est ajouté une seule fois aux box déjà en
/// service. Retiré ensuite par l'utilisateur, il ne revient pas.
const WEATHER_KEY: &str = "plugins.weather_added";
const WEATHER_PLUGIN: &str = "open-meteo";

/// Ce qui attend le retour d'un plugin désinstallé.
#[derive(Default, Serialize, Deserialize)]
struct Parked {
    entities: Vec<EntityMeta>,
    #[serde(default)]
    settings: Map<String, Value>,
}

/// Une mise à jour possible.
pub struct Update {
    pub id: String,
    pub name: String,
    pub have: String,
    pub manifest: Manifest,
    pub official: bool,
}

impl Core {
    /// Les administrateurs, comme destinataires d'une notification.
    pub fn admins(&self) -> Vec<String> {
        self.accounts
            .list()
            .into_iter()
            .filter(|u| u.role == crate::accounts::Role::Admin)
            .map(|u| format!("person:{}", u.id))
            .collect()
    }

    /// Relit, change et réécrit la liste des plugins, sans croiser un autre changement.
    pub fn edit_plugins<T>(
        &self,
        f: impl FnOnce(&mut PluginsSettings) -> Result<T, String>,
    ) -> Result<T, String> {
        let _guard = self.plugins.edit.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = self.plugin_settings();
        let before = s.clone();
        let out = f(&mut s)?;
        if s != before {
            self.settings.set(SETTINGS_KEY, &s)?;
        }
        Ok(out)
    }

    pub async fn plugin_store(&self) -> Vec<Manifest> {
        let s = self.plugin_settings();
        let url = s.store_url.as_deref().unwrap_or(plugins::STORE_URL);
        self.plugins.store(Some(url)).await
    }

    // ---- Au démarrage ----------------------------------------------------------------

    /// Prépare la liste des plugins. Premier démarrage : Zigbee (l'image SD fournit
    /// Zigbee2MQTT), et les plugins livrés d'office. Depuis une version d'avant la 0.30 : Tuya et
    /// Matter deviennent des plugins, avec tous leurs réglages.
    pub(crate) fn init_plugins(&self) {
        let first = self.settings.get_raw(SETTINGS_KEY).is_none();
        let store = plugins::embedded_store();
        let done: Map<String, Value> = self.settings.get(MIGRATED_KEY).unwrap_or_default();
        let mut now = done.clone();
        let mut enabled = std::collections::HashMap::new();
        for (id, session) in FORMERLY_BUILTIN {
            let Some(old) = self.settings.get_raw(id) else {
                continue;
            };
            // Déjà repris, et rien n'a changé depuis (sinon : retour à une ancienne version de
            // Heim entre-temps, c'est elle qui a les bons réglages).
            let mark = json!(fingerprint(&old));
            if done.get(id) == Some(&mark) {
                continue;
            }
            let empty = old["devices"].as_array().is_none_or(Vec::is_empty)
                && old["url"].as_str().is_none_or(|u| u.trim().is_empty());
            enabled.insert(id, empty || old["enabled"] == true);
            if let Err(e) = self.settings.set_raw(&data_key(id), old) {
                tracing::error!("plugin {id} : réglages non repris : {e}");
                continue;
            }
            if let Some(file) = session {
                let from = self.data_dir.join(file);
                let to = self.plugins.data_dir(id);
                if from.is_file()
                    && let Err(e) = copy_private(&from, &to.join(file))
                {
                    tracing::error!("plugin {id} : {file} non repris : {e}");
                }
            }
            now.insert(id.into(), mark);
            tracing::info!("{id} devient un plugin : ses réglages sont repris");
        }
        if now != done {
            let _ = self.settings.set(MIGRATED_KEY, &now);
        }
        let weather = self.settings.get_raw(WEATHER_KEY).is_none();
        if weather {
            let _ = self.settings.set(WEATHER_KEY, &true);
        }
        let _ = self.edit_plugins(|s| {
            for m in store.iter().filter(|m| !m.builtin) {
                let was_builtin = s.installed.get(&m.id).is_some_and(|p| p.builtin);
                let new_weather = weather && m.id == WEATHER_PLUGIN && !s.has(&m.id);
                if !(was_builtin || first && m.preinstalled || new_weather) {
                    continue;
                }
                s.installed.insert(
                    m.id.clone(),
                    Installed {
                        id: m.id.clone(),
                        source: m.manifest_url.clone(),
                        official: true,
                        enabled: enabled.get(m.id.as_str()).copied().unwrap_or(true),
                        installed_at: Some(chrono::Utc::now()),
                        ..Default::default()
                    },
                );
            }
            if first {
                s.installed
                    .insert("zigbee2mqtt".into(), builtin("zigbee2mqtt"));
            }
            Ok(())
        });
    }

    /// Pour les essais : la même chose qu'à un redémarrage.
    #[doc(hidden)]
    pub fn init_plugins_again(&self) {
        self.init_plugins();
    }

    /// Les réglages d'avant la 0.30 ont servi une nuit de secours : on n'en garde pas deux copies
    /// (ils contiennent les clés des appareils).
    fn forget_former(&self, only: Option<&str>) {
        let done: Map<String, Value> = self.settings.get(MIGRATED_KEY).unwrap_or_default();
        for (id, session) in FORMERLY_BUILTIN {
            if only.is_some_and(|o| o != id) || (only.is_none() && !done.contains_key(id)) {
                continue;
            }
            self.settings.remove(id);
            if let Some(file) = session {
                let _ = std::fs::remove_file(self.data_dir.join(file));
            }
        }
    }

    /// Le soin des plugins : finir les installations en attente, et les mises à jour de la nuit.
    pub fn spawn_plugin_care(&self) {
        let core = self.clone();
        tokio::spawn(async move {
            let up = tokio::time::Instant::now();
            // Pas toutes les box du monde à la même minute.
            let mut b = [0u8; 1];
            let _ = getrandom::fill(&mut b);
            let minute = u32::from(b[0]) % 50;
            let mut wait = Duration::from_secs(5);
            let mut community: Option<tokio::time::Instant> = None;
            loop {
                let waiting = core.finish_installs().await;
                if up.elapsed() > Duration::from_secs(120)
                    && community.is_none_or(|t| t.elapsed() > Duration::from_secs(24 * 3600))
                {
                    core.read_community().await;
                    community = Some(tokio::time::Instant::now());
                }
                let (now, today) = (Local::now(), Local::now().date_naive());
                match core.plugin_settings().checked {
                    None => core.mark_checked(today),
                    Some(last) => {
                        // Une box éteinte la nuit rattrape en journée.
                        let late = (today - last).num_days() > 1;
                        let hour = now.hour() == NIGHT && now.minute() >= minute;
                        if last < today && (hour || late) && up.elapsed() > Duration::from_secs(600)
                        {
                            core.mark_checked(today);
                            core.nightly_plugins().await;
                        }
                    }
                }
                if waiting {
                    tokio::time::sleep(wait).await;
                    wait = (wait * 2).min(Duration::from_secs(300));
                } else {
                    wait = Duration::from_secs(5);
                    tokio::time::sleep(Duration::from_secs(60)).await;
                }
            }
        });
    }

    fn mark_checked(&self, day: NaiveDate) {
        let _ = self.edit_plugins(|s| {
            s.checked = Some(day);
            Ok(())
        });
    }

    /// Les plugins attendus dont le programme n'est pas là (premier démarrage, sauvegarde remise
    /// sur une autre box) : livrés avec Heim, sinon téléchargés. Vrai s'il en reste.
    pub async fn finish_installs(&self) -> bool {
        let mut left = false;
        for (id, p) in self.plugin_settings().installed {
            if p.builtin || (p.manifest.is_some() && self.plugins.has_binary(&id)) {
                continue;
            }
            let _busy = self.plugins.busy.lock().await;
            // Retiré pendant l'attente ?
            let Some(p) = self.plugin_settings().installed.remove(&id) else {
                continue;
            };
            let got = match &p.manifest {
                Some(m) if !p.official => self.plugins.download(m).await.map(|()| m.clone()),
                _ => self.fetch_official(&id, p.source.as_deref()).await,
            };
            let done = got.and_then(|m| {
                self.edit_plugins(|s| {
                    let p = s.installed.get_mut(&id).ok_or("plugin retiré")?;
                    p.settings = settings_or_off(&m, &p.settings, &mut p.enabled)?;
                    p.manifest = Some(m);
                    Ok(p.clone())
                })
            });
            let mut trouble = self
                .plugins
                .trouble
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            match done {
                Ok(p) => {
                    trouble.remove(&id);
                    drop(trouble);
                    self.apply_external(&p);
                    self.settings.touch(&data_key(&id));
                }
                Err(e) => {
                    left = true;
                    if trouble.insert(id.clone(), e.clone()).as_ref() != Some(&e) {
                        tracing::warn!("plugin {id} : pas encore installé : {e}");
                    }
                }
            }
        }
        left
    }

    /// Le programme d'un plugin officiel : celui livré avec Heim, sinon le dernier en ligne.
    async fn fetch_official(&self, id: &str, source: Option<&str>) -> Result<Manifest, String> {
        if let Some(b) = self.plugins.bundled(id) {
            match self.plugins.unpack(&b) {
                Ok(()) => return Ok(b.manifest),
                Err(e) => tracing::warn!("plugin {id} livré avec Heim : {e}"),
            }
        }
        let (m, _) = self
            .plugins
            .fetch_manifest(source.ok_or("plugin du store sans manifeste")?)
            .await?;
        self.plugins.download(&m).await?;
        Ok(m)
    }

    // ---- Installer -------------------------------------------------------------------

    /// Installe un plugin externe, ou le réinstalle en gardant ses réglages.
    pub async fn install_external(
        &self,
        manifest: Option<Manifest>,
        source: String,
        official: bool,
        input: &Map<String, Value>,
    ) -> Result<Installed, String> {
        let _busy = self.plugins.busy.lock().await;
        let before = self.plugin_settings();
        let m = match manifest {
            Some(m) => {
                same_plugin(before.installed.get(&m.id), &source, &m)?;
                self.plugins.download(&m).await?;
                m
            }
            None => {
                let id = plugins::embedded_store()
                    .into_iter()
                    .find(|m| m.manifest_url.as_deref() == Some(source.as_str()))
                    .map(|m| m.id)
                    .unwrap_or_default();
                self.fetch_official(&id, Some(&source)).await?
            }
        };
        let parked: Option<Parked> = self.settings.get(&parked_key(&m.id));
        let old = before.installed.get(&m.id);
        // Ce qui n'est pas redemandé ne se perd pas.
        let mut wanted = match (old, &parked) {
            (Some(o), _) => o.settings.clone(),
            (None, Some(p)) => p.settings.clone(),
            _ => Map::new(),
        };
        wanted.extend(input.clone());
        let mut entry = old.cloned().unwrap_or_else(|| Installed {
            id: m.id.clone(),
            enabled: true,
            installed_at: Some(chrono::Utc::now()),
            ..Default::default()
        });
        entry.settings = settings_or_off(&m, &wanted, &mut entry.enabled)?;
        entry.source = Some(source);
        entry.official = official;
        entry.manifest = Some(m.clone());
        entry.bad_version = None;
        // Ses appareils mis de côté reviennent, avec leurs noms et leurs pièces.
        for e in parked.map(|p| p.entities).unwrap_or_default() {
            if self.registry.get(&e.entity_id).await.is_none() {
                self.registry.upsert(e).await;
            }
        }
        self.settings.remove(&parked_key(&m.id));
        self.edit_plugins(|s| {
            // Un plugin sans l'API de Heim parle par la découverte MQTT.
            if !m.native() && !s.has(mqtt_discovery::INTEGRATION) {
                s.installed.insert(
                    mqtt_discovery::INTEGRATION.into(),
                    builtin(mqtt_discovery::INTEGRATION),
                );
            }
            s.installed.insert(m.id.clone(), entry.clone());
            Ok(())
        })?;
        self.plugins.drop_old(&m.id);
        self.apply_discovery();
        self.apply_external(&entry);
        Ok(entry)
    }

    // ---- Mettre à jour ---------------------------------------------------------------

    /// Les versions plus récentes que celles installées.
    pub async fn plugin_updates(&self) -> Vec<Update> {
        let store = self.plugin_store().await;
        let latest = self
            .plugins
            .latest
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let lang = crate::i18n::house_lang();
        self.plugin_settings()
            .installed
            .into_values()
            .filter(|p| !p.builtin)
            .filter_map(|p| {
                let have = p.version()?.to_string();
                let m = if p.official {
                    store.iter().find(|m| m.id == p.id && !m.builtin)
                } else {
                    latest.get(&p.id)
                }?;
                let new = m.version.as_deref()?;
                (crate::update::newer(new, &have) && m.understood()).then(|| Update {
                    name: m.display_name(&lang),
                    have,
                    manifest: m.clone(),
                    official: p.official,
                    id: p.id,
                })
            })
            .collect()
    }

    /// Relit chez eux les plugins qui ne viennent pas du store.
    async fn read_community(&self) {
        for (id, p) in self.plugin_settings().installed {
            let Some(source) = p.source.filter(|_| !p.official && !p.builtin) else {
                continue;
            };
            match self.plugins.fetch_manifest(&source).await {
                Ok((m, _)) if m.id == id => {
                    self.plugins
                        .latest
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(id, m);
                }
                Ok(_) => {}
                Err(e) => tracing::debug!("plugin {id} : {e}"),
            }
        }
    }

    /// Met un plugin à jour, sans toucher à ses réglages ni à ses appareils. S'il ne démarre pas,
    /// l'ancienne version revient, avec les données qu'elle avait.
    pub async fn update_external(&self, id: &str) -> Result<Installed, String> {
        let _busy = self.plugins.busy.lock().await;
        let old = self
            .plugin_settings()
            .installed
            .remove(id)
            .filter(|p| !p.builtin)
            .ok_or("plugin inconnu")?;
        let source = old.source.clone().ok_or("plugin sans dépôt")?;
        let (m, _) = self.plugins.fetch_manifest(&source).await?;
        if m.id != id {
            return Err("ce dépôt contient maintenant un autre plugin".into());
        }
        let same = m.version.as_deref() == old.version();
        self.plugins.download(&m).await?;
        // L'ancien tourne encore : on fige ce qu'il a gardé, puis on le remplace.
        self.plugins.halt(id).await;
        let data = self.settings.get_raw(&data_key(id));
        let entry = self.edit_plugins(|s| {
            let p = s.installed.get_mut(id).ok_or("plugin retiré")?;
            p.settings = settings_or_off(&m, &p.settings, &mut p.enabled)?;
            p.manifest = Some(m.clone());
            p.bad_version = None;
            Ok(p.clone())
        })?;
        self.apply_external(&entry);
        if !entry.enabled || same || self.starts_well(id).await {
            self.plugins.drop_old(id);
            self.settings.touch(&data_key(id));
            return Ok(entry);
        }
        let why = self
            .plugins
            .state(id)
            .and_then(|s| s.last_exit)
            .unwrap_or_else(|| "il ne répond pas".into());
        self.plugins.halt(id).await;
        let version = m.version.unwrap_or_default();
        if !self.plugins.put_back(id) {
            return Err(format!("la version {version} ne démarre pas ({why})"));
        }
        match data {
            Some(d) => {
                let _ = self.settings.set_raw(&data_key(id), d);
            }
            None => self.settings.remove(&data_key(id)),
        }
        let entry = self.edit_plugins(|s| {
            let mut p = old.clone();
            p.bad_version = Some(version.clone());
            s.installed.insert(id.into(), p.clone());
            Ok(p)
        })?;
        self.apply_external(&entry);
        Err(format!(
            "la version {version} ne démarre pas ({why}) : l'ancienne est remise"
        ))
    }

    /// Le plugin qu'on vient de lancer tient-il debout ?
    async fn starts_well(&self, id: &str) -> bool {
        let native = self
            .plugin_settings()
            .installed
            .get(id)
            .is_some_and(Installed::native);
        for _ in 0..80 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let Some(s) = self.plugins.state(id) else {
                return false;
            };
            if s.last_exit.is_some() {
                return false;
            }
            let age = s
                .started_at
                .map_or(0, |t| (chrono::Utc::now() - t).num_seconds());
            if (s.ready || !native) && age >= 5 {
                return true;
            }
        }
        false
    }

    /// La nuit : les plugins officiels se mettent à jour, un par un.
    pub async fn nightly_plugins(&self) {
        self.forget_former(None);
        if !self.plugin_settings().auto_update {
            return;
        }
        self.plugins.forget_store();
        for u in self.plugin_updates().await {
            let new = u.manifest.version.clone().unwrap_or_default();
            let bad = self
                .plugin_settings()
                .installed
                .get(&u.id)
                .and_then(|p| p.bad_version.clone());
            if !u.official || bad.as_deref() == Some(&new) {
                continue;
            }
            let (level, message) = match self.update_external(&u.id).await {
                Ok(_) => (
                    Level::Info,
                    format!("{} est passé en version {new} pendant la nuit.", u.name),
                ),
                Err(e) => {
                    tracing::warn!("plugin {} : mise à jour : {e}", u.id);
                    let tried = self
                        .plugin_settings()
                        .installed
                        .get(&u.id)
                        .is_some_and(|p| p.bad_version.as_deref() == Some(&new));
                    // Internet coupé : on réessaiera la nuit prochaine, sans en faire une histoire.
                    if !tried {
                        continue;
                    }
                    (
                        Level::Important,
                        format!("{} n'a pas pu se mettre à jour : {e}.", u.name),
                    )
                }
            };
            self.center.post(NewNote {
                key: Some(format!("plugin.{}.update", u.id)),
                kind: Kind::Plugin,
                level,
                title: Some(u.name.clone()),
                message,
                open: Some(format!("#reglages/integrations/plugin:{}", u.id)),
                admin: true,
                only: Vec::new(),
            });
        }
    }

    // ---- Retirer ---------------------------------------------------------------------

    /// Retire un plugin externe. `erase` : avec ses appareils, ses clés et ses réglages, pour de
    /// bon ; sinon ils sont mis de côté et reviennent à la réinstallation.
    pub async fn uninstall_external(&self, id: &str, erase: bool) -> Result<(), String> {
        let _busy = self.plugins.busy.lock().await;
        let p = self
            .plugin_settings()
            .installed
            .remove(id)
            .filter(|p| !p.builtin)
            .ok_or("plugin inconnu")?;
        if erase && p.native() && self.plugins.state(id).is_some_and(|s| s.ready) {
            // Il peut avoir une session à fermer (compte en ligne) : on lui laisse le temps.
            let r = request(
                self,
                id,
                json!({ "method": "forget" }),
                Duration::from_secs(15),
            )
            .await;
            if let Err(e) = r {
                tracing::warn!("plugin {id} : adieux : {e}");
            }
        }
        self.plugins.halt(id).await;
        self.edit_plugins(|s| {
            s.installed.remove(id);
            Ok(())
        })?;
        let mine = self.plugin_entities(&p).await;
        if erase {
            self.settings.remove(&data_key(id));
            self.settings.remove(&parked_key(id));
            self.forget_former(Some(id));
        } else {
            let parked = Parked {
                entities: mine.clone(),
                settings: p.settings.clone(),
            };
            self.settings.set(&parked_key(id), &parked)?;
        }
        if !p.native() {
            self.forget_announcements(id);
        }
        for e in &mine {
            self.registry.remove(&e.entity_id).await;
        }
        crate::devices::lock(&self.controls).retain(|_, d| d.integration != id);
        self.plugins.remove_files(id, erase);
        self.plugins
            .trouble
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        for key in [format!("plugin.{id}"), format!("plugin.{id}.update")] {
            self.center.resolve(&key, None);
        }
        self.center.resolve_prefix(&format!("{id}."));
        self.bus
            .integration_status(id, crate::bus::IntegrationState::Stopped, None);
        self.apply_discovery();
        Ok(())
    }

    /// Les entités d'un plugin. Par MQTT, ce sont celles dont l'identifiant commence par le sien.
    async fn plugin_entities(&self, p: &Installed) -> Vec<EntityMeta> {
        let prefix = crate::model::slugify(&p.id);
        self.registry
            .snapshot()
            .await
            .into_iter()
            .map(|e| e.meta)
            .filter(|m| {
                if p.native() {
                    return m.integration == p.id;
                }
                let name = m.entity_id.split_once(".mqtt_").map_or("", |(_, n)| n);
                m.integration == mqtt_discovery::INTEGRATION && is_from(name, &prefix)
            })
            .collect()
    }

    /// Efface du broker les annonces retenues d'un plugin, sinon ses appareils reviendraient.
    fn forget_announcements(&self, id: &str) {
        let prefix = crate::model::slugify(id);
        for (topic, payload) in self.broker.retained_under("homeassistant/") {
            let Ok(v) = serde_json::from_slice::<Value>(&payload) else {
                continue;
            };
            let unique = v
                .get("uniq_id")
                .or_else(|| v.get("unique_id"))
                .and_then(Value::as_str)
                .map(crate::model::slugify)
                .unwrap_or_default();
            if is_from(&unique, &prefix) {
                self.broker.publish(&topic, Vec::new(), true);
            }
        }
    }

    /// Le plugin s'est tu : ses appareils ne sont plus joignables, on ne fait pas semblant.
    pub async fn plugin_silent(&self, id: &str) {
        for e in self.registry.snapshot().await {
            if e.meta.integration == id && e.state.as_ref().is_some_and(|s| s.available) {
                self.registry.set_available(e.meta.entity_id, false).await;
            }
        }
    }
}

pub fn builtin(id: &str) -> Installed {
    Installed {
        id: id.into(),
        builtin: true,
        official: true,
        enabled: true,
        installed_at: Some(chrono::Utc::now()),
        ..Default::default()
    }
}

/// « wled_salon » vient de « wled », pas « wledx_salon ».
fn is_from(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|r| r.is_empty() || r.starts_with('_'))
}

fn same_plugin(old: Option<&Installed>, source: &str, m: &Manifest) -> Result<(), String> {
    match old {
        Some(o) if o.source.as_deref() != Some(source) => {
            Err(format!("un autre plugin « {} » est déjà installé", m.id))
        }
        _ => Ok(()),
    }
}

/// Les réglages contrôlés. S'il en manque un d'obligatoire, le plugin reste éteint en attendant.
fn settings_or_off(
    m: &Manifest,
    input: &Map<String, Value>,
    enabled: &mut bool,
) -> Result<Map<String, Value>, String> {
    plugins::clean_settings(&m.settings, input).or_else(|_| {
        *enabled = false;
        let mut soft = m.settings.clone();
        soft.iter_mut().for_each(|d| d.required = false);
        plugins::clean_settings(&soft, input)
    })
}

fn fingerprint(v: &Value) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(v.to_string().as_bytes())
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Copie un secret, lisible par Heim seul.
fn copy_private(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let bytes = std::fs::read(from)?;
    let _ = std::fs::remove_file(to);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(to)?;
    f.write_all(&bytes)?;
    f.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_belong_to_one_plugin() {
        assert!(is_from("wled_salon", "wled"));
        assert!(is_from("wled", "wled"));
        assert!(!is_from("wledx_salon", "wled"));
        assert!(!is_from("autre", "wled"));
    }
}
