//! Comptes, rôles et présence, de bout en bout (serveur HTTP réel, appareils virtuels).

use std::time::Duration;

use heim::{Config, Core};
use serde_json::{Value, json};

fn config(dir: &std::path::Path) -> Config {
    Config {
        data_dir: dir.to_path_buf(),
        http_addr: "127.0.0.1:0".parse().unwrap(),
        token: None,
        demo: true,
        zigbee2mqtt: None,
        broker: false,
    }
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("heim-acc-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

async fn serve(core: Core) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = heim::api::router(core, None, addr.port());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}/api")
}

struct Client {
    base: String,
    http: reqwest::Client,
    cookie: Option<String>,
}

impl Client {
    fn new(base: &str) -> Self {
        Client {
            base: base.into(),
            http: reqwest::Client::new(),
            cookie: None,
        }
    }

    async fn call(&mut self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut req = self
            .http
            .request(method.parse().unwrap(), format!("{}{path}", self.base));
        if let Some(c) = &self.cookie {
            req = req.header("cookie", c);
        }
        if let Some(b) = body {
            req = req.json(&b);
        }
        let resp = req.send().await.unwrap();
        let status = resp.status().as_u16();
        if let Some(sc) = resp.headers().get("set-cookie") {
            let v = sc.to_str().unwrap().split(';').next().unwrap().to_string();
            self.cookie = (!v.ends_with('=')).then_some(v);
        }
        let v = resp.json::<Value>().await.unwrap_or(Value::Null);
        (status, v)
    }
}

