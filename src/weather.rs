//! La météo : ce qui vient (prévisions d'un plugin), ce qui est (station locale), et ce qui mérite
//! d'être dit (alertes de Heim, alertes officielles).
//!
//! Trois rôles séparés, réglés dans Réglages > Sources :
//! - **prévisions** : un plugin qui annonce `weather.forecast` (Open-Meteo d'office) ;
//! - **alertes officielles** : un plugin qui annonce `weather.alerts` (Météo-France…) ;
//! - **station locale** : des capteurs déjà dans Heim, liés mesure par mesure.
//!
//! La station gagne pour « maintenant ». Si elle se tait, la prévision reprend la main et
//! l'interface le dit. Tout est gardé en °C, km/h, mm, hPa ; les unités choisies ne servent qu'à
//! l'affichage et aux capteurs `weather_*`, dont se servent les automatismes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Local, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Core;
use crate::bus::Event;
use crate::i18n;
use crate::model::{Attributes, Category, Domain, EntityMeta, EntityView};
use crate::notify::{Level, NotifyRequest};

pub const KEY: &str = "weather";
pub const INTEGRATION: &str = "weather";
const DEVICE_ID: &str = "weather";
pub const FORECAST: &str = "weather.forecast";
pub const ALERTS: &str = "weather.alerts";
const HOUR: i64 = 3600;
/// Une prévision non renouvelée depuis ce temps est signalée comme ancienne.
const OLD: i64 = 3 * HOUR;
/// Des alertes officielles jamais confirmées depuis ce temps ne valent plus rien.
const ALERTS_DEAD: i64 = 24 * HOUR;

// ---- Ce que disent les plugins (format commun, voir docs/PLUGINS.md du dépôt des plugins) ----

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Credit {
    pub name: String,
    pub url: Option<String>,
    pub licence: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Moment {
    pub time: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feels_like: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub humidity: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pressure: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wind: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gust: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wind_dir: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rain: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rain_chance: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uv: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub day: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    pub date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rain: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rain_chance: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wind: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gust: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wind_dir: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uv: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sunrise: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sunset: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Forecast {
    pub source: Credit,
    pub now: Option<Moment>,
    pub hours: Vec<Moment>,
    pub days: Vec<Day>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Yellow,
    Orange,
    Red,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OfficialAlert {
    pub hazard: String,
    pub severity: Severity,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Official {
    pub source: Credit,
    pub items: Vec<OfficialAlert>,
}

fn short(s: &mut String, max: usize) {
    if s.chars().count() > max {
        *s = s.chars().take(max).collect();
    }
}

fn clean_credit(c: &mut Credit) {
    short(&mut c.name, 60);
    c.url = c.url.take().filter(|u| u.starts_with("https://"));
    if let Some(l) = &mut c.licence {
        short(l, 60);
    }
}

/// Une valeur impossible (capteur fou, mauvaise unité) vaut moins que rien.
fn within(v: &mut Option<f64>, min: f64, max: f64) {
    if v.is_some_and(|x| !(min..=max).contains(&x)) {
        *v = None;
    }
}

impl Moment {
    fn clean(&mut self) {
        within(&mut self.temperature, -90.0, 65.0);
        within(&mut self.feels_like, -120.0, 90.0);
        within(&mut self.humidity, 0.0, 100.0);
        within(&mut self.pressure, 800.0, 1100.0);
        within(&mut self.wind, 0.0, 450.0);
        within(&mut self.gust, 0.0, 450.0);
        within(&mut self.wind_dir, 0.0, 360.0);
        within(&mut self.rain, 0.0, 500.0);
        within(&mut self.rain_chance, 0.0, 100.0);
        within(&mut self.cloud, 0.0, 100.0);
        within(&mut self.uv, 0.0, 30.0);
        if let Some(c) = &mut self.condition {
            short(c, 24);
        }
    }

    /// Complète ce qui manque par un autre relevé.
    fn or(mut self, b: &Moment) -> Moment {
        macro_rules! fill { ($($f:ident),*) => { $( if self.$f.is_none() { self.$f = b.$f.clone(); } )* } }
        fill!(
            temperature,
            feels_like,
            humidity,
            pressure,
            wind,
            gust,
            wind_dir,
            rain,
            rain_chance,
            cloud,
            uv,
            condition,
            day
        );
        self
    }
}

impl Forecast {
    fn clean(mut self) -> Result<Self, String> {
        clean_credit(&mut self.source);
        self.hours.retain(|h| h.time > 0);
        self.hours.sort_by_key(|h| h.time);
        self.hours.truncate(24 * 16);
        self.days.truncate(16);
        self.hours
            .iter_mut()
            .chain(self.now.iter_mut())
            .for_each(Moment::clean);
        for d in &mut self.days {
            within(&mut d.min, -90.0, 65.0);
            within(&mut d.max, -90.0, 65.0);
            within(&mut d.rain, 0.0, 3000.0);
            within(&mut d.gust, 0.0, 450.0);
        }
        self.days
            .retain(|d| chrono::NaiveDate::parse_from_str(&d.date, "%Y-%m-%d").is_ok());
        if self.hours.is_empty() && self.now.is_none() {
            return Err("prévision vide".into());
        }
        Ok(self)
    }

    /// Le temps prévu à cet instant : le relevé du service s'il est récent, sinon l'heure en cours.
    fn at(&self, now: i64) -> Option<Moment> {
        let hour = self
            .hours
            .iter()
            .rev()
            .find(|h| h.time <= now && now < h.time + HOUR);
        let fresh = self
            .now
            .as_ref()
            .filter(|n| (now - n.time).abs() < HOUR + HOUR / 4);
        match (fresh, hour) {
            (Some(n), Some(h)) => Some(n.clone().or(h)),
            (Some(n), None) => Some(n.clone()),
            (None, Some(h)) => Some(h.clone()),
            (None, None) => None,
        }
    }
}

// ---- Les réglages --------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TempUnit {
    #[default]
    C,
    F,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindUnit {
    #[default]
    Kmh,
    Mph,
    Ms,
    Kn,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Units {
    pub temp: TempUnit,
    pub wind: WindUnit,
}

impl Units {
    pub fn temp(self, c: f64) -> f64 {
        match self.temp {
            TempUnit::C => c,
            TempUnit::F => c * 1.8 + 32.0,
        }
    }

    pub fn wind(self, kmh: f64) -> f64 {
        match self.wind {
            WindUnit::Kmh => kmh,
            WindUnit::Mph => kmh / 1.609_344,
            WindUnit::Ms => kmh / 3.6,
            WindUnit::Kn => kmh / 1.852,
        }
    }

    pub fn temp_name(self) -> &'static str {
        match self.temp {
            TempUnit::C => "°C",
            TempUnit::F => "°F",
        }
    }

    pub fn wind_name(self) -> &'static str {
        match self.wind {
            WindUnit::Kmh => "km/h",
            WindUnit::Mph => "mph",
            WindUnit::Ms => "m/s",
            WindUnit::Kn => "kn",
        }
    }
}

/// Une alerte de Heim : allumée ou non, et son seuil (en unités communes).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Watch {
    pub on: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<f64>,
}

/// Un seuil : sa valeur d'origine, le plus bas, le plus haut.
type Limits = (f64, f64, f64);

/// Les alertes de Heim, et leur seuil quand elles en ont un.
pub const WATCHES: &[(&str, Option<Limits>)] = &[
    ("gust", Some((80.0, 20.0, 200.0))),
    ("frost", Some((0.0, -30.0, 10.0))),
    ("rain", Some((8.0, 1.0, 100.0))),
    ("heat", Some((35.0, 20.0, 50.0))),
    ("storm", None),
    ("snow", None),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Le plugin des prévisions. Absent : celui qui est installé. Vide : aucun.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forecast: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alerts: Option<String>,
    /// La station : mesure → capteur de Heim.
    pub station: BTreeMap<String, String>,
    pub units: Units,
    pub watch: BTreeMap<String, Watch>,
    /// Combien d'heures à l'avance prévenir.
    pub ahead_h: u32,
    /// Bandeau sur l'accueil, et notification sur les téléphones.
    pub banner: bool,
    pub notify: bool,
    /// À partir de quelle couleur une alerte officielle est montrée sur l'accueil et notifiée.
    pub official_from: Severity,
    /// Le raccourci vers la page, en haut de l'accueil.
    pub shortcut: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            forecast: None,
            alerts: None,
            station: BTreeMap::new(),
            units: Units::default(),
            watch: WATCHES
                .iter()
                .map(|(id, t)| {
                    (
                        id.to_string(),
                        Watch {
                            on: true,
                            at: t.map(|t| t.0),
                        },
                    )
                })
                .collect(),
            ahead_h: 12,
            banner: true,
            notify: true,
            official_from: Severity::Orange,
            shortcut: true,
        }
    }
}

