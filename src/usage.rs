//! Ce que la maison consomme, produit et garde en réserve : électricité, eau, fioul, gaz.
//!
//! L'utilisateur ajoute des **lignes** (le compteur, les panneaux, la cuve du jardin…), chacune avec
//! ses capteurs. Deux façons de compter :
//! - ce qui **passe** : un index qui monte (kWh, m³), sinon la puissance ou le débit cumulés ;
//! - ce qui **reste** : un niveau. Sa baisse est la consommation, sa hausse un remplissage.
//!
//! Les totaux sont rangés dans la base d'historique, par heure (3 jours) et par jour (13 mois),
//! avec leur coût au tarif du moment. Un index lu après une coupure rattrape ce qui a manqué.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveTime, TimeZone, Timelike, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Core;
use crate::i18n;
use crate::model::{Attributes, Category, Domain, EntityMeta, EntityView};
use crate::notify::{Level, NotifyRequest};

pub const KEY: &str = "usage";
pub const INTEGRATION: &str = "usage";
const MAX_LINES: usize = 40;
const TICK: Duration = Duration::from_secs(60);
/// Écriture sur la carte : toutes les 5 minutes, et à l'arrêt.
const WRITE_EVERY: i64 = 300;
/// Une valeur en direct plus vieille que ça ne se cumule plus.
const LIVE: i64 = 2 * 3600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Le compteur d'électricité.
    Grid,
    Solar,
    Battery,
    /// Une prise ou un appareil suivi.
    Device,
    Water,
    /// Eau de récupération.
    Rain,
    Fuel,
    /// Gaz de ville.
    Gas,
    /// Gaz en bouteille ou en citerne.
    Bottle,
}

impl Kind {
    pub fn electric(self) -> bool {
        matches!(
            self,
            Kind::Grid | Kind::Solar | Kind::Battery | Kind::Device
        )
    }

    /// L'unité des quantités gardées.
    pub fn unit(self) -> &'static str {
        match self {
            k if k.electric() => "kWh",
            Kind::Gas => "m³",
            Kind::Bottle => "kg",
            _ => "L",
        }
    }

    /// Ce qui se remplit : le niveau est la mesure principale.
    pub fn tank(self) -> bool {
        matches!(self, Kind::Rain | Kind::Fuel | Kind::Bottle)
    }

    /// Le plus qui puisse passer en une heure, pour écarter un index devenu fou.
    fn most_per_hour(self) -> f64 {
        match self {
            k if k.electric() => 120.0,
            Kind::Gas => 30.0,
            Kind::Bottle => 20.0,
            _ => 20_000.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub entity: String,
    /// « Heures creuses » : quand le compteur a plusieurs index.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// Son prix à lui ; absent : le tarif de la ligne.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// Même section du bas en haut (cuve droite, cubique, cylindre debout).
    #[default]
    Upright,
    /// Cylindre couché.
    Lying,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tank {
    /// Litres, ou kilos pour une bouteille.
    pub capacity: f64,
    /// Hauteur intérieure, en cm : pour un capteur qui mesure une hauteur.
    pub height: f64,
    pub shape: Shape,
    /// Le capteur est en haut et mesure le vide (ultrasons), à cette distance du « plein ».
    pub from_top: bool,
    pub gap: f64,
    /// Poids à vide, en kg : pour une balance sous une bouteille.
    pub tare: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    #[serde(default)]
    pub id: String,
    pub kind: Kind,
    pub name: String,
    /// Puissance (W, VA) ou débit (L/min) en direct.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub index: Vec<Index>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tank: Option<Tank>,
    /// Prix : par kWh, m³ (eau, gaz), litre (fioul) ou kilo (bouteille).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<f64>,
    /// Prix en heures creuses, et leurs plages : « 22:30-06:30 ».
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off_price: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub off_hours: Vec<String>,
    /// Prévenir quand il reste moins que ce pourcentage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low_at: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub currency: String,
    pub lines: Vec<Line>,
    pub shortcut: bool,
    /// Appareils reconnus dont l'utilisateur ne veut pas.
    pub ignored: BTreeSet<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            currency: "€".into(),
            lines: Vec::new(),
            shortcut: true,
            ignored: BTreeSet::new(),
        }
    }
}

fn range(s: &str) -> Option<(NaiveTime, NaiveTime)> {
    let (a, b) = s.split_once('-')?;
    let t = |x: &str| NaiveTime::parse_from_str(x.trim(), "%H:%M").ok();
    Some((t(a)?, t(b)?))
}

fn positive(v: &mut Option<f64>) {
    *v = v.filter(|x| x.is_finite() && (0.0..=100_000.0).contains(x));
}

