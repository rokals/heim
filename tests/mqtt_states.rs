//! Le bouton dit-il la vérité ? De faux appareils MQTT de toutes les familles (Zigbee2MQTT,
//! Tasmota, ESPHome, Shelly…) obéissent ou changent d'état seuls, et Heim doit suivre.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use heim::Core;
use heim::broker::BrokerSettings;
use heim::integrations::zigbee2mqtt;
use heim::model::Action;
use rumqttc::{AsyncClient, Event, MqttOptions, Packet, QoS};
use serde_json::{Value, json};

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("heim-states-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// Heim, avec son broker et la découverte MQTT (ou un Zigbee2MQTT à lire).
async fn heim(dir: &std::path::Path, port: u16, zigbee: bool) -> Core {
    let core = Core::start(&heim::Config {
        data_dir: dir.to_path_buf(),
        http_addr: "127.0.0.1:0".parse().unwrap(),
        token: None,
        demo: false,
        zigbee2mqtt: zigbee.then(|| zigbee2mqtt::Config {
            host: "127.0.0.1".into(),
            port,
            username: None,
            password: None,
            base_topic: "zigbee2mqtt".into(),
        }),
        broker: false,
    })
    .unwrap();
    core.edit_plugins(|s| {
        s.installed.insert(
            "mqtt_discovery".into(),
            heim::plugin_care::builtin("mqtt_discovery"),
        );
        Ok(())
    })
    .unwrap();
    let b = BrokerSettings {
        enabled: true,
        port,
        ..Default::default()
    };
    core.settings.set(heim::broker::SETTINGS_KEY, &b).unwrap();
    core.apply_broker_settings().await.unwrap();
    core.apply_discovery();
    core
}

async fn stop_broker(core: &Core, port: u16) {
    let b = BrokerSettings {
        enabled: false,
        port,
        ..Default::default()
    };
    core.settings.set(heim::broker::SETTINGS_KEY, &b).unwrap();
    core.apply_broker_settings().await.unwrap();
}

async fn start_broker(core: &Core, port: u16) {
    let b = BrokerSettings {
        enabled: true,
        port,
        ..Default::default()
    };
    core.settings.set(heim::broker::SETTINGS_KEY, &b).unwrap();
    core.apply_broker_settings().await.unwrap();
}

type Seen = Arc<Mutex<Vec<(String, String)>>>;

/// Un appareil : `obey` dit quoi publier quand un message arrive.
fn device(
    port: u16,
    name: &str,
    listen: &[&str],
    obey: impl Fn(&str, &str) -> Vec<(String, String, bool)> + Send + 'static,
) -> (AsyncClient, Seen) {
    let mut o = MqttOptions::new(name, "127.0.0.1", port);
    o.set_keep_alive(Duration::from_secs(5));
    let (c, mut ev) = AsyncClient::new(o, 64);
    let seen: Seen = Default::default();
    let (c2, s2) = (c.clone(), seen.clone());
    let listen: Vec<String> = listen.iter().map(|s| s.to_string()).collect();
    tokio::spawn(async move {
        loop {
            match ev.poll().await {
                Ok(Event::Incoming(Packet::ConnAck(_))) => {
                    for t in &listen {
                        let _ = c2.try_subscribe(t, QoS::AtMostOnce);
                    }
                    for (t, v, retain) in obey("connecté", "") {
                        let _ = c2.try_publish(t, QoS::AtMostOnce, retain, v);
                    }
                }
                Ok(Event::Incoming(Packet::Publish(p))) => {
                    let text = String::from_utf8_lossy(&p.payload).to_string();
                    s2.lock().unwrap().push((p.topic.clone(), text.clone()));
                    for (t, v, retain) in obey(&p.topic, &text) {
                        let _ = c2.try_publish(t, QoS::AtMostOnce, retain, v);
                    }
                }
                Ok(_) => {}
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    });
    (c, seen)
}

async fn publish(c: &AsyncClient, topic: &str, v: impl ToString, retain: bool) {
    c.publish(topic, QoS::AtLeastOnce, retain, v.to_string())
        .await
        .unwrap();
}

/// La valeur, seulement si l'appareil est joignable : ce que montre le bouton.
async fn shown(core: &Core, id: &str) -> Option<Value> {
    let s = core.registry.get(id).await?.state?;
    s.available.then_some(s.value)
}

async fn becomes(core: &Core, id: &str, want: &str) {
    for _ in 0..120 {
        if shown(core, id).await == Some(json!(want)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "{id} devrait être {want} : {:?}",
        core.registry.get(id).await
    );
}

async fn press(core: &Core, id: &str, on: bool) {
    let a = if on {
        Action::TurnOn {
            brightness: None,
            color_temp: None,
        }
    } else {
        Action::TurnOff
    };
    core.registry.command(id, a, "test").await.unwrap();
}

async fn exists(core: &Core, id: &str) {
    for _ in 0..100 {
        if core.registry.get(id).await.is_some() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{id} n'apparaît pas");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_without_state_topic_follows_its_button() {
    let (d, port) = (dir("blind"), free_port());
    let core = heim(&d, port, false).await;
    let (c, _) = device(port, "x", &["x/set"], |_, _| vec![]);
    publish(
        &c,
        "homeassistant/switch/x/config",
        r#"{"name":"Portail","uniq_id":"x","cmd_t":"x/set"}"#,
        true,
    )
    .await;
    exists(&core, "switch.mqtt_x").await;
    press(&core, "switch.mqtt_x", true).await;
    becomes(&core, "switch.mqtt_x", "on").await;
    press(&core, "switch.mqtt_x", false).await;
    becomes(&core, "switch.mqtt_x", "off").await;
}

/// Shelly, zwave-js-ui, ESPHome, Node-RED… : des gabarits et des états écrits de mille façons.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn templates_and_state_words_are_understood() {
    let (d, port) = (dir("templates"), free_port());
    let core = heim(&d, port, false).await;
    // (nom, morceau de configuration, message « allumé », message « éteint »)
    let cases = [
        (
            "si",
            r#""val_tpl":"{{ 'ON' if value_json.output else 'OFF' }}""#,
            r#"{"output":true}"#,
            r#"{"output":false}"#,
        ),
        (
            "bloc",
            r#""val_tpl":"{% if value_json.r == 'open' %}OFF{% else %}ON{% endif %}""#,
            r#"{"r":"closed"}"#,
            r#"{"r":"open"}"#,
        ),
        (
            "vrai",
            r#""val_tpl":"{{ value_json.output }}","stat_on":"True","stat_off":"False","pl_on":"on","pl_off":"off""#,
            r#"{"output":true}"#,
            r#"{"output":false}"#,
        ),
        (
            "booleen",
            r#""val_tpl":"{{ value_json.output }}","stat_on":true,"stat_off":false,"pl_on":"on","pl_off":"off""#,
            r#"{"output":true}"#,
            r#"{"output":false}"#,
        ),
        (
            "json_booleen",
            r#""val_tpl":"{{ value_json.output }}""#,
            r#"{"output":true}"#,
            r#"{"output":false}"#,
        ),
        ("chiffre", r#""stat_on":"1","stat_off":"0""#, "1", "0"),
        ("minuscule", r#""pl_on":"ON","pl_off":"OFF""#, "on", "off"),
        (
            "defaut",
            r#""val_tpl":"{{ value_json.POWER | default('OFF') | upper }}""#,
            r#"{"POWER":"on"}"#,
            "{}",
        ),
    ];
    let (c, _) = device(port, "t", &[], |_, _| vec![]);
    for (n, conf, _, _) in &cases {
        let conf = format!(
            r#"{{"name":"{n}","uniq_id":"{n}","cmd_t":"{n}/set","stat_t":"{n}/state",{conf}}}"#
        );
        publish(&c, &format!("homeassistant/switch/{n}/config"), conf, true).await;
        exists(&core, &format!("switch.mqtt_{n}")).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut wrong = Vec::new();
    for (n, _, on, off) in &cases {
        for (msg, want) in [(on, "on"), (off, "off"), (on, "on")] {
            publish(&c, &format!("{n}/state"), msg, false).await;
            tokio::time::sleep(Duration::from_millis(150)).await;
            let got = shown(&core, &format!("switch.mqtt_{n}")).await;
            if got != Some(json!(want)) {
                wrong.push(format!("{n} : {msg} → {got:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Un module à deux relais n'envoie que celui qui change ; ses capteurs ne deviennent pas du JSON.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn partial_messages_change_nothing_else() {
    let (d, port) = (dir("partial"), free_port());
    let core = heim(&d, port, false).await;
    let (c, _) = device(port, "p", &[], |_, _| vec![]);
    for n in ["1", "2"] {
        publish(&c, &format!("homeassistant/switch/r{n}/config"),
            format!(r#"{{"name":"R{n}","uniq_id":"r{n}","cmd_t":"r/set{n}","stat_t":"r/RESULT","val_tpl":"{{{{ value_json.POWER{n} }}}}"}}"#), true).await;
    }
    publish(
        &c,
        "homeassistant/sensor/w/config",
        r#"{"name":"W","uniq_id":"w","stat_t":"r/RESULT","val_tpl":"{{ value_json.watts }}"}"#,
        true,
    )
    .await;
    exists(&core, "sensor.mqtt_w").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    publish(
        &c,
        "r/RESULT",
        r#"{"POWER1":"ON","POWER2":"OFF","watts":12}"#,
        false,
    )
    .await;
    becomes(&core, "switch.mqtt_r1", "on").await;
    publish(&c, "r/RESULT", r#"{"POWER2":"ON"}"#, false).await;
    becomes(&core, "switch.mqtt_r2", "on").await;
    assert_eq!(shown(&core, "switch.mqtt_r1").await, Some(json!("on")));
    assert_eq!(
        core.registry
            .get("sensor.mqtt_w")
            .await
            .unwrap()
            .state
            .unwrap()
            .value,
        json!(12)
    );
}

/// Une lampe qui ne s'allume pas toute seule quand on règle sa luminosité.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn brightness_also_turns_the_lamp_on() {
    let (d, port) = (dir("bright"), free_port());
    let core = heim(&d, port, false).await;
    let (c, _) = device(port, "l", &["l/set", "l/bri/set"], |t, v| match t {
        "l/set" => vec![("l/state".into(), v.into(), true)],
        "l/bri/set" => vec![("l/bri".into(), v.into(), true)],
        _ => vec![],
    });
    publish(&c, "homeassistant/light/l/config",
        r#"{"name":"L","uniq_id":"l","cmd_t":"l/set","stat_t":"l/state","bri_cmd_t":"l/bri/set","bri_stat_t":"l/bri"}"#, true).await;
    exists(&core, "light.mqtt_l").await;
    let a = Action::TurnOn {
        brightness: Some(100),
        color_temp: None,
    };
    core.registry
        .command("light.mqtt_l", a, "test")
        .await
        .unwrap();
    becomes(&core, "light.mqtt_l", "on").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn availability_templates_are_read() {
    let (d, port) = (dir("avty"), free_port());
    let core = heim(&d, port, false).await;
    let (c, _) = device(port, "a", &[], |_, _| vec![]);
    publish(&c, "homeassistant/switch/a/config",
        r#"{"name":"A","uniq_id":"a","cmd_t":"a/set","stat_t":"a/state","avty":[{"t":"a/avty","val_tpl":"{{ value_json.state }}"}]}"#, true).await;
    exists(&core, "switch.mqtt_a").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    publish(&c, "a/state", "ON", false).await;
    becomes(&core, "switch.mqtt_a", "on").await;
    publish(&c, "a/avty", r#"{"state":"offline"}"#, true).await;
    for _ in 0..40 {
        if shown(&core, "switch.mqtt_a").await.is_none() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("toujours joignable");
}

/// La prise a changé pendant que Heim redémarrait : au retour, le bouton ne doit pas mentir.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_a_restart_the_button_is_right() {
    let (d, port) = (dir("restart"), free_port());
    let real = Arc::new(Mutex::new("ON".to_string()));
    let r = real.clone();
    // Comme Tasmota : état non retenu, relu par une commande vide.
    let (c, _) = device(port, "tasmota", &["cmnd/T/POWER"], move |t, v| {
        if t != "cmnd/T/POWER" {
            return vec![];
        }
        let mut s = r.lock().unwrap();
        if !v.is_empty() {
            *s = v.to_string();
        }
        vec![("stat/T/POWER".into(), s.clone(), false)]
    });
    let core = heim(&d, port, false).await;
    publish(&c, "homeassistant/switch/T/config",
        r#"{"name":"T","uniq_id":"t","cmd_t":"cmnd/T/POWER","stat_t":"stat/T/POWER","avty_t":"tele/T/LWT","pl_avail":"Online","pl_not_avail":"Offline"}"#, true).await;
    publish(&c, "tele/T/LWT", "Online", true).await;
    exists(&core, "switch.mqtt_t").await;
    press(&core, "switch.mqtt_t", true).await;
    becomes(&core, "switch.mqtt_t", "on").await;
    // Comme à l'arrêt de Heim.
    core.flush().await;
    core.edit_plugins(|s| {
        s.installed.remove("mqtt_discovery");
        Ok(())
    })
    .unwrap();
    core.apply_discovery();
    stop_broker(&core, port).await;
    *real.lock().unwrap() = "OFF".into();

    let core = heim(&d, port, false).await;
    // La prise se reconnecte et s'annonce, comme Tasmota.
    publish(&c, "tele/T/LWT", "Online", true).await;
    becomes(&core, "switch.mqtt_t", "off").await;
}

/// Un appareil reflashé laisse son ancienne annonce sur le broker : la dernière gagne, et
/// l'effacement de l'ancienne ne retire pas l'appareil.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_old_announcement_does_not_win() {
    let (d, port) = (dir("double"), free_port());
    let core = heim(&d, port, false).await;
    let (c, _) = device(port, "dup", &[], |_, _| vec![]);
    for n in ["vieux", "neuf"] {
        let conf =
            format!(r#"{{"name":"D","uniq_id":"d","cmd_t":"{n}/set","stat_t":"{n}/state"}}"#);
        publish(&c, &format!("homeassistant/switch/{n}/config"), conf, true).await;
        exists(&core, "switch.mqtt_d").await;
    }
    publish(&c, "homeassistant/switch/vieux/config", "", true).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    publish(&c, "vieux/state", "OFF", false).await;
    publish(&c, "neuf/state", "ON", false).await;
    becomes(&core, "switch.mqtt_d", "on").await;
}

// ---- Zigbee2MQTT --------------------------------------------------------------------------

fn gang(name: &str) -> Value {
    let part = |ep: &str| {
        json!({"type": "switch", "endpoint": ep, "features": [{"type": "binary", "name": "state",
            "property": format!("state_{ep}"), "value_on": "ON", "value_off": "OFF", "access": 7}]})
    };
    json!({"type": "Router", "friendly_name": name, "ieee_address": "0x02",
        "definition": {"model": "TS011F", "vendor": "TuYa", "exposes": [part("l1"), part("l2"),
            {"type": "numeric", "name": "temperature", "property": "temperature", "access": 1}]}})
}

/// Un faux Zigbee2MQTT avec un double interrupteur. Il ne répond à /get que pour ce qu'on demande.
fn z2m(
    port: u16,
    name: &'static str,
    real: Arc<Mutex<HashMap<String, String>>>,
) -> (AsyncClient, Seen) {
    device(
        port,
        "z2m",
        &["zigbee2mqtt/+/set", "zigbee2mqtt/+/get"],
        move |t, v| {
            if t == "connecté" {
                let online = r#"{"state":"online"}"#;
                return vec![("zigbee2mqtt/bridge/state".into(), online.into(), true)];
            }
            let Ok(Value::Object(asked)) = serde_json::from_str::<Value>(v) else {
                return vec![];
            };
            let mut real = real.lock().unwrap();
            if t.ends_with("/set") {
                for (k, v) in &asked {
                    real.insert(k.clone(), v.as_str().unwrap_or_default().into());
                }
            }
            let known: serde_json::Map<String, Value> = asked
                .keys()
                .filter_map(|k| Some((k.clone(), json!(real.get(k)?))))
                .collect();
            if known.is_empty() {
                return vec![];
            }
            vec![(
                format!("zigbee2mqtt/{name}"),
                Value::Object(known).to_string(),
                false,
            )]
        },
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_double_switch_is_read_at_start() {
    let (d, port) = (dir("gang"), free_port());
    let real = Arc::new(Mutex::new(HashMap::from([
        ("state_l1".to_string(), "ON".to_string()),
        ("state_l2".to_string(), "OFF".to_string()),
    ])));
    let core = heim(&d, port, true).await;
    let (c, _) = z2m(port, "Double", real);
    publish(
        &c,
        "zigbee2mqtt/bridge/state",
        r#"{"state":"online"}"#,
        true,
    )
    .await;
    // « Double » passe avant « bridge » : sa disponibilité arrive avant la liste des appareils.
    publish(
        &c,
        "zigbee2mqtt/Double/availability",
        r#"{"state":"online"}"#,
        true,
    )
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    publish(
        &c,
        "zigbee2mqtt/bridge/devices",
        json!([gang("Double")]),
        true,
    )
    .await;
    exists(&core, "switch.double_l1").await;
    becomes(&core, "switch.double_l1", "on").await;
    becomes(&core, "switch.double_l2", "off").await;
    // Le capteur n'a encore rien mesuré, mais l'appareil est là.
    let t = core
        .registry
        .get("sensor.double_temperature")
        .await
        .unwrap();
    assert!(
        t.state.is_some_and(|s| s.available),
        "présent d'après Zigbee2MQTT"
    );
}

/// Un ordre donné pendant une coupure ne doit pas partir une minute plus tard.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn orders_are_not_replayed_after_an_outage() {
    let (d, port) = (dir("outage"), free_port());
    let real = Arc::new(Mutex::new(HashMap::from([
        ("state_l1".to_string(), "OFF".to_string()),
        ("state_l2".to_string(), "OFF".to_string()),
    ])));
    let core = heim(&d, port, true).await;
    let (c, seen) = z2m(port, "Double", real);
    publish(
        &c,
        "zigbee2mqtt/bridge/devices",
        json!([gang("Double")]),
        true,
    )
    .await;
    becomes(&core, "switch.double_l1", "off").await;
    stop_broker(&core, port).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    press(&core, "switch.double_l1", true).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    seen.lock().unwrap().clear();
    start_broker(&core, port).await;
    // Le temps de se reconnecter, puis un nouvel ordre pour l'autre voie.
    becomes(&core, "switch.double_l1", "off").await;
    press(&core, "switch.double_l2", true).await;
    becomes(&core, "switch.double_l2", "on").await;
    let sets: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(t, _)| t.ends_with("/set"))
        .map(|(_, v)| v.clone())
        .collect();
    assert_eq!(
        sets,
        vec![r#"{"state_l2":"ON"}"#],
        "l'ordre donné pendant la coupure est reparti"
    );
}

/// L'appareil a obéi mais sa réponse s'est perdue : Heim redemande au lieu de rester faux.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_answer_is_asked_again() {
    let (d, port) = (dir("lost"), free_port());
    let core = heim(&d, port, true).await;
    let state = Arc::new(Mutex::new("OFF".to_string()));
    let s = state.clone();
    let (c, _) = device(
        port,
        "z2m",
        &["zigbee2mqtt/+/set", "zigbee2mqtt/+/get"],
        move |t, v| {
            let mut s = s.lock().unwrap();
            if t.ends_with("/set") {
                *s = serde_json::from_str::<Value>(v).unwrap()["state_l1"]
                    .as_str()
                    .unwrap()
                    .into();
                return vec![]; // obéit sans rien dire
            }
            vec![(
                "zigbee2mqtt/Double".into(),
                json!({"state_l1": *s, "state_l2": "OFF"}).to_string(),
                false,
            )]
        },
    );
    publish(
        &c,
        "zigbee2mqtt/bridge/devices",
        json!([gang("Double")]),
        true,
    )
    .await;
    becomes(&core, "switch.double_l1", "off").await;
    press(&core, "switch.double_l1", true).await;
    becomes(&core, "switch.double_l1", "on").await;
}
