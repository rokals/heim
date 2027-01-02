//! Les plugins qui parlent directement à Heim (API v1) : leur vie entière, avec un petit
//! programme Python servi en local. Et la reprise de Tuya et Matter d'avant la 0.30.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use heim::model::{Action, EntityView};
use heim::plugin_host::{data_key, request};
use serde_json::{Map, Value, json};

/// Un plugin d'essai : une lampe, qui obéit, garde ses données et a une page.
const PLUGIN: &str = r#"#!/usr/bin/env python3
import json, sys
VERSION = "@V@"
hello = json.loads(sys.stdin.readline())
def say(**m):
    print(json.dumps(m), flush=True)
if VERSION == "3.0.0":
    print("cassé", file=sys.stderr); sys.exit(1)
assert hello["type"] == "hello" and hello["api"] >= 1 and hello["location"] is None
data = hello["data"] or {"count": 0}
say(type="ready", api=1)
print("bonjour", hello["settings"].get("room"), file=sys.stderr, flush=True)
if not hello["settings"].get("empty"):
    say(type="entity", entity={"entity_id": "light.demo", "domain": "light", "name": "Lampe", "device_id": "demo:1", "capabilities": {"brightness": True}})
    say(type="state", entity_id="light.demo", value="off", attributes={}, available=True)
    say(type="device", device={"device_id": "demo:1", "name": "Lampe", "page": True, "values": {"state": "OFF"},
        "controls": [{"key": "state", "kind": "binary"}, {"key": "color", "kind": "color"}]})
say(type="entity", entity={"entity_id": "light.autre", "domain": "light", "name": "Vol"})
say(type="status", status="connected", detail="v" + VERSION)
say(type="du_futur")
for line in sys.stdin:
    m = json.loads(line)
    if m["type"] == "command":
        data["count"] += 1
        say(type="save", data=data)
        say(type="state", entity_id=m["entity_id"], value="on" if m["target"]["on"] else "off", attributes={}, available=True)
    elif m["type"] == "device_set":
        say(type="values", device_id=m["device_id"], values=m["values"])
    elif m["type"] == "request":
        if m["method"] == "page":
            say(type="reply", id=m["id"], ok={"blocks": [{"kind": "text", "text": f"{data['count']} {m['lang']} {m['device']}"}, {"kind": "qr", "text": "x"}]})
        elif m["method"] == "action" and m["action"] == "boom":
            say(type="reply", id=m["id"], error="raté exprès")
        elif m["method"] == "forget":
            open(hello["dir"] + "/../../adieu", "w").write("ok")
            say(type="reply", id=m["id"], ok={})
        else:
            say(type="reply", id=m["id"], ok={"toast": m["params"].get("x")})
"#;