impl Config {
    pub fn validate(mut self) -> Result<Self, String> {
        self.currency = self.currency.trim().chars().take(4).collect();
        if self.currency.is_empty() {
            self.currency = "€".into();
        }
        if self.lines.len() > MAX_LINES {
            return Err(format!("{MAX_LINES} lignes au plus"));
        }
        let mut seen = BTreeSet::new();
        for l in &mut self.lines {
            l.name = l.name.trim().chars().take(40).collect();
            if l.name.is_empty() {
                return Err("chaque ligne doit avoir un nom".into());
            }
            let empty = |s: &Option<String>| s.as_deref().is_none_or(|s| s.trim().is_empty());
            if empty(&l.power) {
                l.power = None;
            }
            if empty(&l.level) {
                l.level = None;
            }
            l.index.retain(|i| !i.entity.trim().is_empty());
            l.index.truncate(12);
            for i in &mut l.index {
                i.label = i.label.trim().chars().take(30).collect();
                positive(&mut i.price);
            }
            if l.power.is_none() && l.index.is_empty() && l.level.is_none() {
                return Err(format!("« {} » : choisissez au moins un capteur", l.name));
            }
            if let Some(t) = &mut l.tank {
                for v in [&mut t.capacity, &mut t.height, &mut t.gap, &mut t.tare] {
                    if !v.is_finite() || *v < 0.0 {
                        *v = 0.0;
                    }
                }
            }
            positive(&mut l.price);
            positive(&mut l.off_price);
            l.off_hours.truncate(6);
            if let Some(bad) = l.off_hours.iter().find(|h| range(h).is_none()) {
                return Err(format!(
                    "plage d'heures creuses illisible : {bad} (attendu 22:30-06:30)"
                ));
            }
            l.low_at = l.low_at.map(|v| v.clamp(1.0, 90.0));
            // L'identifiant donne son nom aux capteurs et aux totaux : il ne change plus.
            let base = match crate::model::slugify(&l.id) {
                s if s.is_empty() => crate::model::slugify(&l.name),
                s => s,
            };
            let base: String = if base.is_empty() {
                "ligne".into()
            } else {
                base
            };
            let base: String = base.chars().take(40).collect();
            let mut id = base.clone();
            let mut n = 2;
            while !seen.insert(id.clone()) {
                id = format!("{base}_{n}");
                n += 1;
            }
            l.id = id;
        }
        self.ignored = self.ignored.into_iter().take(50).collect();
        Ok(self)
    }
}

pub fn config(core: &Core) -> Config {
    core.settings
        .get::<Config>(KEY)
        .and_then(|c| c.validate().ok())
        .unwrap_or_default()
}

// ---- Lire les capteurs -----------------------------------------------------------------

fn unit_of(e: &EntityView) -> String {
    e.meta
        .capabilities
        .get("unit")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase()
        .replace('³', "3")
}

/// La valeur d'un capteur joignable. -32768 et 65535 : « rien » dans beaucoup de modules Zigbee.
fn value_of(e: &EntityView) -> Option<(f64, i64)> {
    let s = e.state.as_ref().filter(|s| s.available)?;
    let v = s.value.as_f64()?;
    if !v.is_finite() || v == -32768.0 || v == -2_147_483_648.0 {
        return None;
    }
    Some((v, s.last_seen.unwrap_or(s.last_updated).timestamp()))
}

/// Un index, dans l'unité gardée pour ce type de ligne.
pub fn index_to(kind: Kind, v: f64, unit: &str) -> Option<f64> {
    let litres = match unit {
        "l" => Some(1.0),
        "m3" => Some(1000.0),
        "gal" => Some(3.785_411_784),
        "ft3" => Some(28.316_846_592),
        _ => None,
    };
    let f = match kind {
        k if k.electric() => match unit {
            "kwh" => 1.0,
            "wh" => 0.001,
            "mwh" => 1000.0,
            _ => return None,
        },
        Kind::Gas => litres? / 1000.0,
        Kind::Bottle => match unit {
            "kg" => 1.0,
            _ => return None,
        },
        _ => litres?,
    };
    Some(v * f)
}

/// Une mesure en direct : watts, ou litres par minute.
pub fn power_to(kind: Kind, v: f64, unit: &str) -> Option<f64> {
    let f = if kind.electric() {
        match unit {
            "w" | "va" => 1.0,
            "kw" | "kva" => 1000.0,
            _ => return None,
        }
    } else {
        match unit {
            "l/min" => 1.0,
            "l/h" => 1.0 / 60.0,
            "m3/h" => 1000.0 / 60.0,
            "gal/min" | "gpm" => 3.785_411_784,
            _ => return None,
        }
    };
    Some(v * f)
}

/// Ce qui reste dans une cuve : (quantité, pourcentage).
pub fn remaining(tank: &Tank, v: f64, unit: &str) -> Option<(Option<f64>, Option<f64>)> {
    let cap = (tank.capacity > 0.0).then_some(tank.capacity);
    let of = |share: f64| {
        let s = share.clamp(0.0, 1.0);
        (cap.map(|c| c * s), Some(s * 100.0))
    };
    let amount = |a: f64| {
        let a = a.max(0.0);
        (Some(a), cap.map(|c| (a / c * 100.0).min(100.0)))
    };
    let cm = match unit {
        "cm" => Some(v),
        "mm" => Some(v / 10.0),
        "m" => Some(v * 100.0),
        "in" => Some(v * 2.54),
        _ => None,
    };
    Some(match unit {
        "%" => of(v / 100.0),
        "l" => amount(v),
        "m3" => amount(v * 1000.0),
        "gal" => amount(v * 3.785_411_784),
        "kg" => amount(v - tank.tare),
        "g" => amount(v / 1000.0 - tank.tare),
        _ => {
            let h = cm?;
            if tank.height <= 0.0 {
                return None;
            }
            let full = if tank.from_top {
                tank.height + tank.gap - h
            } else {
                h
            };
            of(share(tank.shape, full / tank.height))
        }
    })
}

/// La part du volume sous une hauteur relative (0 à 1).
fn share(shape: Shape, h: f64) -> f64 {
    let h = h.clamp(0.0, 1.0);
    match shape {
        Shape::Upright => h,
        // L'aire du segment de cercle, rapportée au cercle entier.
        Shape::Lying => {
            let d = 1.0 - 2.0 * h;
            (d.acos() - d * (1.0 - d * d).sqrt()) / std::f64::consts::PI
        }
    }
}

// ---- Les prix --------------------------------------------------------------------------

impl Line {
    fn off(&self, t: NaiveTime) -> bool {
        self.off_hours
            .iter()
            .filter_map(|h| range(h))
            .any(|(a, b)| {
                if a <= b {
                    (a..b).contains(&t)
                } else {
                    t >= a || t < b
                }
            })
    }