/// Les mesures qu'une station peut donner.
pub const MEASURES: &[&str] = &[
    "temperature",
    "humidity",
    "pressure",
    "wind",
    "gust",
    "wind_dir",
    "rain",
    "uv",
    "light",
];

impl Config {
    pub fn validate(mut self) -> Result<Self, String> {
        let defaults = Config::default();
        self.station.retain(|_, id| !id.trim().is_empty());
        if let Some(m) = self
            .station
            .keys()
            .find(|m| !MEASURES.contains(&m.as_str()))
        {
            return Err(format!("mesure inconnue : {m}"));
        }
        self.watch
            .retain(|k, _| WATCHES.iter().any(|(id, _)| id == k));
        for (id, range) in WATCHES {
            let w = self
                .watch
                .entry(id.to_string())
                .or_insert(defaults.watch[*id]);
            w.at = range.map(|(origin, min, max)| {
                let v = w.at.unwrap_or(origin);
                if v.is_finite() {
                    v.clamp(min, max)
                } else {
                    origin
                }
            });
        }
        self.ahead_h = self.ahead_h.clamp(1, 24);
        for id in [&self.forecast, &self.alerts].into_iter().flatten() {
            if !id.is_empty() && !crate::plugins::valid_id(id) {
                return Err("source inconnue".into());
            }
        }
        Ok(self)
    }
}

pub fn config(core: &Core) -> Config {
    core.settings
        .get::<Config>(KEY)
        .and_then(|c| c.validate().ok())
        .unwrap_or_default()
}

// ---- La station ----------------------------------------------------------------------

