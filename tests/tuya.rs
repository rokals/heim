//! Tuya de bout en bout contre de faux appareils qui utilisent la bibliothèque tinytuya
//! (tests/fake_tuya.py). Sauté si Python ou tinytuya manquent.

use std::process::{Child, Command, Stdio};
use std::time::Duration;

use heim::model::Action;
use heim::{Config, Core};
use serde_json::json;

struct Fake(Child);
impl Drop for Fake {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn fake(ip: &str, version: &str, id: &str, key: &str, announce: bool) -> Option<Fake> {
    let mut cmd = Command::new("python3");
    cmd.arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_tuya.py"))
        .args([ip, version, id, key])
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    if announce {
        cmd.arg("annonce");
    }
    let mut child = cmd.spawn().ok()?;
    use std::io::{BufRead, BufReader};
    let mut line = String::new();
    BufReader::new(child.stdout.take()?)
        .read_line(&mut line)
        .ok()?;
    line.contains("prêt").then_some(Fake(child))
}

fn have_tinytuya() -> bool {
    Command::new("python3")
        .args(["-c", "import tinytuya"])
        .status()
        .is_ok_and(|s| s.success())
}

async fn wait_value(core: &Core, id: &str, want: serde_json::Value) {
    for _ in 0..800 {
        if core
            .registry
            .get(id)
            .await
            .and_then(|e| e.state)
            .is_some_and(|s| s.available && s.value == want)
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!(
        "{id} n'a pas atteint {want} : {:?}",
        core.registry.get(id).await.and_then(|e| e.state)
    );
}

#[tokio::test]
async fn tuya_33_34_35_against_tinytuya() {
    if !have_tinytuya() {
        eprintln!("tinytuya absent : test Tuya sauté (pip install tinytuya)");
        return;
    }
    let _ = tracing_subscriber::fmt()
        .with_env_filter("heim=debug")
        .with_test_writer()
        .try_init();
    let key = "0123456789abcdef";
    let _a = fake("127.0.0.2", "3.3", "bf00000000000000000033", key, false).expect("faux 3.3");
    let _b = fake("127.0.0.3", "3.4", "bf00000000000000000034", key, false).expect("faux 3.4");
    // Celui-ci n'a pas d'adresse dans les réglages : Heim le trouve par son annonce réseau.
    let _c = fake("127.0.0.4", "3.5", "bf00000000000000000035", key, true).expect("faux 3.5");

    let dir = std::env::temp_dir().join(format!("heim-tuya-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let core = Core::start(&Config {
        data_dir: dir,
        http_addr: "127.0.0.1:0".parse().unwrap(),
        token: None,
        demo: false,
        zigbee2mqtt: None,
        broker: false,
    })
    .unwrap();
    let mapping = json!({"1": {"code": "switch_1", "type": "Boolean"}, "19": {"code": "cur_power", "values": {"scale": 1}}});
    let settings: heim::integrations::tuya::TuyaSettings = serde_json::from_value(json!({
        "enabled": true,
        "devices": [
            {"id": "bf00000000000000000033", "name": "Prise 33", "key": key, "ip": "127.0.0.2", "version": "3.3", "category": "cz", "mapping": mapping},
            {"id": "bf00000000000000000034", "name": "Prise 34", "key": key, "ip": "127.0.0.3", "version": "3.4", "category": "cz", "mapping": mapping},
            {"id": "bf00000000000000000035", "name": "Prise 35", "key": key, "category": "cz", "mapping": mapping},
            {"id": "bf00000000000000000099", "name": "Introuvable", "key": key, "category": "cz", "mapping": mapping}
        ]
    }))
    .unwrap();
    core.settings
        .set(heim::integrations::tuya::SETTINGS_KEY, &settings)
        .unwrap();
    core.apply_tuya_settings();

    for v in ["33", "34", "35"] {
        let sw = format!("switch.prise_{v}");
        wait_value(&core, &sw, json!("off")).await;
        core.registry
            .command(
                &sw,
                Action::TurnOn {
                    brightness: None,
                    color_temp: None,
                },
                "test",
            )
            .await
            .unwrap();
        // L'appareil confirme lui-même, et la puissance suit.
        wait_value(&core, &sw, json!("on")).await;
        wait_value(&core, &format!("sensor.prise_{v}_power"), json!(85.3)).await;
        core.registry
            .command(&sw, Action::TurnOff, "test")
            .await
            .unwrap();
        wait_value(&core, &sw, json!("off")).await;
    }

    // Réglages génériques : la même prise, par ses points de données.
    let id = "tuya:bf00000000000000000034";
    let controls = heim::devices::lock(&core.controls)
        .get(id)
        .cloned()
        .expect("contrôles");
    assert_eq!(controls.controls[0]["name"], json!("switch_1"));
    let mut values = serde_json::Map::new();
    values.insert("1".into(), json!(true));
    core.bus.publish(heim::bus::Event::DeviceSet {
        integration: "tuya".into(),
        device_id: id.into(),
        values,
    });
    wait_value(&core, "switch.prise_34", json!("on")).await;
    let seen = heim::devices::lock(&core.controls)
        .get(id)
        .unwrap()
        .values
        .get("19")
        .cloned();
    assert_eq!(seen, Some(json!(85.3)), "puissance mise à l'échelle");

    // Le diagnostic à copier : les échanges y sont, la clé et l'identifiant n'y sont pas.
    let all: heim::integrations::tuya::TuyaSettings = core.settings.get("tuya").unwrap();
    let d = all.devices.iter().find(|d| id.ends_with(&d.id)).unwrap();
    let values = heim::devices::lock(&core.controls)[id].values.clone();
    let text = heim::integrations::tuya::diagnostic(d, None, &values);
    assert!(text.contains("envoye {\"1\":true}"), "{text}");
    assert!(text.contains("recu {"), "{text}");
    assert!(!text.contains(&d.key) && !text.contains(&d.id), "{text}");

    // Un appareil introuvable : la commande n'est pas avalée en silence.
    let id = "bf00000000000000000099";
    let mut values = serde_json::Map::new();
    values.insert("1".into(), json!(true));
    core.bus.publish(heim::bus::Event::DeviceSet {
        integration: "tuya".into(),
        device_id: format!("tuya:{id}"),
        values,
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let d = all.devices.iter().find(|d| d.id == id).unwrap();
    let text = heim::integrations::tuya::diagnostic(d, None, &Default::default());
    assert!(text.contains("recherche de l'adresse"), "{text}");
    assert!(text.contains("commande reçue sans connexion"), "{text}");

    // Réappairé, il a changé de clé : introuvable avec l'ancienne, et le compte sera relu.
    let _d = fake("127.0.0.5", "3.4", "bf0autre", "fedcba9876543210", false).expect("faux");
    let refused = heim::integrations::tuya::Refused::default();
    let hosts = vec!["127.0.0.5".to_string()];
    let found =
        heim::integrations::tuya::match_keys(hosts.clone(), vec![d.clone()], &refused).await;
    assert!(found.is_empty());
    assert!(refused.lock().unwrap().contains(id));
    let text = heim::integrations::tuya::diagnostic(d, None, &Default::default());
    assert!(text.contains("introuvable : 1 appareil"), "{text}");
    assert!(!text.contains("127.0.0.5"), "{text}");
    println!("{text}");
    let good = heim::integrations::tuya::TuyaDevice {
        key: "fedcba9876543210".into(),
        ..d.clone()
    };
    let found = heim::integrations::tuya::match_keys(hosts, vec![good], &refused).await;
    assert_eq!(found[0].version, "3.4");
}
