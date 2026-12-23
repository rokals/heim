//! Fiches d'appareils Tuya de **tuya-local** (github.com/make-all/tuya-local, licence MIT).
//!
//! tuya-local décrit plus de 2 000 produits Tuya : pour chacun, quel point de données fait
//! quoi (allumage, luminosité, couleur au format « h 2 octets, s 2, v 2 », capteurs et leurs
//! échelles, réglages…). Heim s'en sert tel quel, au lieu de deviner :
//!
//! - un **index** embarqué (`assets/tuya-local/index.json`, fabriqué par
//!   `tools/tuya_local_index.py`) relie l'identifiant produit annoncé par l'appareil sur le
//!   réseau (`productKey`) à sa fiche ;
//! - la fiche est **téléchargée au besoin**, au commit indiqué par l'index, puis gardée dans
//!   les réglages de l'appareil (rien à télécharger au démarrage suivant) ;
//! - elle est **traduite dans le vocabulaire Tuya standard** que Heim connaît déjà
//!   (`switch_led`, `bright_value_v2`, `colour_data_v2`, `switch_1`, `cur_power`…), si bien que
//!   tout le reste (tuile, fiche, fondu, effets, automatismes) marche sans cas particulier.
//!
//! Sans fiche pour un produit, Heim garde la correspondance donnée par Smart Life ou celle
//! qu'il déduit de la catégorie.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::tuya::DpInfo;

const INDEX: &str = include_str!("../../assets/tuya-local/index.json");

#[derive(Deserialize)]
struct Index {
    repo: String,
    commit: String,
    products: BTreeMap<String, String>,
}

fn index() -> &'static Index {
    static I: std::sync::OnceLock<Index> = std::sync::OnceLock::new();
    I.get_or_init(|| {
        serde_json::from_str(INDEX).unwrap_or(Index {
            repo: String::new(),
            commit: String::new(),
            products: BTreeMap::new(),
        })
    })
}

/// La fiche tuya-local d'un produit (son nom de fichier), s'il y en a une.
pub fn file_for(product_id: &str) -> Option<&'static str> {
    index().products.get(product_id.trim()).map(String::as_str)
}

pub fn known_products() -> usize {
    index().products.len()
}

/// Adresse de la fiche, au commit de l'index (une fiche ne change pas sous nos pieds).
pub fn url_of(file: &str) -> String {
    let i = index();
    format!(
        "https://raw.githubusercontent.com/{}/{}/custom_components/tuya_local/devices/{file}",
        i.repo, i.commit
    )
}