    /// Le prix d'une unité gardée, à cette heure-là.
    fn price_at(&self, own: Option<f64>, t: NaiveTime) -> Option<f64> {
        let p = own.or_else(|| self.off_price.filter(|_| self.off(t)).or(self.price))?;
        // L'eau se paie au m³ et se compte en litres.
        Some(if self.kind == Kind::Water {
            p / 1000.0
        } else {
            p
        })
    }
}

// ---- Compter ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Last {
    v: f64,
    t: i64,
    /// Lectures de suite qui ne collent pas (index en baisse, bond impossible).
    #[serde(default)]
    odd: u8,
}

/// Gardé dans `usage.json` : le dernier index lu, pour rattraper après une coupure.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    index: HashMap<String, Last>,
    /// Le niveau d'où l'on compte la prochaine baisse.
    level: HashMap<String, f64>,
    filled: HashMap<String, i64>,
    low: BTreeSet<String>,
}

type Sums = BTreeMap<(String, i64), (f64, f64)>;

#[derive(Default)]
struct Inner {
    kept: Kept,
    /// Totaux pas encore écrits : (ligne, début de l'heure) → (quantité, coût).
    pending: Sums,
    written: i64,
    ticked: i64,
}

pub struct Usage {
    inner: Mutex<Inner>,
    path: PathBuf,
}

fn hour_of(t: i64) -> i64 {
    t.div_euclid(3600) * 3600
}

fn local(t: i64) -> DateTime<Local> {
    Local
        .timestamp_opt(t, 0)
        .single()
        .unwrap_or_else(Local::now)
}

impl Inner {
    /// Ajoute une quantité passée entre deux instants, répartie sur les heures.
    fn add(&mut self, line: &Line, own: Option<f64>, from: i64, to: i64, amount: f64) {
        if amount <= 0.0 {
            return;
        }
        let from = from.clamp(to - 31 * 24 * 3600, to);
        let mut t = from;
        loop {
            let end = (hour_of(t) + 3600).min(to);
            let part = if to > from {
                amount * (end - t) as f64 / (to - from) as f64
            } else {
                amount
            };
            let cost = line
                .price_at(own, local(t).time())
                .map_or(0.0, |p| p * part);
            let e = self
                .pending
                .entry((line.id.clone(), hour_of(t)))
                .or_default();
            e.0 += part;
            e.1 += cost;
            if end >= to {
                break;
            }
            t = end;
        }
    }

    /// Un nouvel index : ce qui est passé depuis le précédent.
    fn meter(&mut self, line: &Line, i: &Index, v: f64, now: i64) {
        // Clé par ligne : le même capteur peut servir à deux lignes.
        let key = format!("{}|{}", line.id, i.entity);
        let Some(last) = self.kept.index.get(&key).copied() else {
            self.kept.index.insert(key, Last { v, t: now, odd: 0 });
            return;
        };
        let delta = v - last.v;
        let hours = ((now - last.t) as f64 / 3600.0).max(0.25);
        if delta < 0.0 || delta > line.kind.most_per_hour() * hours {
            // Un module qui redémarre envoie souvent 0 une fois. Un compteur changé, lui, insiste.
            let odd = last.odd + 1;
            let next = if odd >= 5 {
                Last { v, t: now, odd: 0 }
            } else {
                Last { odd, ..last }
            };
            self.kept.index.insert(key, next);
            return;
        }
        if delta > 0.0 {
            self.add(line, i.price, last.t, now, delta);
        }
        // Sans mouvement, l'heure avance aussi : la prochaine hausse date d'après.
        self.kept.index.insert(key, Last { v, t: now, odd: 0 });
    }

    /// Un nouveau niveau : une baisse est une consommation, une vraie hausse un remplissage.
    fn tank(&mut self, line: &Line, amount: f64, count: bool, now: i64) {
        let cap = line.tank.map_or(0.0, |t| t.capacity);
        // Le niveau ondule (température, clapot) : on attend 1 % de la cuve.
        let noise = if cap > 0.0 { cap * 0.01 } else { 1.0 };
        let Some(from) = self.kept.level.get(&line.id).copied() else {
            self.kept.level.insert(line.id.clone(), amount);
            return;
        };
        if amount < from - noise {
            if count {
                self.add(line, None, now, now, from - amount);
            }
            self.kept.level.insert(line.id.clone(), amount);
        } else if amount > from + noise {
            if amount > from + noise * 5.0 {
                self.kept.filled.insert(line.id.clone(), now);
            }
            self.kept.level.insert(line.id.clone(), amount);
        }
    }
}

/// L'état d'une ligne à cet instant.
#[derive(Debug, Clone, Default, Serialize)]
struct Live {
    #[serde(skip_serializing_if = "Option::is_none")]
    power: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    left: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    percent: Option<f64>,
    /// Un de ses capteurs ne répond plus.
    silent: bool,
}

