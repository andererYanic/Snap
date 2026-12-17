//! Server-Freigabe-Links über `snap/ops/1`: ein gekoppeltes Gerät (Handy) richtet das Link-Ziel
//! auf dem anderen Gerät (Server) ein und erstellt, listet und widerruft Links. Mit Angriffstests:
//! fehlende Rechte (`link.admin`, `link.create`), Pfadtricks, entkoppelte Gegenstelle.

use space_core::api::error::ErrorCode;
use space_core::ipc::{Request, Response};
use space_core::links::{s3::S3Config, LinkSettings};
use space_core::{Config, Daemon};
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};

type Store = Arc<Mutex<HashMap<String, Vec<u8>>>>;

/// Nachgebauter S3-Speicher (wie Cloudflare R2): PUT speichert, DELETE löscht, Signatur geprüft.
async fn fake_s3() -> (u16, Store) {
    use http_body_util::BodyExt;
    let store: Store = Arc::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let s = store.clone();
    tokio::spawn(async move {
        loop {
            let (tcp, _) = listener.accept().await.unwrap();
            let s = s.clone();
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
                    let s = s.clone();
                    async move {
                        let auth =
                            req.headers().get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                        let ok = auth.starts_with("AWS4-HMAC-SHA256 Credential=TESTKEY/")
                            && req.headers().get("x-amz-content-sha256").is_some();
                        let status = if !ok {
                            403
                        } else {
                            let path = req.uri().path().to_string();
                            match *req.method() {
                                hyper::Method::PUT => {
                                    let body = req.into_body().collect().await.unwrap().to_bytes().to_vec();
                                    s.lock().unwrap().insert(path, body);
                                    200
                                }
                                hyper::Method::DELETE => {
                                    s.lock().unwrap().remove(&path);
                                    204
                                }
                                _ => 405,
                            }
                        };
                        Ok::<_, std::convert::Infallible>(
                            hyper::Response::builder()
                                .status(status)
                                .body(http_body_util::Full::new(bytes::Bytes::new()))
                                .unwrap(),
                        )
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(tcp), svc)
                    .await;
            });
        }
    });
    (port, store)
}

async fn start(root: &Path, name: &str) -> Daemon {
    let mut c = Config::portable(root);
    c.use_relay = false;
    c.bind_port = None;
    c.connect_timeout_secs = 3;
    c.device_name = name.into();
    c.live_connections = false;
    c.ops_hourly_limit = 100;
    Daemon::start_loopback(c).await.unwrap()
}

async fn pair(host: &Daemon, guest: &Daemon) {
    let code = match host.request(Request::PairInvite).await {
        Response::PairInvite { code, .. } => code,
        other => panic!("{other:?}"),
    };
    host.confirm_next_pairing();
    assert!(matches!(guest.request(Request::PairJoin { code, full_access: false }).await, Response::Paired { .. }));
}

async fn grant(a: &Daemon, b: &Daemon, cap: &str, folder: Option<&Path>) {
    let res = a
        .request(Request::PairGrant {
            device: b.node_id()[..12].to_string(),
            capability: cap.into(),
            folder: folder.map(Path::to_path_buf),
        })
        .await;
    assert!(matches!(res, Response::Success { .. }), "{cap}: {res:?}");
}

fn code(r: &Response) -> Option<ErrorCode> {
    match r {
        Response::Error { code, .. } => Some(*code),
        _ => None,
    }
}

fn settings(port: u16) -> LinkSettings {
    LinkSettings {
        base_url: "http://localhost:8787".into(),
        s3: S3Config {
            endpoint: format!("http://127.0.0.1:{port}"),
            bucket: "snap-links".into(),
            region: "auto".into(),
            access_key_id: "TESTKEY".into(),
            secret_access_key: "geheimer-schluessel".into(),
        },
    }
}