/// Télécharge une fiche.
#[cfg(feature = "webhook")]
pub async fn fetch(file: &str) -> Result<String, String> {
    if !file.ends_with(".yaml") || file.contains('/') || file.contains("..") {
        return Err("nom de fiche invalide".into());
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .user_agent(concat!("heim/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let r = client
        .get(url_of(file))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("fiche {file} : HTTP {}", r.status()));
    }
    let text = r.text().await.map_err(|e| e.to_string())?;
    if text.len() > 512 * 1024 {
        return Err("fiche trop grande".into());
    }
    Ok(text)
}

#[cfg(not(feature = "webhook"))]
pub async fn fetch(_file: &str) -> Result<String, String> {
    Err("téléchargement indisponible dans cette version".into())
}

// ---- Le format des fiches (ce que Heim en utilise) -------------------------------------

#[derive(Debug, Deserialize)]
pub struct Profile {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub products: Vec<Product>,
    #[serde(default)]
    pub entities: Vec<Entity>,
}

#[derive(Debug, Deserialize)]
pub struct Product {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub manufacturer: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Entity {
    pub entity: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub translation_key: Option<String>,
    #[serde(default)]
    pub class: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub dps: Vec<Dp>,
}

#[derive(Debug, Deserialize)]
pub struct Dp {
    pub id: Value,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub range: Option<Range>,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub mapping: Vec<Mapping>,
    #[serde(default)]
    pub format: Vec<Field>,
    #[serde(default)]
    pub readonly: bool,
}

#[derive(Debug, Deserialize, Clone, Copy)]
pub struct Range {
    pub min: f64,
    pub max: f64,
}

#[derive(Debug, Deserialize)]
pub struct Mapping {
    #[serde(default)]
    pub dps_val: Option<Value>,
    #[serde(default)]
    pub value: Option<Value>,
    #[serde(default)]
    pub scale: Option<f64>,
    #[serde(default)]
    pub step: Option<f64>,
    #[serde(default)]
    pub constraint: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Field {
    pub name: String,
    #[serde(default)]
    pub bytes: u8,
}

pub fn parse(text: &str) -> Result<Profile, String> {
    yaml_serde::from_str(text).map_err(|e| format!("fiche illisible : {e}"))
}

impl Dp {
    fn id(&self) -> Option<String> {
        match &self.id {
            Value::Number(n) => Some(n.to_string()),
            Value::String(s) => Some(s.clone()),
            _ => None,
        }
    }

    /// L'échelle simple de la fiche (« scale: 10 » : 853 → 85,3), sans condition.
    fn scale(&self) -> Option<f64> {
        self.mapping
            .iter()
            .filter(|m| m.constraint.is_none() && m.dps_val.is_none())
            .find_map(|m| m.scale)
            .filter(|s| *s > 0.0)
    }

    /// Les valeurs brutes possibles (listes de choix).
    fn choices(&self) -> Vec<Value> {
        self.mapping
            .iter()
            .filter(|m| m.constraint.is_none())
            .filter_map(|m| m.dps_val.clone())
            .filter(|v| !v.is_null())
            .collect()
    }
}

fn find<'a>(e: &'a Entity, name: &str) -> Option<&'a Dp> {
    e.dps.iter().find(|d| d.name == name)
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

fn info(code: &str, kind: &str, values: Value) -> DpInfo {
    DpInfo {
        code: code.to_string(),
        kind: Some(kind.to_string()),
        values,
    }
}

/// La fiche traduite en correspondance Tuya standard (point de données → code). Une fiche
/// sans rien d'utilisable donne une correspondance vide.
pub fn to_mapping(p: &Profile) -> BTreeMap<String, DpInfo> {
    let mut out: BTreeMap<String, DpInfo> = BTreeMap::new();
    let mut lamp_done = false;
    let mut switch_n = 0;
    let put = |out: &mut BTreeMap<String, DpInfo>, dp: &Dp, i: DpInfo| {
        if let Some(id) = dp.id() {
            out.entry(id).or_insert(i);
        }
    };
    for e in &p.entities {
        let config = e.category.is_some();
        let label = e
            .name
            .clone()
            .or_else(|| e.translation_key.clone())
            .or_else(|| e.class.clone())
            .unwrap_or_else(|| e.entity.clone());
        match e.entity.as_str() {
            "light" if !lamp_done && find(e, "switch").is_some_and(|d| d.kind == "boolean") => {
                lamp_done = true;
                let sw = find(e, "switch").expect("vu");
                put(&mut out, sw, info("switch_led", "Boolean", json!({})));
                if let Some(b) = find(e, "brightness").filter(|d| d.kind == "integer") {
                    let r = b.range.unwrap_or(Range {
                        min: 10.0,
                        max: 1000.0,
                    });
                    let code = if r.max <= 255.0 {
                        "bright_value"
                    } else {
                        "bright_value_v2"
                    };
                    put(
                        &mut out,
                        b,
                        info(code, "Integer", json!({"min": r.min, "max": r.max})),
                    );
                }
                if let Some(t) = find(e, "color_temp").filter(|d| d.kind == "integer") {
                    let r = t.range.unwrap_or(Range {
                        min: 0.0,
                        max: 1000.0,
                    });
                    let code = if r.max <= 255.0 {
                        "temp_value"
                    } else {
                        "temp_value_v2"
                    };
                    put(
                        &mut out,
                        t,
                        info(code, "Integer", json!({"min": r.min, "max": r.max})),
                    );
                }
                if let Some(c) = find(e, "rgbhsv").filter(|d| d.kind == "hex") {
                    let names: Vec<(&str, u8)> = c
                        .format
                        .iter()
                        .map(|f| (f.name.as_str(), f.bytes))
                        .collect();
                    match names.as_slice() {
                        [("h", 2), ("s", 2), ("v", 2)] => put(
                            &mut out,
                            c,
                            info(
                                "colour_data_v2",
                                "Json",
                                json!({"h": {"min": 0, "max": 360}, "s": {"min": 0, "max": 1000}, "v": {"min": 0, "max": 1000}}),
                            ),
                        ),
                        [("r", 1), ("g", 1), ("b", 1), ("h", 2), ("s", 1), ("v", 1)] => put(
                            &mut out,
                            c,
                            info(
                                "colour_data",
                                "Json",
                                json!({"h": {"min": 0, "max": 360}, "s": {"min": 0, "max": 255}, "v": {"min": 0, "max": 255}}),
                            ),
                        ),
                        _ => {}
                    }
                }
                if let Some(m) = find(e, "color_mode").or_else(|| find(e, "work_mode")) {
                    let range = m.choices();
                    if !range.is_empty() {
                        put(
                            &mut out,
                            m,
                            info("work_mode", "Enum", json!({"range": range})),
                        );
                    }
                }
                if let Some(fx) = find(e, "effect").filter(|d| d.kind == "string") {
                    let range = fx.choices();
                    if !range.is_empty() {
                        put(
                            &mut out,
                            fx,
                            info("effect", "Enum", json!({"range": range})),
                        );
                    }
                }
            }
            "light" | "switch" => {
                let Some(sw) = find(e, "switch").filter(|d| d.kind == "boolean") else {
                    continue;
                };
                let code = if config {
                    slug(&label)
                } else {
                    switch_n += 1;
                    format!("switch_{switch_n}")
                };
                put(&mut out, sw, info(&code, "Boolean", json!({})));
            }
            "sensor" => {
                let Some(dp) = find(e, "sensor").filter(|d| d.kind == "integer") else {
                    continue;
                };
                let code = match e.class.as_deref() {
                    Some("power") => "cur_power",
                    Some("voltage") => "cur_voltage",
                    Some("current") => "cur_current",
                    Some("energy") => "add_ele",
                    Some("temperature") => "va_temperature",
                    Some("humidity") => "va_humidity",
                    Some("battery") => "battery_percentage",
                    _ => continue,
                };
                let mut values = Map::new();
                if let Some(s) = dp.scale() {
                    values.insert("scale".into(), json!(s.log10().round() as i64));
                } else {
                    values.insert("scale".into(), json!(0));
                }
                if let Some(u) = &dp.unit {
                    values.insert("unit".into(), json!(u));
                }
                put(&mut out, dp, info(code, "Integer", Value::Object(values)));
            }
            "number" => {
                let Some(dp) = find(e, "value").filter(|d| d.kind == "integer" && !d.readonly)
                else {
                    continue;
                };
                let mut values = Map::new();
                if let Some(r) = dp.range {
                    values.insert("min".into(), json!(r.min));
                    values.insert("max".into(), json!(r.max));
                }
                let scale = dp.scale().map_or(0, |s| s.log10().round() as i64);
                values.insert("scale".into(), json!(scale));
                if let Some(st) = dp.mapping.iter().find_map(|m| m.step) {
                    values.insert("step".into(), json!(st));
                }
                if let Some(u) = &dp.unit {
                    values.insert("unit".into(), json!(u));
                }
                put(
                    &mut out,
                    dp,
                    info(&slug(&label), "Integer", Value::Object(values)),
                );
            }
            "select" => {
                let Some(dp) = find(e, "option") else {
                    continue;
                };
                let range = dp.choices();
                if !range.is_empty() {
                    put(
                        &mut out,
                        dp,
                        info(&slug(&label), "Enum", json!({"range": range})),
                    );
                }
            }
            _ => {}
        }
    }
    out
}

/// « Fabricant Modèle » pour la fiche, d'après le produit qui a été reconnu.
pub fn model_of(p: &Profile, product_id: &str) -> Option<String> {
    let prod = p.products.iter().find(|x| x.id == product_id)?;
    let s = [prod.manufacturer.as_deref(), prod.model.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    (!s.is_empty()).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STRING_LIGHT: &str = r#"
name: String light
products:
  - id: l3bpgg8ibsagon4x
    manufacturer: LSC Smart Connect
    model: Party string RGBIC+CCT
entities:
  - entity: light
    dps:
      - id: 20
        type: boolean
        name: switch
      - id: 21
        name: color_mode
        type: string
        mapping:
          - dps_val: white
            value: color_temp
          - dps_val: colour
            value: hs
          - dps_val: scene
            value: Scene
      - id: 22
        name: brightness
        type: integer
        range: {min: 10, max: 1000}
      - id: 23
        name: color_temp
        type: integer
        range: {min: 0, max: 1000}
        mapping:
          - target_range: {min: 2700, max: 6500}
      - id: 24
        name: rgbhsv
        type: hex
        format:
          - {name: h, bytes: 2, range: {min: 0, max: 360}}
          - {name: s, bytes: 2, range: {min: 0, max: 1000}}
          - {name: v, bytes: 2, range: {min: 0, max: 1000}}
  - entity: number
    name: String length
    category: config
    dps:
      - id: 58
        type: integer
        name: value
        unit: leds
        range: {min: 1, max: 5000}
  - entity: switch
    name: USB
    dps:
      - {id: 7, type: boolean, name: switch}
  - entity: sensor
    class: power
    dps:
      - id: 19
        type: integer
        name: sensor
        unit: W
        mapping:
          - scale: 10
"#;

    #[test]
    fn translates_a_tuya_local_profile() {
        let p = parse(STRING_LIGHT).unwrap();
        let m = to_mapping(&p);
        assert_eq!(m["20"].code, "switch_led");
        assert_eq!(m["21"].code, "work_mode");
        assert_eq!(m["21"].values["range"], json!(["white", "colour", "scene"]));
        assert_eq!(m["22"].code, "bright_value_v2");
        assert_eq!(m["23"].code, "temp_value_v2");
        assert_eq!(m["24"].code, "colour_data_v2");
        assert_eq!(m["58"].code, "string_length");
        assert_eq!(m["58"].values["max"], json!(5000.0));
        assert_eq!(m["7"].code, "switch_1");
        assert_eq!(m["19"].code, "cur_power");
        assert_eq!(m["19"].values["scale"], json!(1));
        assert_eq!(
            model_of(&p, "l3bpgg8ibsagon4x").as_deref(),
            Some("LSC Smart Connect Party string RGBIC+CCT")
        );
        // L'index embarqué connaît bien la guirlande.
        assert_eq!(
            file_for("l3bpgg8ibsagon4x"),
            Some("lscsmartconnect_partystring_light.yaml")
        );
        assert!(known_products() > 1000);
    }

    /// Toutes les fiches d'une copie de tuya-local doivent se lire :
    /// `TUYA_LOCAL_DIR=…/tuya-local cargo test tuya_profile -- --ignored`.
    #[test]
    #[ignore]
    fn reads_the_whole_tuya_local_library() {
        let Ok(dir) = std::env::var("TUYA_LOCAL_DIR") else {
            return;
        };
        let dir = std::path::Path::new(&dir).join("custom_components/tuya_local/devices");
        let (mut ok, mut lights, mut bad) = (0, 0, Vec::new());
        for f in std::fs::read_dir(dir).unwrap().flatten() {
            let path = f.path();
            if path.extension().and_then(|e| e.to_str()) != Some("yaml") {
                continue;
            }
            match parse(&std::fs::read_to_string(&path).unwrap()) {
                Ok(p) => {
                    ok += 1;
                    if to_mapping(&p).values().any(|i| i.code == "switch_led") {
                        lights += 1;
                    }
                }
                Err(e) => bad.push(format!("{} : {e}", path.display())),
            }
        }
        println!(
            "{ok} fiches lues, {lights} lampes, {} illisibles",
            bad.len()
        );
        for b in bad.iter().take(10) {
            println!("{b}");
        }
        assert!(bad.len() * 50 < ok, "trop de fiches illisibles");
    }
}