impl Usage {
    pub fn open(data_dir: &Path) -> Arc<Self> {
        let path = data_dir.join("usage.json");
        let kept = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Arc::new(Usage {
            inner: Mutex::new(Inner {
                kept,
                ..Default::default()
            }),
            path,
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Une lecture de toutes les lignes. `get` donne une entité par son nom.
    fn tick(
        &self,
        cfg: &Config,
        get: &dyn Fn(&str) -> Option<EntityView>,
        now: i64,
    ) -> HashMap<String, Live> {
        let mut inner = self.lock();
        let since = now - inner.ticked;
        inner.ticked = now;
        let mut out = HashMap::new();
        for l in &cfg.lines {
            let mut live = Live::default();
            let mut counted = false;
            for i in &l.index {
                let read = get(&i.entity).and_then(|e| {
                    let (v, _) = value_of(&e)?;
                    index_to(l.kind, v, &unit_of(&e))
                });
                counted = true;
                match read {
                    Some(v) => inner.meter(l, i, v, now),
                    None => live.silent = true,
                }
            }
            if let Some(id) = &l.power {
                let read = get(id).and_then(|e| {
                    let (v, seen) = value_of(&e)?;
                    let u = unit_of(&e);
                    Some((power_to(l.kind, v, &u)?, seen, u))
                });
                match read {
                    Some((v, seen, u)) => {
                        live.power = Some(v);
                        live.unit = Some(
                            match (l.kind.electric(), u.as_str()) {
                                (true, "va" | "kva") => "VA",
                                (true, _) => "W",
                                _ => "L/min",
                            }
                            .into(),
                        );
                        // Sans index, on cumule ; jamais à travers une coupure.
                        if !counted && (1..=300).contains(&since) && now - seen < LIVE {
                            let amount = if l.kind.electric() {
                                v.max(0.0) / 1000.0 * since as f64 / 3600.0
                            } else {
                                let litres = v.max(0.0) * since as f64 / 60.0;
                                if l.kind == Kind::Gas {
                                    litres / 1000.0
                                } else {
                                    litres
                                }
                            };
                            inner.add(l, None, now - since, now, amount);
                        }
                        counted = true;
                    }
                    None => live.silent = true,
                }
            }
            if let Some(id) = &l.level {
                let tank = l.tank.unwrap_or_default();
                let read = get(id).and_then(|e| {
                    let (v, _) = value_of(&e)?;
                    remaining(&tank, v, &unit_of(&e))
                });
                match read {
                    Some((left, percent)) => {
                        live.left = left;
                        live.percent = percent;
                        if let Some(a) = left {
                            inner.tank(l, a, !counted, now);
                        }
                    }
                    None => live.silent = true,
                }
            }
            out.insert(l.id.clone(), live);
        }
        out
    }

    /// Une ligne supprimée : ses totaux, son index et son niveau partent avec elle.
    pub fn forget(&self, core: &Core, line: &str) {
        {
            let mut i = self.lock();
            i.pending.retain(|(l, _), _| l != line);
            let prefix = format!("{line}|");
            i.kept.index.retain(|k, _| !k.starts_with(&prefix));
            i.kept.level.remove(line);
            i.kept.filled.remove(line);
            i.kept.low.remove(line);
        }
        core.history.forget_usage(line);
    }

    /// Écrit les totaux en attente et les derniers index.
    fn write(&self, core: &Core, now: i64) {
        let (sums, kept) = {
            let mut i = self.lock();
            i.written = now;
            (std::mem::take(&mut i.pending), serde_json::to_vec(&i.kept))
        };
        let rows: Vec<(String, i64, String, f64, f64)> = sums
            .into_iter()
            .map(|((l, h), (a, c))| (l, h, local(h).format("%Y-%m-%d").to_string(), a, c))
            .collect();
        core.history.add_usage(&rows);
        if let Ok(bytes) = kept {
            let tmp = self.path.with_extension("json.tmp");
            let done = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, &self.path));
            if let Err(e) = done {
                tracing::warn!("consommations : {e}");
            }
        }
    }
}

/// À l'arrêt de Heim.
pub fn flush(core: &Core) {
    core.usage.write(core, Utc::now().timestamp());
}

async fn entities(core: &Core, cfg: &Config) -> HashMap<String, EntityView> {
    let mut out = HashMap::new();
    // Copiés avant d'attendre le registre.
    let ids: BTreeSet<String> = cfg
        .lines
        .iter()
        .flat_map(|l| {
            l.power
                .iter()
                .chain(l.level.iter())
                .cloned()
                .chain(l.index.iter().map(|i| i.entity.clone()))
        })
        .collect();
    for id in ids {
        if let Some(e) = core.registry.get(&id).await {
            out.insert(id, e);
        }
    }
    out
}

// ---- Ce que lit l'interface --------------------------------------------------------------

#[derive(Default)]
struct Totals {
    /// Jour → (quantité, coût).
    days: BTreeMap<String, (f64, f64)>,
    hours: BTreeMap<i64, (f64, f64)>,
}

fn totals(core: &Core) -> HashMap<String, Totals> {
    let mut out: HashMap<String, Totals> = HashMap::new();
    let (days, hours) = core.history.usage();
    for (l, d, a, c) in days {
        out.entry(l).or_default().days.insert(d, (a, c));
    }
    for (l, h, a, c) in hours {
        out.entry(l).or_default().hours.insert(h, (a, c));
    }
    // Ce qui n'est pas encore écrit compte aussi.
    for ((l, h), (a, c)) in &core.usage.lock().pending {
        let t = out.entry(l.clone()).or_default();
        let d = t
            .days
            .entry(local(*h).format("%Y-%m-%d").to_string())
            .or_default();
        d.0 += a;
        d.1 += c;
        let x = t.hours.entry(*h).or_default();
        x.0 += a;
        x.1 += c;
    }
    out
}

fn sum_prefix(t: &Totals, prefix: &str) -> (f64, f64) {
    t.days
        .range(prefix.to_string()..)
        .take_while(|(d, _)| d.starts_with(prefix))
        .fold((0.0, 0.0), |s, (_, v)| (s.0 + v.0, s.1 + v.1))
}

/// Jours qu'il reste, au rythme des deux dernières semaines (après trois jours de recul).
fn days_left(t: &Totals, left: f64, today: NaiveDate) -> Option<u32> {
    let from = (today - chrono::Days::new(14))
        .format("%Y-%m-%d")
        .to_string();
    let end = today.format("%Y-%m-%d").to_string();
    let first = t.days.keys().next()?;
    let known = (today - NaiveDate::parse_from_str(first.max(&from), "%Y-%m-%d").ok()?).num_days();
    if known < 3 {
        return None;
    }
    let used: f64 = t.days.range(from..end).map(|(_, v)| v.0).sum();
    (used > 0.0).then(|| (left / (used / known as f64)).min(9999.0) as u32)
}

pub async fn view(core: &Core) -> Value {
    let cfg = config(core);
    let all = entities(core, &cfg).await;
    let live = read_only(&cfg, &|id| all.get(id).cloned());
    let c = core.clone();
    let totals = tokio::task::spawn_blocking(move || totals(&c))
        .await
        .unwrap_or_default();
    let now = Local::now();
    let today = now.date_naive();
    let day = |n: u64| {
        (today - chrono::Days::new(n))
            .format("%Y-%m-%d")
            .to_string()
    };
    let month = |back: u32| {
        let m = today.year() * 12 + today.month0() as i32 - back as i32;
        format!("{:04}-{:02}", m.div_euclid(12), m.rem_euclid(12) + 1)
    };
    let none = Totals::default();
    let pair = |v: (f64, f64)| json!([round(v.0), round(v.1)]);
    let midnight = now
        .with_time(NaiveTime::MIN)
        .single()
        .unwrap_or(now)
        .timestamp();
    let filled = core.usage.lock().kept.filled.clone();
    let lines: Vec<Value> = cfg
        .lines
        .iter()
        .map(|l| {
            let t = totals.get(&l.id).unwrap_or(&none);
            let at = |d: &str| t.days.get(d).copied().unwrap_or_default();
            let lv = live.get(&l.id).cloned().unwrap_or_default();
            json!({
                "id": l.id, "kind": l.kind, "name": l.name, "unit": l.kind.unit(),
                "live": lv,
                "power_entity": l.power,
                "today": pair(at(&day(0))), "yesterday": pair(at(&day(1))),
                "month": pair(sum_prefix(t, &month(0))), "last_month": pair(sum_prefix(t, &month(1))),
                "priced": l.price.is_some() || l.index.iter().any(|i| i.price.is_some()),
                "capacity": l.tank.map(|t| t.capacity).filter(|c| *c > 0.0),
                "low_at": l.low_at,
                "filled": filled.get(&l.id),
                "days_left": lv.left.and_then(|v| days_left(t, v, today)),
                "hours": (0..24).map(|h| pair(t.hours.get(&hour_of(midnight + h * 3600)).copied().unwrap_or_default())).collect::<Vec<_>>(),
                "days": (0..31).rev().map(|n| { let d = day(n); json!({ "d": d, "v": pair(at(&d)) }) }).collect::<Vec<_>>(),
                "months": (0..12).rev().map(|n| { let m = month(n); json!({ "d": m, "v": pair(sum_prefix(t, &m)) }) }).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "currency": cfg.currency,
        "shortcut": cfg.shortcut,
        "lines": lines,
        "found": suggest(&cfg, &core.registry.snapshot().await).len(),
    })
}

fn round(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// Les valeurs du moment, sans rien compter.
fn read_only(cfg: &Config, get: &dyn Fn(&str) -> Option<EntityView>) -> HashMap<String, Live> {
    let u = Usage {
        inner: Mutex::default(),
        path: PathBuf::new(),
    };
    u.tick(cfg, get, 0)
}

// ---- Les appareils reconnus ----------------------------------------------------------------

/// Un module que Heim sait brancher tout seul. En ajouter un : son modèle, et la fin du nom de
/// ses capteurs (la propriété de Zigbee2MQTT).
struct Known {
    model: &'static str,
    kind: Kind,
    power: &'static [&'static str],
    total: &'static str,
    /// Les index par période tarifaire, s'il en a.
    tiers: &'static [&'static str],
}

const KNOWN: &[Known] = &[Known {
    // LiXee ZLinky : le compteur Linky en Zigbee.
    model: "zlinky_tic",
    kind: Kind::Grid,
    power: &["active_power", "apparent_power"],
    total: "current_summ_delivered",
    tiers: &[
        "current_tier1_summ_delivered",
        "current_tier2_summ_delivered",
        "current_tier3_summ_delivered",
        "current_tier4_summ_delivered",
        "current_tier5_summ_delivered",
        "current_tier6_summ_delivered",
    ],
}];

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    pub device: String,
    pub name: String,
    pub model: String,
    pub line: Line,
}

/// Les périodes d'un Linky, dans l'ordre de ses index.
fn tier_labels(tariff: &str, n: usize) -> Vec<String> {
    let t = tariff.to_uppercase();
    let names: &[&str] = if t.starts_with("BBR") || t.contains("TEMPO") {
        &[
            "Bleu, heures creuses",
            "Bleu, heures pleines",
            "Blanc, heures creuses",
            "Blanc, heures pleines",
            "Rouge, heures creuses",
            "Rouge, heures pleines",
        ]
    } else if t.starts_with("HC") || t.contains("CREUSE") {
        &["Heures creuses", "Heures pleines"]
    } else if t.starts_with("EJP") {
        &["Heures normales", "Heures de pointe"]
    } else {
        &[]
    };
    (0..n)
        .map(|i| {
            names.get(i).map_or_else(
                || format!("Index {}", i + 1),
                |s| i18n::tr(&i18n::house_lang(), s).into_owned(),
            )
        })
        .collect()
}

/// Les modules reconnus dans la maison et pas encore utilisés, prêts à ajouter.
pub fn suggest(cfg: &Config, all: &[EntityView]) -> Vec<Found> {
    let used: BTreeSet<&str> = cfg
        .lines
        .iter()
        .flat_map(|l| {
            l.power
                .iter()
                .chain(l.index.iter().map(|i| &i.entity))
                .map(String::as_str)
        })
        .collect();
    let mut devices: BTreeMap<&str, Vec<&EntityView>> = BTreeMap::new();
    for e in all {
        if let Some(d) = &e.meta.device_id {
            devices.entry(d).or_default().push(e);
        }
    }
    let mut out = Vec::new();
    for (device, list) in devices {
        let cap = |k: &str| {
            list.iter()
                .find_map(|e| e.meta.capabilities.get(k).and_then(Value::as_str))
                .unwrap_or("")
        };
        let model = cap("model");
        let Some(k) = KNOWN
            .iter()
            .find(|k| model.to_lowercase().starts_with(k.model))
        else {
            continue;
        };
        if cfg.ignored.contains(device)
            || list
                .iter()
                .any(|e| used.contains(e.meta.entity_id.as_str()))
        {
            continue;
        }
        let find = |p: &str| {
            list.iter()
                .find(|e| e.meta.entity_id.ends_with(&format!("_{p}")))
                .copied()
        };
        let alive = |e: &&EntityView| value_of(e).is_some();
        let power = k
            .power
            .iter()
            .find_map(|p| find(p).filter(alive))
            .map(|e| e.meta.entity_id.clone());
        // Seuls les index qui ont déjà tourné : un contrat en base laisse les autres à zéro.
        let tiers: Vec<&EntityView> = k
            .tiers
            .iter()
            .filter_map(|t| find(t).filter(|e| value_of(e).is_some_and(|(v, _)| v > 0.0)))
            .collect();
        let tariff = list
            .iter()
            .find(|e| e.meta.entity_id.ends_with("_current_tarif"))
            .and_then(|e| e.state.as_ref()?.value.as_str().map(str::to_string))
            .unwrap_or_default();
        let index = if tiers.len() > 1 {
            let labels = tier_labels(&tariff, tiers.len());
            tiers
                .iter()
                .zip(labels)
                .map(|(e, label)| Index {
                    entity: e.meta.entity_id.clone(),
                    label,
                    price: None,
                })
                .collect()
        } else {
            find(k.total)
                .filter(|e| value_of(e).is_some_and(|(v, _)| v > 0.0))
                .or(tiers.first().copied())
                .map(|e| {
                    vec![Index {
                        entity: e.meta.entity_id.clone(),
                        label: String::new(),
                        price: None,
                    }]
                })
                .unwrap_or_default()
        };
        // Le module vient d'arriver : rien à lier encore, on le proposera dans un instant.
        if power.is_none() && index.is_empty() {
            continue;
        }
        let name = match cap("device_name") {
            "" => model.to_string(),
            n => n.to_string(),
        };
        out.push(Found {
            device: device.into(),
            model: model.into(),
            line: Line {
                id: "compteur".into(),
                kind: k.kind,
                name: i18n::tr(&i18n::house_lang(), "Compteur").into_owned(),
                power,
                index,
                level: None,
                tank: None,
                price: None,
                off_price: None,
                off_hours: Vec::new(),
                low_at: None,
            },
            name,
        });
    }
    out
}

// ---- La tâche --------------------------------------------------------------------------------

/// Les capteurs `usage_*` : pour les automatismes et les tuiles ordinaires.
async fn publish(core: &Core, cfg: &Config, live: &HashMap<String, Live>) {
    let c = core.clone();
    let sums = tokio::task::spawn_blocking(move || totals(&c))
        .await
        .unwrap_or_default();
    let today = Local::now().format("%Y-%m-%d").to_string();
    let lang = i18n::house_lang();
    let mut keep = BTreeSet::new();
    for l in &cfg.lines {
        let (amount, cost) = sums
            .get(&l.id)
            .and_then(|t| t.days.get(&today))
            .copied()
            .unwrap_or_default();
        let lv = live.get(&l.id);
        let mut list: Vec<(String, String, &str, String, Value, bool)> = vec![(
            format!("sensor.usage_{}_today", l.id),
            format!("{} aujourd'hui", l.name),
            "usage",
            l.kind.unit().into(),
            json!((amount * 100.0).round() / 100.0),
            true,
        )];
        if l.price.is_some() || l.index.iter().any(|i| i.price.is_some()) {
            list.push((
                format!("sensor.usage_{}_cost", l.id),
                format!("{}, coût du jour", l.name),
                "usage",
                cfg.currency.clone(),
                json!((cost * 100.0).round() / 100.0),
                true,
            ));
        }
        if l.level.is_some() {
            let p = lv.and_then(|v| v.percent);
            list.push((
                format!("sensor.usage_{}_left", l.id),
                format!("{}, niveau", l.name),
                "level",
                "%".into(),
                json!(p.map(f64::round)),
                p.is_some(),
            ));
        }
        for (id, name, kind, unit, value, ok) in list {
            keep.insert(id.clone());
            let name = i18n::tr(&lang, &name).into_owned();
            let known = core.registry.get(&id).await;
            let same = known.as_ref().is_some_and(|e| {
                (e.meta.name == name || e.meta.user_edited)
                    && e.meta.capabilities.get("unit").and_then(Value::as_str) == Some(&unit)
            });
            if !same {
                let mut caps = Attributes::new();
                caps.insert("device_name".into(), json!(l.name));
                caps.insert("kind".into(), json!(kind));
                caps.insert("unit".into(), json!(unit));
                caps.insert("model".into(), json!("Heim"));
                core.registry
                    .upsert(EntityMeta {
                        entity_id: id.clone(),
                        domain: Domain::Sensor,
                        name,
                        integration: INTEGRATION.into(),
                        device_id: Some(format!("usage:{}", l.id)),
                        room: None,
                        plan: None,
                        capabilities: caps,
                        user_edited: false,
                        category: Category::Primary,
                        hidden: false,
                    })
                    .await;
            }
            if ok {
                core.registry
                    .report(id, value, Attributes::new(), true)
                    .await;
            } else {
                core.registry.set_available(id, false).await;
            }
        }
    }
    for e in core.registry.snapshot().await {
        if e.meta.integration == INTEGRATION && !keep.contains(&e.meta.entity_id) {
            core.registry.remove(&e.meta.entity_id).await;
        }
    }
}

/// « Il reste 12 % » : une fois, jusqu'au remplissage.
fn warn_low(core: &Core, cfg: &Config, live: &HashMap<String, Live>) {
    for l in &cfg.lines {
        let (Some(at), Some(p)) = (l.low_at, live.get(&l.id).and_then(|v| v.percent)) else {
            continue;
        };
        let new = {
            let low = &mut core.usage.lock().kept.low;
            if p > at + 10.0 {
                low.remove(&l.id);
            }
            p <= at && low.insert(l.id.clone())
        };
        if new {
            let _ = core.notify.send(NotifyRequest {
                title: Some("Niveau bas".into()),
                message: format!("{} : il reste {} %.", l.name, p.round()),
                level: Level::Info,
                kind: Some(crate::center::Kind::Energy),
                key: Some(format!("usage.low.{}", l.id)),
                open: Some("#eau".into()),
                action: Some(json!({ "open": "#eau" })),
                ..Default::default()
            });
        }
    }
}

pub fn spawn(core: Core) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Les capteurs reprennent leur dernier état connu au démarrage : on attend les vrais.
        tokio::time::sleep(Duration::from_secs(20)).await;
        let mut shown = (0u32, String::new());
        loop {
            tick.tick().await;
            let cfg = config(&core);
            if cfg.lines.is_empty() && shown.1.is_empty() {
                continue;
            }
            let all = entities(&core, &cfg).await;
            let now = Utc::now().timestamp();
            let live = core.usage.tick(&cfg, &|id| all.get(id).cloned(), now);
            publish(&core, &cfg, &live).await;
            warn_low(&core, &cfg, &live);
            if now - core.usage.lock().written >= WRITE_EVERY {
                let c = core.clone();
                let _ = tokio::task::spawn_blocking(move || c.usage.write(&c, now)).await;
                // Les écrans ouverts relisent leurs totaux au même rythme.
                core.settings.touch("usage.totals");
            }
            shown = (Local::now().minute(), cfg.currency);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::State;

    fn sensor(id: &str, v: Value, unit: &str) -> EntityView {
        let mut caps = Attributes::new();
        caps.insert("unit".into(), json!(unit));
        caps.insert("model".into(), json!("ZLinky_TIC"));
        EntityView {
            meta: EntityMeta {
                entity_id: id.into(),
                domain: Domain::Sensor,
                name: id.into(),
                integration: "zigbee2mqtt".into(),
                device_id: Some("z:1".into()),
                room: None,
                plan: None,
                capabilities: caps,
                user_edited: false,
                category: Category::Primary,
                hidden: false,
            },
            state: Some(State {
                last_seen: Utc.timestamp_opt(noon(), 0).single(),
                ..State::new(v, Attributes::new(), true)
            }),
            desired: None,
        }
    }

    fn line(v: Value) -> Line {
        serde_json::from_value(v).unwrap()
    }

    fn total(u: &Usage) -> (f64, f64) {
        u.lock()
            .pending
            .values()
            .fold((0.0, 0.0), |s, v| (s.0 + v.0, s.1 + v.1))
    }

    fn fresh() -> Usage {
        Usage {
            inner: Mutex::default(),
            path: PathBuf::new(),
        }
    }

    /// Midi, heure locale : loin d'un changement de jour.
    fn noon() -> i64 {
        Local
            .with_ymd_and_hms(2027, 1, 2, 12, 0, 0)
            .unwrap()
            .timestamp()
    }

    #[test]
    fn a_meter_counts_catches_up_and_ignores_glitches() {
        let u = fresh();
        let cfg = Config {
            lines: vec![line(
                json!({"id": "m", "kind": "grid", "name": "M", "price": 0.2,
                "index": [{"entity": "sensor.i"}]}),
            )],
            ..Default::default()
        };
        let t = noon();
        let read = |v: f64, at: i64| {
            u.tick(&cfg, &|_| Some(sensor("sensor.i", json!(v), "kWh")), at);
        };
        read(1000.0, t);
        assert_eq!(
            total(&u).0,
            0.0,
            "le premier index n'est pas une consommation"
        );
        read(1000.5, t + 60);
        read(0.0, t + 120);
        read(1000.5, t + 180);
        assert!(
            (total(&u).0 - 0.5).abs() < 1e-9,
            "un zéro passager ne compte pas"
        );
        // Heim éteint trois heures : rattrapé, et réparti sur les heures.
        read(1006.5, t + 180 + 3 * 3600);
        let (kwh, cost) = total(&u);
        assert!((kwh - 6.5).abs() < 1e-9 && (cost - 1.3).abs() < 1e-9);
        assert!(u.lock().pending.len() >= 4);
        // Compteur remplacé : on repart de lui, sans rien inventer.
        for i in 0..8 {
            read(3.0, t + 20_000 + i * 60);
        }
        read(4.0, t + 21_000);
        assert!((total(&u).0 - 7.5).abs() < 1e-9);
    }

    #[test]
    fn power_is_summed_only_without_an_index_and_off_peak_is_cheaper() {
        let u = fresh();
        let mut l = line(
            json!({"id": "p", "kind": "device", "name": "P", "power": "sensor.w",
            "price": 0.3, "off_price": 0.1, "off_hours": ["11:00-12:01"]}),
        );
        let cfg = Config {
            lines: vec![l.clone()],
            ..Default::default()
        };
        let get = |_: &str| Some(sensor("sensor.w", json!(1200.0), "W"));
        let t = noon();
        let live = u.tick(&cfg, &get, t);
        assert_eq!(live["p"].power, Some(1200.0));
        u.tick(&cfg, &get, t + 60);
        assert!((total(&u).0 - 0.02).abs() < 1e-9 && (total(&u).1 - 0.002).abs() < 1e-9);
        // Une heure de silence de Heim : on ne sait pas, on n'invente pas.
        u.tick(&cfg, &get, t + 3700);
        assert!((total(&u).0 - 0.02).abs() < 1e-9);
        l.off_hours = vec!["22:30-06:30".into()];
        let at = |h, m| NaiveTime::from_hms_opt(h, m, 0).unwrap();
        assert!(l.off(at(23, 0)) && l.off(at(6, 29)) && !l.off(at(6, 30)) && !l.off(at(12, 0)));
    }

    #[test]
    fn tanks() {
        let t = |v: Value| -> Tank { serde_json::from_value(v).unwrap() };
        let up = t(json!({"capacity": 1000, "height": 100}));
        assert_eq!(
            remaining(&up, 25.0, "cm").unwrap(),
            (Some(250.0), Some(25.0))
        );
        assert_eq!(remaining(&up, 0.25, "m").unwrap().0, Some(250.0));
        assert_eq!(remaining(&up, 40.0, "%").unwrap().0, Some(400.0));
        // Ultrasons en haut, 10 cm au-dessus du plein : 60 cm de vide mesurés, 50 cm de liquide.
        let top = t(json!({"capacity": 1000, "height": 100, "from_top": true, "gap": 10}));
        assert_eq!(remaining(&top, 60.0, "cm").unwrap().1, Some(50.0));
        let lying = t(json!({"capacity": 1000, "height": 100, "shape": "lying"}));
        let (l, _) = remaining(&lying, 50.0, "cm").unwrap();
        assert!((l.unwrap() - 500.0).abs() < 1e-6);
        let (l, _) = remaining(&lying, 25.0, "cm").unwrap();
        assert!((l.unwrap() - 195.5).abs() < 0.1, "{l:?}");
        let bottle = t(json!({"capacity": 13, "tare": 12}));
        assert_eq!(
            remaining(&bottle, 18.5, "kg").unwrap(),
            (Some(6.5), Some(50.0))
        );
        assert_eq!(
            remaining(&t(json!({})), 25.0, "cm"),
            None,
            "hauteur inconnue"
        );
    }

    #[test]
    fn a_tank_counts_what_leaves_and_notices_a_refill() {
        let u = fresh();
        let cfg = Config {
            lines: vec![line(
                json!({"id": "f", "kind": "fuel", "name": "F", "price": 1.2, "level": "sensor.n",
                "tank": {"capacity": 1000, "height": 100}}),
            )],
            ..Default::default()
        };
        let mut t = noon();
        let mut read = |v: f64| {
            t += 60;
            u.tick(&cfg, &|_| Some(sensor("sensor.n", json!(v), "cm")), t)
        };
        read(50.0);
        read(49.5);
        read(50.3);
        assert_eq!(total(&u).0, 0.0, "le niveau ondule");
        read(47.0);
        assert!((total(&u).0 - 30.0).abs() < 1e-9 && (total(&u).1 - 36.0).abs() < 1e-9);
        read(95.0);
        assert!((total(&u).0 - 30.0).abs() < 1e-9);
        assert!(u.lock().kept.filled.contains_key("f"));
    }

    #[test]
    fn a_zlinky_is_recognised() {
        let p = "sensor.linky_";
        let mut all = vec![
            sensor(&format!("{p}apparent_power"), json!(1530), "VA"),
            sensor(&format!("{p}active_power"), json!(-32768), "W"),
            sensor(&format!("{p}current_summ_delivered"), json!(0), "kWh"),
            sensor(
                &format!("{p}current_tier1_summ_delivered"),
                json!(7679.8),
                "kWh",
            ),
            sensor(
                &format!("{p}current_tier2_summ_delivered"),
                json!(10927.7),
                "kWh",
            ),
            sensor(&format!("{p}current_tier3_summ_delivered"), json!(0), "kWh"),
            sensor(&format!("{p}current_tarif"), json!("HC.."), ""),
        ];
        let f = suggest(&Config::default(), &all);
        assert_eq!(f.len(), 1);
        assert_eq!(
            f[0].line.power.as_deref(),
            Some("sensor.linky_apparent_power")
        );
        let got: Vec<_> = f[0].line.index.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(got, ["Heures creuses", "Heures pleines"]);
        // Une fois ajouté, il n'est plus proposé.
        let cfg = Config {
            lines: vec![f[0].line.clone()],
            ..Default::default()
        }
        .validate()
        .unwrap();
        assert!(suggest(&cfg, &all).is_empty());
        // Contrat en base : l'index total seulement.
        all[2] = sensor(&format!("{p}current_summ_delivered"), json!(8569), "kWh");
        all.truncate(3);
        let f = suggest(&Config::default(), &all);
        assert_eq!(f[0].line.index.len(), 1);
        assert!(f[0].line.index[0].label.is_empty());
    }

    #[test]
    fn lines_are_checked() {
        let c = |v: Value| serde_json::from_value::<Config>(v).unwrap().validate();
        let ok = c(json!({"lines": [
            {"kind": "water", "name": "Eau", "index": [{"entity": "sensor.a"}], "price": 4.0},
            {"kind": "rain", "name": "Eau", "level": "sensor.b"}]}))
        .unwrap();
        assert_eq!(
            (ok.lines[0].id.as_str(), ok.lines[1].id.as_str()),
            ("eau", "eau_2")
        );
        assert_eq!(ok.lines[0].price_at(None, NaiveTime::MIN), Some(0.004));
        assert!(c(json!({"lines": [{"kind": "water", "name": "Eau"}]})).is_err());
        assert!(
            c(json!({"lines": [{"kind": "grid", "name": "E", "power": "s.a", "off_hours": ["22h"]}]}))
                .is_err()
        );
    }
}