async fn wait_state(core: &Core, id: &str, want: &str) {
    for _ in 0..300 {
        if core
            .registry
            .get(id)
            .await
            .and_then(|e| e.state)
            .is_some_and(|s| s.value == json!(want))
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{id} n'est pas passé à {want}");
}

#[tokio::test]
async fn roles_protect_the_house() {
    let dir = temp_dir("roles");
    let core = Core::start(&config(&dir)).unwrap();
    wait_state(&core, "light.demo_salon", "off").await;
    let base = serve(core.clone()).await;
    let mut anon = Client::new(&base);

    // Sans compte : ouvert, comme avant.
    assert_eq!(anon.call("GET", "/entities", None).await.0, 200);
    let (_, st) = anon.call("GET", "/auth/status", None).await;
    assert_eq!(st["open"], json!(true));

    // Premier compte : admin, et ce navigateur est connecté.
    let mut admin = Client::new(&base);
    let (code, v) = admin
        .call(
            "POST",
            "/users",
            Some(json!({"name": "Alex", "password": "secret123", "role": "guest"})),
        )
        .await;
    assert_eq!(code, 200, "{v}");
    assert_eq!(v["user"]["role"], json!("admin"));
    assert!(admin.cookie.is_some());

    // Désormais, il faut se connecter.
    let mut anon = Client::new(&base);
    assert_eq!(anon.call("GET", "/entities", None).await.0, 401);
    assert_eq!(anon.call("GET", "/auth/status", None).await.0, 200);
    assert_eq!(admin.call("GET", "/entities", None).await.0, 200);
    let (_, me) = admin.call("GET", "/auth/me", None).await;
    assert_eq!(me["user"]["name"], json!("Alex"));

    // Un invité et un membre.
    for (name, role) in [("Zoé", "guest"), ("Camille", "member")] {
        let (code, v) = admin
            .call(
                "POST",
                "/users",
                Some(json!({"name": name, "password": "motdepasse", "role": role})),
            )
            .await;
        assert_eq!(code, 200, "{v}");
    }
    let mut guest = Client::new(&base);
    assert_eq!(
        guest
            .call(
                "POST",
                "/auth/login",
                Some(json!({"name": "zoé", "password": "faux"}))
            )
            .await
            .0,
        401
    );
    let (code, _) = guest
        .call(
            "POST",
            "/auth/login",
            Some(json!({"name": "Zoé", "password": "motdepasse"})),
        )
        .await;
    assert_eq!(code, 200);
    assert_eq!(guest.call("GET", "/entities", None).await.0, 200);
    let on = json!({"action": "turn_on"});
    assert_eq!(
        guest
            .call(
                "POST",
                "/entities/light.demo_salon/command",
                Some(on.clone())
            )
            .await
            .0,
        202
    );
    assert_eq!(
        guest
            .call(
                "POST",
                "/entities/siren.demo_sirene/command",
                Some(on.clone())
            )
            .await
            .0,
        403
    );
    assert_eq!(
        guest
            .call("POST", "/security/arm", Some(json!({"mode": "away"})))
            .await
            .0,
        403
    );
    assert_eq!(
        guest
            .call(
                "PUT",
                "/settings/location",
                Some(json!({"latitude": 1, "longitude": 1}))
            )
            .await
            .0,
        403
    );
    assert_eq!(guest.call("GET", "/users", None).await.0, 403);

    let mut member = Client::new(&base);
    member
        .call(
            "POST",
            "/auth/login",
            Some(json!({"name": "Camille", "password": "motdepasse"})),
        )
        .await;
    // Un membre peut utiliser l'alarme (ici refusée faute de capteurs, mais pas interdite).
    assert_eq!(
        member
            .call("POST", "/security/arm", Some(json!({"mode": "away"})))
            .await
            .0,
        400
    );
    assert_eq!(
        member
            .call(
                "POST",
                "/users",
                Some(json!({"name": "X", "password": "123456"}))
            )
            .await
            .0,
        403
    );

    // Changer son mot de passe déconnecte les autres appareils.
    let (code, _) = guest
        .call(
            "POST",
            "/auth/password",
            Some(json!({"current": "motdepasse", "new": "nouveau123"})),
        )
        .await;
    assert_eq!(code, 200);
    assert_eq!(guest.call("GET", "/entities", None).await.0, 401);

    // Le dernier admin ne peut pas être rétrogradé.
    assert_eq!(
        admin
            .call("PUT", "/users/alex", Some(json!({"role": "member"})))
            .await
            .0,
        400
    );
    // Déconnexion.
    assert_eq!(admin.call("POST", "/auth/logout", None).await.0, 204);
    assert!(admin.cookie.is_none());
}

#[tokio::test]
async fn everyone_leaving_arms_the_alarm() {
    let dir = temp_dir("presence");
    let core = Core::start(&config(&dir)).unwrap();
    wait_state(&core, "binary_sensor.demo_porte", "off").await;
    core.accounts
        .create("Alex", heim::accounts::Role::Admin, "secret123")
        .unwrap();

    let sec: heim::security::SecurityConfig = serde_json::from_value(json!({
        "sensors": [{"entity_id": "binary_sensor.demo_porte", "role": "perimeter"}],
        "exit_delay_s": 0
    }))
    .unwrap();
    core.settings.set(heim::security::CONFIG_KEY, &sec).unwrap();
    let presence: heim::presence::PresenceConfig = serde_json::from_value(json!({
        "enabled": true,
        "everyone_left": "arm",
        "away_after_s": 1,
        "phones": [{"mac": "DA:A1:19:12:34:56", "user_id": "alex"}]
    }))
    .unwrap();
    core.settings
        .set(heim::presence::CONFIG_KEY, &presence)
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;

    core.presence.seen("da:a1:19:12:34:56", None).await;
    wait_state(&core, "person.alex", "home").await;
    assert_eq!(
        core.security.status().await.phase,
        heim::security::Phase::Disarmed
    );

    // Plus de nouvelles du téléphone : Alex est parti, la maison est vide.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    core.presence.evaluate().await;
    wait_state(&core, "person.alex", "away").await;
    for _ in 0..100 {
        if core.security.status().await.phase == heim::security::Phase::Armed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        core.security.status().await.phase,
        heim::security::Phase::Armed
    );

    // Il revient : il est « à la maison », mais l'alarme ne se coupe pas toute seule.
    core.presence.seen("da:a1:19:12:34:56", None).await;
    wait_state(&core, "person.alex", "home").await;
    assert_eq!(
        core.security.status().await.phase,
        heim::security::Phase::Armed
    );
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn socket(c: &Client) -> Ws {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut req = (c.base.replace("http", "ws") + "/ws")
        .into_client_request()
        .unwrap();
    if let Some(cookie) = &c.cookie {
        req.headers_mut().insert("cookie", cookie.parse().unwrap());
    }
    tokio_tungstenite::connect_async(req).await.unwrap().0
}

/// Les types de messages reçus pendant ce temps ; `None` à la fin si la connexion est fermée.
async fn heard(ws: &mut Ws, ms: u64) -> Vec<Option<String>> {
    use futures_util::StreamExt;
    let end = tokio::time::Instant::now() + Duration::from_millis(ms);
    let mut out = Vec::new();
    while let Ok(msg) = tokio::time::timeout_at(end, ws.next()).await {
        match msg {
            Some(Ok(m)) if m.is_text() => {
                let v: Value = serde_json::from_str(&m.into_text().unwrap()).unwrap();
                out.push(v["type"].as_str().map(str::to_string));
            }
            Some(Ok(m)) if !m.is_close() => {}
            _ => {
                out.push(None);
                break;
            }
        }
    }
    out
}

async fn house(name: &str) -> (Core, Client, Client) {
    let core = Core::start(&config(&temp_dir(name))).unwrap();
    let base = serve(core.clone()).await;
    let mut admin = Client::new(&base);
    let add = |n: &str, role: &str| json!({"name": n, "role": role, "password": "motdepasse-1"});
    let login = |n: &str| json!({"name": n, "password": "motdepasse-1"});
    let (s, v) = admin
        .call("POST", "/users", Some(add("Alex", "admin")))
        .await;
    assert!(s < 300, "{v}");
    admin.call("POST", "/auth/login", Some(login("Alex"))).await;
    let (s, v) = admin
        .call("POST", "/users", Some(add("Sam", "guest")))
        .await;
    assert!(s < 300, "{v}");
    let mut guest = Client::new(&base);
    let (s, v) = guest.call("POST", "/auth/login", Some(login("Sam"))).await;
    assert!(s < 300, "{v}");
    (core, admin, guest)
}

/// Supprimer un compte coupe aussi l'appli restée ouverte sur son téléphone.
#[tokio::test]
async fn a_deleted_account_loses_its_open_connection() {
    use futures_util::SinkExt;
    let (core, mut admin, guest) = house("revoked").await;
    let lamp = "light.demo_salon";
    wait_state(&core, lamp, "off").await;
    let mut ws = socket(&guest).await;
    heard(&mut ws, 200).await;
    let (s, v) = admin.call("DELETE", "/users/sam", None).await;
    assert!(s < 300, "{v}");
    let order = json!({"type": "command", "entity_id": lamp, "action": "turn_on"});
    let _ = ws.send(order.to_string().into()).await;
    assert_eq!(heard(&mut ws, 1000).await.last(), Some(&None));
    let e = core.registry.get(lamp).await.unwrap();
    assert_eq!(e.state.unwrap().value, "off", "l'ordre a été suivi");
}

/// Un invité ne reçoit en direct ni le journal ni la vie du réseau ; les membres, si.
#[tokio::test]
async fn a_guest_hears_only_what_concerns_him() {
    let (core, admin, guest) = house("hears").await;
    let (mut a, mut g) = (socket(&admin).await, socket(&guest).await);
    heard(&mut a, 200).await;
    heard(&mut g, 200).await;
    core.bus.publish(heim::bus::Event::Log {
        kind: "system".into(),
        message: "secret".into(),
        entity_id: None,
        actor: None,
    });
    core.bus.publish(heim::bus::Event::CenterChanged);
    let log = Some("log".to_string());
    let center = Some("center_changed".to_string());
    let (a, g) = (heard(&mut a, 300).await, heard(&mut g, 300).await);
    assert!(a.contains(&log) && a.contains(&center), "{a:?}");
    assert!(!g.contains(&log) && g.contains(&center), "{g:?}");
}

/// Plusieurs lectures en une fois, avec les mêmes droits que séparément.
#[tokio::test]
async fn grouped_reads_keep_the_same_rights() {
    let (_core, mut admin, mut guest) = house("batch").await;
    let path = "/batch?/auth/me&/sun&/logbook&/rien&/users";
    let (s, v) = guest.call("GET", path, None).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["/auth/me"]["status"], 200);
    assert_eq!(v["/logbook"]["status"], 403);
    assert_eq!(v["/users"]["status"], 403);
    assert_eq!(v["/rien"]["status"], 404);
    let (_, v) = admin.call("GET", path, None).await;
    assert_eq!(v["/logbook"]["status"], 200);
    assert!(v["/users"]["body"].is_array(), "{v}");
    // Personne : rien ne sort.
    let mut nobody = Client::new(&admin.base);
    let (s, _) = nobody.call("GET", path, None).await;
    assert_eq!(s, 401);
    let many = vec!["/sun"; 30].join("&");
    let (s, _) = admin.call("GET", &format!("/batch?{many}"), None).await;
    assert_eq!(s, 400);
}