/// Convertit un relevé dans l'unité commune de sa mesure. `None` : unité sans rapport.
pub fn to_common(measure: &str, v: f64, unit: &str) -> Option<f64> {
    let u = unit.trim().to_lowercase().replace('²', "2");
    Some(match (measure, u.as_str()) {
        ("temperature", "°c" | "c" | "") => v,
        ("temperature", "°f" | "f") => (v - 32.0) / 1.8,
        ("humidity", "%" | "") => v,
        ("pressure", "hpa" | "mbar" | "") => v,
        ("pressure", "kpa") => v * 10.0,
        ("pressure", "pa") => v / 100.0,
        ("pressure", "inhg") => v * 33.863_9,
        ("pressure", "mmhg") => v * 1.333_22,
        ("wind" | "gust", "km/h" | "kmh" | "kph") => v,
        ("wind" | "gust", "m/s") => v * 3.6,
        ("wind" | "gust", "mph") => v * 1.609_344,
        ("wind" | "gust", "kn" | "kt" | "kts" | "nd" | "nœuds") => v * 1.852,
        ("wind_dir", "°" | "deg" | "") => v.rem_euclid(360.0),
        ("rain", "mm/h") => v,
        ("rain", "in/h" | "in/hr") => v * 25.4,
        ("uv", _) => v,
        ("light", "lx" | "lux" | "") => v,
        _ => return None,
    })
}

/// Après ce silence, une mesure de la station ne compte plus. Le vent change vite, l'air
/// beaucoup moins (et un thermomètre stable peut se taire une heure).
fn patience(measure: &str) -> i64 {
    match measure {
        "wind" | "gust" | "wind_dir" | "rain" => HOUR / 2,
        _ => 2 * HOUR,
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Station {
    pub values: BTreeMap<String, f64>,
    /// Les mesures liées qui ne répondent plus.
    pub silent: BTreeSet<String>,
}

/// Lit la station : `get` donne l'entité liée à une mesure.
pub fn read_station(
    links: &BTreeMap<String, String>,
    get: impl Fn(&str) -> Option<EntityView>,
    now: i64,
) -> Station {
    let mut out = Station::default();
    for (measure, id) in links {
        let value = get(id).and_then(|e| {
            let s = e.state.as_ref()?;
            let seen = s.last_seen.unwrap_or(s.last_updated).timestamp();
            if !s.available || now - seen > patience(measure) {
                return None;
            }
            let unit = e
                .meta
                .capabilities
                .get("unit")
                .and_then(Value::as_str)
                .unwrap_or("");
            to_common(measure, s.value.as_f64()?, unit)
        });
        match value {
            Some(v) => {
                out.values.insert(measure.clone(), v);
            }
            None => {
                out.silent.insert(measure.clone());
            }
        }
    }
    out
}

/// Maintenant : la station d'abord, la prévision pour le reste.
fn merge(predicted: Option<Moment>, station: &Station, now: i64) -> Option<Moment> {
    if predicted.is_none() && station.values.is_empty() {
        return None;
    }
    let get = |k: &str| station.values.get(k).copied();
    let mut measured = Moment {
        time: now,
        temperature: get("temperature"),
        humidity: get("humidity"),
        pressure: get("pressure"),
        wind: get("wind"),
        gust: get("gust"),
        wind_dir: get("wind_dir"),
        rain: get("rain"),
        uv: get("uv"),
        ..Default::default()
    };
    measured.clean();
    let Some(mut p) = predicted else {
        return Some(measured);
    };
    // Un ressenti calculé sur une autre température que celle affichée tromperait.
    if measured.temperature.is_some() {
        p.feels_like = None;
    }
    // Une rafale prévue plus faible que le vent mesuré n'a pas de sens.
    if let (Some(w), None) = (measured.wind, measured.gust)
        && p.gust.is_some_and(|g| g < w)
    {
        p.gust = None;
    }
    Some(measured.or(&p))
}

// ---- Les alertes de Heim -------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HeimAlert {
    pub kind: String,
    pub from: i64,
    pub to: i64,
    /// La valeur la plus forte de l'épisode (unités communes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peak: Option<f64>,
    /// Mesuré en ce moment par la station, pas seulement prévu.
    pub measured: bool,
}

/// Ce que vaut une heure pour une alerte : `Some(valeur)` quand elle est concernée.
fn concerned(kind: &str, at: Option<f64>, m: &Moment, active: bool) -> Option<Option<f64>> {
    // Une alerte en cours ne s'éteint pas pour un cheveu : la prévision bouge à chaque lecture.
    let hold = |t: f64, margin: f64| if active { t - margin } else { t };
    match kind {
        "gust" => {
            let (v, t) = (m.gust.or(m.wind)?, at?);
            (v >= hold(t, t * 0.1)).then_some(Some(v))
        }
        "frost" => {
            let (v, t) = (m.temperature?, at?);
            (v <= if active { t + 1.0 } else { t }).then_some(Some(v))
        }
        "heat" => {
            let (v, t) = (m.temperature?, at?);
            (v >= hold(t, 1.0)).then_some(Some(v))
        }
        "rain" => {
            let (v, t) = (m.rain?, at?);
            (v >= hold(t, t * 0.2)).then_some(Some(v))
        }
        "storm" => matches!(m.condition.as_deref(), Some("thunderstorm" | "hail")).then_some(None),
        "snow" => matches!(m.condition.as_deref(), Some("snow" | "freezing_rain")).then_some(None),
        _ => None,
    }
}

/// Le premier épisode de chaque alerte dans les heures qui viennent.
pub fn heim_alerts(
    cfg: &Config,
    hours: &[Moment],
    station: &Station,
    active: &BTreeSet<String>,
    now: i64,
) -> Vec<HeimAlert> {
    let until = now + i64::from(cfg.ahead_h) * HOUR;
    let here = merge(None, station, now).unwrap_or_default();
    let mut out = Vec::new();
    for (kind, _) in WATCHES {
        let Some(w) = cfg.watch.get(*kind).filter(|w| w.on) else {
            continue;
        };
        let was = active.contains(*kind);
        let mut episode: Option<HeimAlert> = concerned(kind, w.at, &here, was).map(|v| HeimAlert {
            kind: kind.to_string(),
            from: now,
            to: now + HOUR,
            peak: v,
            measured: true,
        });
        for h in hours.iter().filter(|h| h.time + HOUR > now) {
            let hit = concerned(kind, w.at, h, was);
            match (&mut episode, hit) {
                (None, Some(v)) if h.time < until => {
                    episode = Some(HeimAlert {
                        kind: kind.to_string(),
                        from: h.time.max(now),
                        to: h.time + HOUR,
                        peak: v,
                        measured: false,
                    });
                }
                // Une accalmie d'une heure ou deux ne coupe pas l'épisode.
                (Some(e), Some(v)) if h.time <= e.to + 2 * HOUR => {
                    e.to = h.time + HOUR;
                    e.peak = match (e.peak, v) {
                        (Some(a), Some(b)) if *kind == "frost" => Some(a.min(b)),
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (a, b) => a.or(b),
                    };
                }
                _ => {}
            }
        }
        out.extend(episode);
    }
    out
}

/// De la pluie dans l'heure ou deux qui viennent, ou déjà là.
fn rain_soon(hours: &[Moment], now_m: Option<&Moment>, now: i64) -> bool {
    now_m.and_then(|m| m.rain).is_some_and(|r| r >= 0.1)
        || hours
            .iter()
            .filter(|h| h.time + HOUR > now && h.time < now + 2 * HOUR)
            .any(|h| h.rain.is_some_and(|r| r >= 0.2) && h.rain_chance.is_none_or(|c| c >= 50.0))
}

// ---- L'état gardé, et la tâche -------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Stored<T> {
    plugin: String,
    received: i64,
    data: T,
}