fn python() -> bool {
    std::process::Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn start(dir: &Path) -> heim::Core {
    heim::Core::start(&heim::Config {
        data_dir: dir.to_path_buf(),
        http_addr: "127.0.0.1:0".parse().unwrap(),
        token: None,
        demo: false,
        zigbee2mqtt: None,
        broker: false,
    })
    .unwrap()
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("heim-native-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Publie une version du plugin dans le « dépôt » local.
fn publish(www: &Path, port: u16, version: &str) {
    use sha2::Digest;
    let script = PLUGIN.replace("@V@", version);
    std::fs::write(www.join(format!("plugin-{version}")), &script).unwrap();
    let sum: String = sha2::Sha256::digest(script.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let m = json!({
        "id": "demo", "name": "Démo", "version": version, "api": 1,
        "description": "Pour essayer",
        "binaries": { heim::plugins::arch_key().unwrap(): {
            "url": format!("http://127.0.0.1:{port}/plugin-{version}"), "sha256": sum } },
        "settings": [
            {"key": "room", "type": "string", "label": "Pièce", "required": true},
            {"key": "empty", "type": "boolean", "default": false}
        ]
    });
    std::fs::write(www.join("heim-plugin.json"), m.to_string()).unwrap();
}

async fn serve(www: &Path) -> (tokio::process::Child, u16) {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let child = tokio::process::Command::new("python3")
        .args([
            "-m",
            "http.server",
            &port.to_string(),
            "--bind",
            "127.0.0.1",
        ])
        .current_dir(www)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    for _ in 0..100 {
        if tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    (child, port)
}

async fn entity(core: &heim::Core, id: &str, value: &str) -> EntityView {
    for _ in 0..400 {
        if let Some(e) = core.registry.get(id).await
            && e.state
                .as_ref()
                .is_some_and(|s| s.available && s.value == value)
        {
            return e;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("{id} = {value} : {:?}", core.registry.get(id).await);
}

fn settings(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_life_of_a_native_plugin() {
    if !python() || heim::plugins::arch_key().is_none() {
        return;
    }
    let d = dir("life");
    let www = d.join("www");
    std::fs::create_dir_all(&www).unwrap();
    let (_server, port) = serve(&www).await;
    publish(&www, port, "1.0.0");
    let core = start(&d.join("data"));
    // Une lampe d'une autre intégration, que le plugin essaie de prendre.
    core.registry
        .upsert(
            serde_json::from_value(json!({"entity_id": "light.autre", "domain": "light",
                "name": "À moi", "integration": "zigbee2mqtt"}))
            .unwrap(),
        )
        .await;
    let source = format!("http://127.0.0.1:{port}/heim-plugin.json");
    let (m, url) = core.plugins.fetch_manifest(&source).await.unwrap();

    // Un réglage obligatoire manque : installé, mais éteint.
    let p = core
        .install_external(Some(m.clone()), url.clone(), false, &Map::new())
        .await
        .unwrap();
    assert!(!p.enabled);
    let p = core
        .edit_plugins(|s| {
            let p = s.installed.get_mut("demo").unwrap();
            p.settings = settings(json!({"room": "Salon", "empty": false}));
            p.enabled = true;
            Ok(p.clone())
        })
        .unwrap();
    core.apply_external(&p);
    let e = entity(&core, "light.demo", "off").await;
    assert_eq!(e.meta.integration, "demo");
    assert_eq!(
        core.registry.get("light.autre").await.unwrap().meta.name,
        "À moi"
    );
    let on = Action::TurnOn {
        brightness: None,
        color_temp: None,
    };
    core.registry
        .command("light.demo", on, "test")
        .await
        .unwrap();
    entity(&core, "light.demo", "on").await;
    assert_eq!(
        core.settings.get_raw(&data_key("demo")).unwrap()["count"],
        1
    );
    // La couleur passe par les réglages de l'appareil, comme pour une lampe Zigbee.
    assert!(core.effects.direct("demo", "demo:1"));
    core.bus.publish(heim::bus::Event::DeviceSet {
        integration: "demo".into(),
        device_id: "demo:1".into(),
        values: settings(json!({"color": {"hex": "#ff0000"}})),
    });
    let red = |c: &heim::Core| {
        heim::devices::lock(&c.controls)["demo:1"]
            .values
            .get("color")
            == Some(&json!({"hex": "#ff0000"}))
    };
    for _ in 0..100 {
        if red(&core) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(red(&core));

    // Sa page, et ses boutons.
    let ask = |body: Value| request(&core, "demo", body, Duration::from_secs(10));
    let page = ask(json!({"method": "page", "device": "demo:1", "lang": "en"}))
        .await
        .unwrap();
    assert_eq!(page["blocks"][0]["text"], "1 en demo:1");
    let r = ask(json!({"method": "action", "action": "x", "params": {"x": "fait"}, "lang": "fr"}));
    assert_eq!(r.await.unwrap()["toast"], "fait");
    let r = ask(json!({"method": "action", "action": "boom", "params": {}, "lang": "fr"}));
    assert_eq!(r.await.unwrap_err(), "raté exprès");
    let log = core.plugins.log("demo").join("\n");
    assert!(log.contains("bonjour Salon"), "{log}");
    assert!(log.contains("light.autre : ce nom est déjà pris"), "{log}");
    assert!(log.contains("message inconnu"), "{log}");

    // Mise à jour : les réglages et les données restent.
    publish(&www, port, "2.0.0");
    let p = core.update_external("demo").await.unwrap();
    assert_eq!((p.version(), p.enabled), (Some("2.0.0"), true));
    assert_eq!(p.settings["room"], "Salon");
    assert_eq!(
        core.settings.get_raw(&data_key("demo")).unwrap()["count"],
        1
    );

    // Une version qui ne démarre pas : l'ancienne revient toute seule.
    publish(&www, port, "3.0.0");
    let e = core.update_external("demo").await.unwrap_err();
    assert!(
        e.contains("3.0.0") && e.contains("l'ancienne est remise"),
        "{e}"
    );
    let p = core.plugin_settings().installed.remove("demo").unwrap();
    assert_eq!(
        (p.version(), p.bad_version.as_deref()),
        (Some("2.0.0"), Some("3.0.0"))
    );
    for _ in 0..200 {
        if core.plugins.state("demo").is_some_and(|s| s.ready) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        core.plugins.state("demo").unwrap().detail.as_deref(),
        Some("v2.0.0")
    );

    // Retiré en gardant les appareils, puis réinstallé : rien n'est à refaire.
    core.registry
        .update_meta(
            "light.demo",
            serde_json::from_value(json!({"name": "Chevet", "room": "Chambre"})).unwrap(),
        )
        .await
        .unwrap();
    core.uninstall_external("demo", false).await.unwrap();
    assert!(core.registry.get("light.demo").await.is_none());
    assert!(!heim::devices::lock(&core.controls).contains_key("demo:1"));
    assert!(!core.plugins.has_binary("demo"));
    publish(&www, port, "2.0.0");
    let (m, _) = core.plugins.fetch_manifest(&source).await.unwrap();
    let p = core
        .install_external(Some(m.clone()), url.clone(), false, &Map::new())
        .await
        .unwrap();
    assert!(p.enabled);
    let e = entity(&core, "light.demo", "off").await;
    assert_eq!(
        (e.meta.name.as_str(), e.meta.room.as_deref()),
        ("Chevet", Some("Chambre"))
    );
    assert_eq!(
        core.settings.get_raw(&data_key("demo")).unwrap()["count"],
        1
    );

    // Tout supprimer : il dit adieu, et il ne reste rien.
    core.uninstall_external("demo", true).await.unwrap();
    assert!(d.join("data/plugins/adieu").is_file());
    assert!(core.registry.get("light.demo").await.is_none());
    assert!(core.settings.get_raw(&data_key("demo")).is_none());
    assert!(!d.join("data/plugins/demo").exists());
    let _ = std::fs::remove_dir_all(d);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tuya_and_matter_become_plugins() {
    use heim::plugins::{Installed, SETTINGS_KEY};
    let d = dir("migration");
    let tuya = json!({"enabled": true, "user_code": "abc", "devices": [
        {"id": "bf1", "name": "Prise", "key": "0123456789abcdef"}]});
    {
        // Comme laissé par une 0.24.
        let core = start(&d);
        core.edit_plugins(|s| {
            s.installed.clear();
            for id in ["zigbee2mqtt", "tuya"] {
                let mut p = heim::plugin_care::builtin(id);
                p.installed_at = None;
                s.installed.insert(id.into(), p);
            }
            Ok(())
        })
        .unwrap();
        core.settings.set_raw("tuya", tuya.clone()).unwrap();
        core.settings
            .set_raw("matter", json!({"enabled": false, "url": "192.168.1.5"}))
            .unwrap();
        std::fs::write(d.join("tuya-session.json"), "{\"secret\":1}").unwrap();
        let store = core.store.clone();
        tokio::task::spawn_blocking(move || store.flush_blocking())
            .await
            .unwrap();
    }
    let core = start(&d);
    let s = core.plugin_settings();
    let p: &Installed = &s.installed["tuya"];
    assert!(!p.builtin && p.official && p.enabled && p.manifest.is_none());
    assert!(p.source.as_deref().unwrap().contains("heim-plugins"));
    // Matter n'était pas installé : il attend dans le store, avec ses réglages.
    assert!(!s.has("matter") && s.has("zigbee2mqtt"));
    assert_eq!(core.settings.get_raw(&data_key("tuya")), Some(tuya.clone()));
    assert_eq!(
        core.settings.get_raw(&data_key("matter")).unwrap()["url"],
        "192.168.1.5"
    );
    assert!(d.join("plugins/tuya/data/tuya-session.json").is_file());

    // Le plugin a changé ses données ; au redémarrage suivant, elles ne sont pas écrasées.
    core.settings
        .set_raw(&data_key("tuya"), json!({"devices": []}))
        .unwrap();
    core.init_plugins_again();
    assert_eq!(
        core.settings.get_raw(&data_key("tuya")),
        Some(json!({"devices": []}))
    );
    // La première nuit, l'ancienne copie s'en va (clés des appareils).
    core.edit_plugins(|s| {
        s.auto_update = false;
        Ok(())
    })
    .unwrap();
    core.nightly_plugins().await;
    assert!(core.settings.get_raw("tuya").is_none() && !d.join("tuya-session.json").exists());
    assert!(core.settings.get_raw(SETTINGS_KEY).is_some());
    let _ = std::fs::remove_dir_all(d);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn official_plugins_come_with_heim() {
    let d = dir("fresh");
    let core = start(&d);
    let s = core.plugin_settings();
    for id in ["tuya", "matter"] {
        assert!(s.installed[id].official && s.installed[id].enabled, "{id}");
    }
    assert!(s.auto_update);
    let _ = std::fs::remove_dir_all(d);
}

/// Un service météo d'essai : il répond dès qu'il sait où est la maison.
const METEO: &str = r#"#!/usr/bin/env python3
import json, sys, time
hello = json.loads(sys.stdin.readline())
def say(**m):
    print(json.dumps(m), flush=True)
say(type="ready", api=2)
def send(place):
    if not place:
        return say(type="status", status="setup")
    h = int(time.time()) // 3600 * 3600
    hours = [{"time": h + i * 3600, "temperature": 9 - i, "gust": 90 if i == 2 else 20, "condition": "rain"} for i in range(24)]
    say(type="weather", forecast={"source": {"name": "Essai"}, "hours": hours, "days": []})
    say(type="weather", alerts={"source": {"name": "Essai"}, "items": []})
    say(type="status", status="connected", detail=str(place["latitude"]))
send(hello["location"])
for line in sys.stdin:
    m = json.loads(line)
    if m["type"] == "location":
        send(m["location"])
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_weather_plugin_feeds_the_house() {
    use sha2::Digest;
    if !python() {
        return;
    }
    let (data, www) = (dir("meteo"), dir("meteo-www"));
    let (_web, port) = serve(&www).await;
    std::fs::write(www.join("p"), METEO).unwrap();
    let sum: String = sha2::Sha256::digest(METEO.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    std::fs::write(
        www.join("heim-plugin.json"),
        json!({
            "id": "essai-meteo", "name": "Essai", "version": "1.0.0", "api": 2,
            "category": "features", "provides": ["weather.forecast"], "permissions": ["location"],
            "binaries": { heim::plugins::arch_key().unwrap(): {
                "url": format!("http://127.0.0.1:{port}/p"), "sha256": sum } }
        })
        .to_string(),
    )
    .unwrap();
    let core = start(&data);
    core.install_external(
        None,
        format!("http://127.0.0.1:{port}/heim-plugin.json"),
        false,
        &Map::new(),
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        heim::weather::view(&core).await["ready"],
        false,
        "pas encore de lieu"
    );
    core.settings
        .set_raw("location", json!({"latitude": 48.1, "longitude": 2.0}))
        .unwrap();
    // 90 km/h dans deux heures : l'automatisme peut réagir dès maintenant.
    entity(&core, "binary_sensor.weather_strong_wind", "on").await;
    let max = core.registry.get("sensor.weather_gust_max").await.unwrap();
    assert_eq!(max.state.unwrap().value, 90.0);
    let v = heim::weather::view(&core).await;
    assert_eq!(v["source"]["name"], "Essai");
    assert_eq!(v["alerts"][0]["kind"], "gust");
    // Son manifeste n'annonce pas d'alertes officielles : refusées, et dit dans son journal.
    assert!(v["official"].is_null());
    assert!(
        core.plugins
            .log("essai-meteo")
            .iter()
            .any(|l| l.contains("weather.alerts"))
    );
    // Éteint : la source disparaît, mais rien n'est inventé.
    let p = core
        .edit_plugins(|s| {
            let p = s.installed.get_mut("essai-meteo").unwrap();
            p.enabled = false;
            Ok(p.clone())
        })
        .unwrap();
    core.apply_external(&p);
    for _ in 0..400 {
        if heim::weather::view(&core).await["ready"] == false {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("la prévision d'un plugin éteint est restée");
}