/// A = Server (Freigabe „Fotos"), B = Handy (gekoppelt). B steuert die Links auf A.
#[tokio::test(flavor = "multi_thread")]
async fn server_links_from_phone() {
    let tmp = tempfile::tempdir().unwrap();
    let share = tmp.path().join("fotos");
    std::fs::create_dir_all(share.join("2024")).unwrap();
    std::fs::write(share.join("2024/bild0.jpg"), b"ein bild").unwrap();
    std::fs::create_dir_all(tmp.path().join("geheim")).unwrap();
    std::fs::write(tmp.path().join("geheim/passwort.txt"), b"x").unwrap();
    std::os::unix::fs::symlink(tmp.path().join("geheim"), share.join("abkuerzung")).unwrap();

    let a = start(&tmp.path().join("a"), "PC").await;
    let b = start(&tmp.path().join("b"), "Handy").await;
    pair(&a, &b).await;
    assert!(matches!(
        a.request(Request::ShareAdd { path: share.clone(), name: Some("Fotos".into()), devices: None }).await,
        Response::ShareAdded { .. }
    ));
    let (port, store) = fake_s3().await;
    let share_canon = std::fs::canonicalize(&share).unwrap();

    let setup = |s: LinkSettings| Request::RemoteLinkSetup { device: "PC".into(), settings: s };
    let create = |path: &str| Request::RemoteLinkCreate {
        device: "PC".into(),
        share: "Fotos".into(),
        path: path.into(),
        days: None,
        max_downloads: None,
        password: None,
    };

    // Ohne link.admin: Einrichten verboten
    assert_eq!(code(&b.request(setup(settings(port))).await), Some(ErrorCode::PermissionDenied));
    assert!(!a.config().data_dir.join("links.json").exists());

    // Mit link.admin (geräteweit): Einrichten erlaubt; Zugangsdaten liegen 0600 auf A
    grant(&a, &b, "link.admin", None).await;
    assert!(matches!(b.request(setup(settings(port))).await, Response::Success { .. }));
    let cfg = a.config().data_dir.join("links.json");
    assert_eq!(std::fs::metadata(&cfg).unwrap().permissions().mode() & 0o777, 0o600);

    // Ohne link.create: Erstellen verboten
    assert_eq!(code(&b.request(create("2024/bild0.jpg")).await), Some(ErrorCode::PermissionDenied));
    assert_eq!(store.lock().unwrap().len(), 0);

    // Mit link.create + files.read: Link entsteht auf A, verschlüsselt im Speicher
    grant(&a, &b, "files.read", Some(&share_canon)).await;
    grant(&a, &b, "link.create", None).await;
    let link = match b.request(create("2024/bild0.jpg")).await {
        Response::Link(l) => l,
        other => panic!("{other:?}"),
    };
    assert!(link.url.starts_with("http://localhost:8787/l/"), "{}", link.url);
    assert!(link.url.contains('#'), "Schlüssel steht im Link hinter #: {}", link.url);
    assert_eq!(store.lock().unwrap().len(), 3, "data + meta + policy");
    // Im Speicher nichts Lesbares: weder Inhalt noch Name
    let objects = store.lock().unwrap().clone();
    assert!(objects.values().all(|v| !v.windows(8).any(|w| w == b"ein bild")));
    assert!(objects.values().all(|v| !String::from_utf8_lossy(v).contains("bild0")));

    // Pfadtricks: nie außerhalb der Freigabe, Symlink nicht durch und nicht als Ziel
    for bad in ["../geheim/passwort.txt", "/etc/passwd", "2024/../../geheim", "", "abkuerzung/passwort.txt"] {
        let res = b.request(create(bad)).await;
        assert!(code(&res).is_some(), "{bad}: {res:?}");
    }
    assert!(tmp.path().join("geheim/passwort.txt").exists());
    assert_eq!(store.lock().unwrap().len(), 3, "kein weiterer Upload durch Pfadtricks");

    // Auflisten: ein Link, keine Zugangsdaten in der Antwort
    let listed = format!("{:?}", b.request(Request::RemoteLinkList { device: "PC".into() }).await);
    assert!(listed.contains(&link.id), "{listed}");
    assert!(!listed.contains("geheimer-schluessel"), "kein S3-Schlüssel in der Liste");

    // Widerrufen (ID-Präfix): verschlüsselte Kopie wird gelöscht
    match b.request(Request::RemoteLinkRevoke { device: "PC".into(), id: link.id[..8].into() }).await {
        Response::Link(l) => assert_eq!(l.state, "revoked"),
        other => panic!("{other:?}"),
    }
    assert_eq!(store.lock().unwrap().len(), 0, "widerrufen löscht alle drei Objekte");

    // Entkoppelt: keine Fernsteuerung mehr
    a.request(Request::PairRemove { device: "Handy".into() }).await;
    assert!(code(&b.request(create("2024/bild0.jpg")).await).is_some());

    a.shutdown().await;
    b.shutdown().await;
}