/// Gardé dans `weather.json` : la dernière prévision reste visible sans Internet, et un
/// redémarrage ne renvoie pas les mêmes notifications.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    forecast: Option<Stored<Forecast>>,
    official: Option<Stored<Official>>,
    active: BTreeSet<String>,
    /// Ce qui a été notifié, et quand.
    told: BTreeMap<String, i64>,
}

pub struct Weather {
    kept: Mutex<Kept>,
    path: PathBuf,
    wake: tokio::sync::Notify,
}

impl Weather {
    pub fn open(data_dir: &Path) -> Arc<Self> {
        let path = data_dir.join("weather.json");
        let kept = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Arc::new(Weather {
            kept: Mutex::new(kept),
            path,
            wake: tokio::sync::Notify::new(),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save(&self) {
        let Ok(bytes) = serde_json::to_vec(&*self.lock()) else {
            return;
        };
        let tmp = self.path.with_extension("json.tmp");
        let done = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, &self.path));
        if let Err(e) = done {
            tracing::warn!("météo non gardée : {e}");
        }
    }

    /// Un message `weather` d'un plugin.
    pub fn receive(&self, plugin: &str, provides: &[String], v: &mut Value) -> Result<(), String> {
        let received = Utc::now().timestamp();
        let may = |role: &str| {
            provides
                .iter()
                .any(|p| p == role)
                .then_some(())
                .ok_or_else(|| format!("le manifeste n'annonce pas « {role} »"))
        };
        let (forecast, alerts) = (v["forecast"].take(), v["alerts"].take());
        if forecast.is_null() && alerts.is_null() {
            return Err("« forecast » ou « alerts » manque".into());
        }
        if !forecast.is_null() {
            may(FORECAST)?;
            let data = serde_json::from_value::<Forecast>(forecast)
                .map_err(|e| format!("prévision illisible : {e}"))?
                .clean()?;
            self.lock().forecast = Some(Stored {
                plugin: plugin.into(),
                received,
                data,
            });
        }
        if !alerts.is_null() {
            may(ALERTS)?;
            let mut data: Official =
                serde_json::from_value(alerts).map_err(|e| format!("alertes illisibles : {e}"))?;
            clean_credit(&mut data.source);
            data.items.truncate(50);
            for a in &mut data.items {
                short(&mut a.title, 80);
                short(&mut a.hazard, 24);
                if let Some(t) = &mut a.text {
                    short(t, 1000);
                }
            }
            self.lock().official = Some(Stored {
                plugin: plugin.into(),
                received,
                data,
            });
        }
        self.wake.notify_one();
        Ok(())
    }

    /// Un réglage a changé : recalculer sans attendre.
    pub fn refresh(&self) {
        self.wake.notify_one();
    }
}

/// Le plugin qui tient ce rôle : celui choisi, sinon celui qui est installé.
pub fn source_of(core: &Core, cfg: &Config, role: &str) -> Option<String> {
    let chosen = if role == FORECAST {
        &cfg.forecast
    } else {
        &cfg.alerts
    };
    if chosen.as_deref() == Some("") {
        return None;
    }
    let s = core.plugin_settings();
    let fits = |p: &&crate::plugins::Installed| {
        p.enabled
            && p.manifest
                .as_ref()
                .is_some_and(|m| m.provides.iter().any(|x| x == role))
    };
    chosen
        .as_ref()
        .and_then(|id| s.installed.get(id))
        .filter(fits)
        .or_else(|| s.installed.values().find(fits))
        .map(|p| p.id.clone())
}

/// Tout ce qu'il faut pour la page, les tuiles et les capteurs.
struct Picture {
    cfg: Config,
    now: i64,
    current: Option<Moment>,
    station: Station,
    light: Option<f64>,
    forecast: Option<Stored<Forecast>>,
    hours: Vec<Moment>,
    alerts: Vec<HeimAlert>,
    official: Option<Stored<Official>>,
}

async fn picture(core: &Core) -> Picture {
    let now = Utc::now().timestamp();
    let cfg = config(core);
    let mut linked: BTreeMap<String, EntityView> = BTreeMap::new();
    for id in cfg.station.values() {
        if let Some(e) = core.registry.get(id).await {
            linked.insert(id.clone(), e);
        }
    }
    let station = read_station(&cfg.station, |id| linked.get(id).cloned(), now);
    let (from, by) = (
        source_of(core, &cfg, FORECAST),
        source_of(core, &cfg, ALERTS),
    );
    let (forecast, mut official, active) = {
        let k = core.weather.lock();
        (
            k.forecast
                .clone()
                .filter(|f| Some(&f.plugin) == from.as_ref()),
            k.official
                .clone()
                .filter(|o| Some(&o.plugin) == by.as_ref() && now - o.received < ALERTS_DEAD),
            k.active.clone(),
        )
    };
    if let Some(o) = &mut official {
        o.data.items.retain(|a| a.to.is_none_or(|t| t > now));
        o.data
            .items
            .sort_by_key(|a| (std::cmp::Reverse(a.severity), a.from.unwrap_or(0)));
    }
    let hours: Vec<Moment> = forecast
        .as_ref()
        .map(|f| {
            f.data
                .hours
                .iter()
                .filter(|h| h.time + HOUR > now)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let predicted = forecast.as_ref().and_then(|f| f.data.at(now));
    let alerts = heim_alerts(&cfg, &hours, &station, &active, now);
    Picture {
        current: merge(predicted, &station, now),
        light: station.values.get("light").copied(),
        station,
        forecast,
        hours,
        alerts,
        official,
        cfg,
        now,
    }
}

/// Ce que lit l'interface (`GET /api/weather`).
pub async fn view(core: &Core) -> Value {
    let p = picture(core).await;
    let today = Local::now().format("%Y-%m-%d").to_string();
    let days: Vec<Day> = p
        .forecast
        .as_ref()
        .map(|f| {
            f.data
                .days
                .iter()
                .filter(|d| d.date >= today)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let located = core.settings.get_raw(crate::settings::LOCATION).is_some();
    let source = source_of(core, &p.cfg, FORECAST);
    // En cours de téléchargement : il y aura une source dans un instant.
    let coming = p.cfg.forecast.as_deref() != Some("")
        && core.plugin_settings().installed.values().any(|i| {
            i.manifest.is_none()
                && crate::plugins::embedded_store()
                    .iter()
                    .any(|m| m.id == i.id && m.provides.iter().any(|x| x == FORECAST))
        });
    json!({
        "ready": p.current.is_some() || !days.is_empty(),
        "located": located,
        "has_source": source.is_some() || coming,
        "units": p.cfg.units,
        "banner": p.cfg.banner,
        "shortcut": p.cfg.shortcut,
        "official_from": p.cfg.official_from,
        "now": p.current,
        "light": p.light,
        "measured": p.station.values.keys().collect::<Vec<_>>(),
        "silent": p.station.silent,
        "hours": p.hours.iter().take(48).collect::<Vec<_>>(),
        "days": days,
        "alerts": p.alerts,
        "source": p.forecast.as_ref().map(|f| &f.data.source),
        "updated": p.forecast.as_ref().map(|f| f.received),
        "old": p.forecast.as_ref().is_some_and(|f| p.now - f.received > OLD),
        "official": p.official.as_ref().map(|o| json!({ "source": o.data.source, "items": o.data.items })),
    })
}

/// Un capteur `weather_*` : pour les automatismes, les courbes et les tuiles ordinaires.
struct Sensor {
    id: &'static str,
    name: &'static str,
    kind: &'static str,
    unit: Option<&'static str>,
    value: Option<Value>,
}

fn sensors(p: &Picture) -> Vec<Sensor> {
    let u = p.cfg.units;
    let round = |v: f64| json!((v * 10.0).round() / 10.0);
    let soon: Vec<&Moment> = p
        .hours
        .iter()
        .filter(|h| h.time < p.now + i64::from(p.cfg.ahead_h) * HOUR)
        .collect();
    let peak = |f: fn(&Moment) -> Option<f64>, max: bool| {
        soon.iter()
            .filter_map(|h| f(h))
            .reduce(|a, b| if max { a.max(b) } else { a.min(b) })
    };
    let m = p.current.as_ref();
    let number = |id, name, kind, unit, v: Option<f64>| Sensor {
        id,
        name,
        kind,
        unit: Some(unit),
        value: v.map(round),
    };
    let mut out = vec![
        number(
            "sensor.weather_temperature",
            "Température dehors",
            "temperature",
            u.temp_name(),
            m.and_then(|m| m.temperature).map(|v| u.temp(v)),
        ),
        number(
            "sensor.weather_humidity",
            "Humidité dehors",
            "humidity",
            "%",
            m.and_then(|m| m.humidity),
        ),
        number(
            "sensor.weather_wind",
            "Vent",
            "wind",
            u.wind_name(),
            m.and_then(|m| m.wind).map(|v| u.wind(v)),
        ),
        number(
            "sensor.weather_gust",
            "Rafales",
            "wind",
            u.wind_name(),
            m.and_then(|m| m.gust).map(|v| u.wind(v)),
        ),
        number(
            "sensor.weather_gust_max",
            "Rafale maximale prévue",
            "wind",
            u.wind_name(),
            peak(|h| h.gust, true).map(|v| u.wind(v)),
        ),
        number(
            "sensor.weather_temperature_min",
            "Température minimale prévue",
            "temperature",
            u.temp_name(),
            peak(|h| h.temperature, false).map(|v| u.temp(v)),
        ),
    ];
    let known = !p.hours.is_empty() || !p.station.values.is_empty();
    let flag = |id, name, on: bool| Sensor {
        id,
        name,
        kind: "weather",
        unit: None,
        value: known.then(|| json!(if on { "on" } else { "off" })),
    };
    let up = |k: &str| p.alerts.iter().any(|a| a.kind == k);
    out.extend([
        flag(
            "binary_sensor.weather_strong_wind",
            "Fortes rafales",
            up("gust"),
        ),
        flag("binary_sensor.weather_frost", "Gel", up("frost")),
        flag(
            "binary_sensor.weather_heavy_rain",
            "Fortes pluies",
            up("rain"),
        ),
        flag("binary_sensor.weather_heat", "Forte chaleur", up("heat")),
        flag("binary_sensor.weather_storm", "Orages", up("storm")),
        flag("binary_sensor.weather_snow", "Neige ou verglas", up("snow")),
        flag(
            "binary_sensor.weather_rain_soon",
            "Pluie dans les 2 heures",
            rain_soon(&p.hours, m, p.now),
        ),
        Sensor {
            id: "binary_sensor.weather_official",
            name: "Alerte météo officielle",
            kind: "weather",
            unit: None,
            value: p.official.as_ref().map(|o| {
                let on = o
                    .data
                    .items
                    .iter()
                    .any(|a| a.severity >= p.cfg.official_from);
                json!(if on { "on" } else { "off" })
            }),
        },
    ]);
    out
}

async fn publish(core: &Core, list: Vec<Sensor>, known: &mut BTreeMap<&'static str, String>) {
    let lang = i18n::house_lang();
    for s in list {
        let stamp = format!("{lang}{}", s.unit.unwrap_or(""));
        let Some(value) = s.value else {
            // Jamais eu : rien à montrer. Déjà eu : injoignable, l'automatisme le voit.
            if known.contains_key(s.id) || core.registry.get(s.id).await.is_some() {
                core.registry.set_available(s.id, false).await;
            }
            continue;
        };
        if known.get(s.id) != Some(&stamp) {
            let mut caps = Attributes::new();
            caps.insert("device_name".into(), json!(i18n::tr(&lang, "Météo")));
            caps.insert("kind".into(), json!(s.kind));
            caps.insert("model".into(), json!("Heim"));
            if let Some(u) = s.unit {
                caps.insert("unit".into(), json!(u));
            }
            core.registry
                .upsert(EntityMeta {
                    entity_id: s.id.into(),
                    domain: if s.id.starts_with("binary") {
                        Domain::BinarySensor
                    } else {
                        Domain::Sensor
                    },
                    name: i18n::tr(&lang, s.name).into_owned(),
                    integration: INTEGRATION.into(),
                    device_id: Some(DEVICE_ID.into()),
                    room: None,
                    plan: None,
                    capabilities: caps,
                    user_edited: false,
                    category: Category::Primary,
                    hidden: false,
                })
                .await;
            known.insert(s.id, stamp);
        }
        core.registry
            .report(s.id, value, Attributes::new(), true)
            .await;
    }
}

/// « 18:00 », ou « demain 03:00 ».
fn hour_text(t: i64, now: DateTime<Local>) -> String {
    let Some(d) = Local.timestamp_opt(t, 0).single() else {
        return String::new();
    };
    let h = d.format("%H:%M").to_string();
    if d.date_naive() == now.date_naive() {
        h
    } else if d.date_naive() == now.date_naive() + chrono::Days::new(1) {
        format!("demain {h}")
    } else {
        format!("{} {h}", d.format("%d/%m"))
    }
}

fn sentence(a: &HeimAlert, u: Units, now: DateTime<Local>) -> (&'static str, String, Level) {
    let (from, to) = (hour_text(a.from, now), hour_text(a.to, now));
    let wind = format!(
        "{} {}",
        u.wind(a.peak.unwrap_or(0.0)).round(),
        u.wind_name()
    );
    let temp = format!(
        "{} {}",
        u.temp(a.peak.unwrap_or(0.0)).round(),
        u.temp_name()
    );
    match a.kind.as_str() {
        "gust" if a.measured => (
            "Fortes rafales",
            format!("{wind} mesurés en ce moment par la station."),
            Level::Important,
        ),
        "gust" => (
            "Fortes rafales",
            format!("Jusqu'à {wind}, entre {from} et {to}."),
            Level::Important,
        ),
        "frost" => (
            "Gel",
            format!("Jusqu'à {temp}, entre {from} et {to}."),
            Level::Info,
        ),
        "heat" => (
            "Forte chaleur",
            format!("Jusqu'à {temp}, entre {from} et {to}."),
            Level::Info,
        ),
        "rain" => (
            "Fortes pluies",
            format!(
                "Jusqu'à {} mm en une heure, entre {from} et {to}.",
                a.peak.unwrap_or(0.0).round()
            ),
            Level::Info,
        ),
        "storm" => (
            "Orages",
            format!("Prévus entre {from} et {to}."),
            Level::Important,
        ),
        _ => (
            "Neige ou verglas",
            format!("Prévus entre {from} et {to}."),
            Level::Info,
        ),
    }
}

/// Prévient une fois par épisode, et retient ce qui est en cours.
fn tell(core: &Core, p: &Picture) {
    let now = Local::now();
    let mut send: Vec<(String, String, Level, String)> = Vec::new();
    let changed = {
        let mut k = core.weather.lock();
        let before = (k.active.clone(), k.told.clone());
        k.told.retain(|_, t| p.now - *t < 3 * 24 * HOUR);
        for a in &p.alerts {
            // Le même temps annoncé deux fois dans la même demi-journée : une seule notification.
            let recent = k.told.get(&a.kind).is_some_and(|t| p.now - t < 12 * HOUR);
            if !k.active.contains(&a.kind) && !recent {
                k.told.insert(a.kind.clone(), p.now);
                let (title, message, level) = sentence(a, p.cfg.units, now);
                send.push((title.into(), message, level, a.kind.clone()));
            }
        }
        k.active = p.alerts.iter().map(|a| a.kind.clone()).collect();
        for o in p.official.iter().flat_map(|o| &o.data.items) {
            let key = format!("{}:{:?}", o.hazard, o.severity);
            if o.severity < p.cfg.official_from
                || k.told.get(&key).is_some_and(|t| p.now - t < 24 * HOUR)
            {
                continue;
            }
            k.told.insert(key, p.now);
            let color = match o.severity {
                Severity::Yellow => "jaune",
                Severity::Orange => "orange",
                Severity::Red => "rouge",
            };
            let when = match (o.from, o.to) {
                (Some(f), Some(t)) => format!(
                    "Entre {} et {}.",
                    hour_text(f.max(p.now), now),
                    hour_text(t, now)
                ),
                _ => "En cours.".into(),
            };
            send.push((
                format!("Alerte {color} : {}", o.title),
                when,
                Level::Important,
                format!("official.{}", o.hazard),
            ));
        }
        before != (k.active.clone(), k.told.clone())
    };
    if changed {
        core.weather.save();
    }
    if !p.cfg.notify {
        return;
    }
    for (title, message, level, key) in send {
        let _ = core.notify.send(NotifyRequest {
            title: Some(title),
            message,
            level,
            kind: Some(crate::center::Kind::Message),
            key: Some(format!("weather.{key}")),
            open: Some("#meteo".into()),
            action: Some(json!({ "open": "#meteo" })),
            ..Default::default()
        });
    }
}

pub fn spawn(core: Core) {
    let mut bus = core.bus.subscribe();
    tokio::spawn(async move {
        // Le temps que les capteurs et les plugins donnent leurs premières nouvelles.
        tokio::time::sleep(Duration::from_secs(2)).await;
        let mut known: BTreeMap<&'static str, String> = BTreeMap::new();
        let mut minute = tokio::time::interval(Duration::from_secs(60));
        let mut saved: Option<(i64, i64)> = None;
        let mut shown = Value::Null;
        loop {
            let p = picture(&core).await;
            publish(&core, sensors(&p), &mut known).await;
            tell(&core, &p);
            // Écrit sur la carte seulement quand il y a du neuf.
            let stamp = (
                p.forecast.as_ref().map_or(0, |f| f.received),
                p.official.as_ref().map_or(0, |o| o.received),
            );
            if saved.is_some_and(|s| s != stamp) {
                core.weather.save();
            }
            saved = Some(stamp);
            let mut v = view(&core).await;
            // L'heure du relevé avance toute seule : ce n'est pas une nouvelle.
            if let Some(n) = v["now"].as_object_mut() {
                n.remove("time");
            }
            if v != shown {
                shown = v;
                core.settings.touch(KEY);
            }
            // Au plus un calcul toutes les 3 s : une station bavarde ne fait pas chauffer la box.
            tokio::time::sleep(Duration::from_secs(3)).await;
            loop {
                tokio::select! {
                    _ = minute.tick() => break,
                    () = core.weather.wake.notified() => break,
                    ev = bus.recv() => match ev {
                        Ok(Event::StateChanged { entity_id, .. }) => {
                            if !entity_id.contains(".weather_")
                                && config(&core).station.values().any(|id| *id == entity_id)
                            {
                                break;
                            }
                        }
                        Ok(Event::SettingsChanged { key })
                            if key == crate::plugins::SETTINGS_KEY
                                || key == crate::settings::LOCATION
                                || key == crate::api_boards::APPEARANCE_KEY => break,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                        _ => {}
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::State;

    fn hour(t: i64, gust: f64, temperature: f64) -> Moment {
        Moment {
            time: t * HOUR,
            gust: Some(gust),
            temperature: Some(temperature),
            ..Default::default()
        }
    }

    fn sensor(value: f64, unit: &str, age: i64) -> EntityView {
        let mut caps = Attributes::new();
        caps.insert("unit".into(), json!(unit));
        let mut s = State::new(json!(value), Attributes::new(), true);
        s.last_seen = Some(Utc.timestamp_opt(100_000 - age, 0).unwrap());
        EntityView {
            meta: EntityMeta {
                entity_id: "sensor.x".into(),
                domain: Domain::Sensor,
                name: "x".into(),
                integration: "zigbee2mqtt".into(),
                device_id: None,
                room: None,
                plan: None,
                capabilities: caps,
                user_edited: false,
                category: Category::Primary,
                hidden: false,
            },
            state: Some(s),
            desired: None,
        }
    }

    #[test]
    fn the_station_wins_until_it_goes_quiet() {
        let links: BTreeMap<String, String> = [("wind", "a"), ("temperature", "b"), ("rain", "c")]
            .map(|(k, v)| (k.into(), v.into()))
            .into();
        let s = read_station(
            &links,
            |id| {
                Some(match id {
                    "a" => sensor(10.0, "m/s", 60),
                    "b" => sensor(50.0, "°F", HOUR),
                    _ => sensor(4.0, "mm/h", HOUR),
                })
            },
            100_000,
        );
        assert_eq!(s.values["wind"], 36.0);
        assert!((s.values["temperature"] - 10.0).abs() < 1e-9);
        assert!(s.silent.contains("rain"), "muet depuis une heure");
        let predicted = Moment {
            temperature: Some(7.0),
            feels_like: Some(3.0),
            wind: Some(20.0),
            gust: Some(30.0),
            rain: Some(0.4),
            ..Default::default()
        };
        let m = merge(Some(predicted), &s, 100_000).unwrap();
        assert_eq!(m.wind, Some(36.0));
        assert_eq!(m.gust, None, "rafale prévue sous le vent mesuré");
        assert_eq!(m.rain, Some(0.4), "la prévision reprend la main");
        assert_eq!(m.feels_like, None);
        assert!(merge(None, &Station::default(), 0).is_none());
    }

    #[test]
    fn alerts_find_one_episode_and_hold() {
        let cfg = Config::default();
        let hours: Vec<Moment> = [50.0, 82.0, 70.0, 95.0, 40.0, 40.0, 40.0, 90.0]
            .iter()
            .enumerate()
            .map(|(i, g)| hour(i as i64, *g, 5.0 - i as f64))
            .collect();
        let none = BTreeSet::new();
        let a = heim_alerts(&cfg, &hours, &Station::default(), &none, 10);
        assert_eq!(
            a.iter().map(|a| a.kind.as_str()).collect::<Vec<_>>(),
            ["gust", "frost"]
        );
        assert_eq!(
            (a[0].from, a[0].to, a[0].peak),
            (HOUR, 4 * HOUR, Some(95.0))
        );
        assert_eq!((a[1].from, a[1].peak), (5 * HOUR, Some(-2.0)));
        // 75 km/h : pas assez pour commencer, assez pour continuer.
        let calm = [hour(0, 75.0, 10.0)];
        assert!(heim_alerts(&cfg, &calm, &Station::default(), &none, 0).is_empty());
        let on = BTreeSet::from(["gust".to_string()]);
        assert_eq!(
            heim_alerts(&cfg, &calm, &Station::default(), &on, 0).len(),
            1
        );
        // Mesuré par la station, sans aucune prévision.
        let st = Station {
            values: [("gust".to_string(), 101.0)].into(),
            ..Default::default()
        };
        let m = heim_alerts(&cfg, &[], &st, &none, 0);
        assert!(m[0].measured && m[0].peak == Some(101.0));
        // Trop loin.
        let far = [hour(20, 120.0, 10.0)];
        assert!(heim_alerts(&cfg, &far, &Station::default(), &none, 0).is_empty());
    }

    #[test]
    fn plugin_data_is_checked() {
        let dir = std::env::temp_dir().join(format!("heim-weather-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let w = Weather::open(&dir);
        let role = [FORECAST.to_string()];
        let mut ok = json!({"forecast": {"source": {"name": "X", "url": "javascript:alert(1)"},
            "now": {"time": 5, "temperature": 900, "gust": 30},
            "hours": [{"time": 7200}, {"time": 3600}], "days": [{"date": "demain"}, {"date": "2027-01-02"}]}});
        w.receive("x", &role, &mut ok).unwrap();
        let f = w.lock().forecast.clone().unwrap().data;
        assert_eq!(f.source.url, None);
        assert_eq!(f.now.as_ref().unwrap().temperature, None);
        assert_eq!(f.hours[0].time, 3600);
        assert_eq!(f.days.len(), 1);
        assert!(w.receive("x", &role, &mut json!({"forecast": {}})).is_err());
        assert!(
            w.receive("x", &role, &mut json!({"alerts": {"items": []}}))
                .is_err()
        );
        w.save();
        assert!(Weather::open(&dir).lock().forecast.is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn settings_are_bounded() {
        let c: Config = serde_json::from_value(
            json!({"watch": {"gust": {"on": false, "at": 9999}, "x": {"on": true}},
            "ahead_h": 99, "station": {"wind": "", "uv": "sensor.a"}}),
        )
        .unwrap();
        let c = c.validate().unwrap();
        assert_eq!(c.watch["gust"].at, Some(200.0));
        assert!(!c.watch["gust"].on && c.watch["frost"].on && !c.watch.contains_key("x"));
        assert_eq!(c.ahead_h, 24);
        assert_eq!(c.station.len(), 1);
        let bad: Config = serde_json::from_value(json!({"station": {"lune": "sensor.a"}})).unwrap();
        assert!(bad.validate().is_err());
    }
}
