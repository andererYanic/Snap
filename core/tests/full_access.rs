//! Vollzugriff für gekoppelte Geräte (Entscheidung 2026-12-04): beim Koppeln vergeben, aus der
//! Ferne lesen, bearbeiten und in den Papierkorb löschen – aber nie endgültig löschen, nie Snaps
//! eigene Daten, und nach dem Entziehen sofort gesperrt. Dazu fremde Geräte ohne Kopplung.

use space_core::api::error::ErrorCode;
use space_core::events::Event;
use space_core::ipc::{Request, Response};
use space_core::remote_ops::RemoteOp;
use space_core::{Config, Daemon};
use std::path::Path;
use std::time::Duration;

/// Gerät mit eigenem Speicherort `home` (darin auch Snaps Daten, wie bei einem echten Home-Ordner).
async fn start(root: &Path, name: &str) -> Daemon {
    let mut c = Config::portable(root);
    c.use_relay = false;
    c.bind_port = None;
    c.connect_timeout_secs = 3;
    c.device_name = name.into();
    c.live_connections = false;
    c.storage_root = Some(root.to_path_buf());
    Daemon::start_loopback(c).await.unwrap()
}

fn code(res: &Response) -> Option<ErrorCode> {
    match res {
        Response::Error { code, .. } => Some(*code),
        _ => None,
    }
}

fn rights(r: &Response, node: &str) -> Vec<String> {
    let Response::Devices { devices } = r else { panic!("{r:?}") };
    let d = devices.iter().find(|d| d.node_id == node).expect("Gerät");
    d.grants.iter().map(|g| g.capability.clone()).collect()
}

/// Koppelt `guest` mit `host`; der Host bestätigt mit `full_access`, der Gast tritt mit
/// `guest_full` bei.
async fn pair(host: &Daemon, guest: &Daemon, full_access: bool, guest_full: bool) {
    let code = match host.request(Request::PairInvite).await {
        Response::PairInvite { code, .. } => code,
        other => panic!("{other:?}"),
    };
    let mut sub = host.subscribe();
    let join = {
        let guest = guest.clone();
        tokio::spawn(async move { guest.request(Request::PairJoin { code, full_access: guest_full }).await })
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(ev) = sub.next().await {
            if matches!(ev, Event::PairConfirm { .. }) {
                break;
            }
        }
    })
    .await
    .expect("Bestätigung angefragt");
    let r = host.request(Request::PairConfirm { accept: true, full_access }).await;
    assert!(matches!(r, Response::Success { .. }), "{r:?}");
    assert!(matches!(join.await.unwrap(), Response::Paired { .. }));
}

async fn wait_rights(host: &Daemon, node: &str, want: &str) {
    for _ in 0..100 {
        if rights(&host.request(Request::PairList).await, node).iter().any(|c| c == want) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("Recht {want} wurde nicht vergeben");
}

#[tokio::test(flavor = "multi_thread")]
async fn vollzugriff_vergeben_nutzen_und_entziehen() {
    let tmp = tempfile::tempdir().unwrap();
    let pc_root = tmp.path().join("pc");
    std::fs::create_dir_all(pc_root.join("Dokumente")).unwrap();
    std::fs::write(pc_root.join("Dokumente/brief.txt"), b"Hallo").unwrap();
    let pc = start(&pc_root, "PC").await;
    let phone = start(&tmp.path().join("handy"), "Handy").await;
    // PC bestätigt mit Vollzugriff, das Handy tritt ohne bei
    pair(&pc, &phone, true, false).await;
    let phone_id = phone.node_id().to_string();
    wait_rights(&pc, &phone_id, "files.delete").await;
    let r = rights(&pc.request(Request::PairList).await, &phone_id);
    for want in ["files.read", "files.write", "files.delete", "clipboard.write"] {
        assert!(r.iter().any(|c| c == want), "{want} fehlt: {r:?}");
    }
    assert!(!r.iter().any(|c| c == "files.purge" || c == "admin"), "nie endgültig löschen oder verwalten: {r:?}");
    // Umgekehrt nichts: das Handy hat dem PC keinen Vollzugriff gegeben
    let back = rights(&phone.request(Request::PairList).await, &pc.node_id());
    assert!(!back.iter().any(|c| c == "files.write"), "{back:?}");

    // Aus der Ferne: anlegen, umbenennen, in den Papierkorb löschen
    let share = "Alle Dateien".to_string();
    let op = |op: RemoteOp| phone.request(Request::RemoteOp { device: "PC".into(), op });
    let r = op(RemoteOp::Mkdir { share: share.clone(), parent: "Dokumente".into(), name: "Neu".into() }).await;
    assert!(code(&r).is_none(), "{r:?}");
    assert!(pc_root.join("Dokumente/Neu").is_dir());
    let r =
        op(RemoteOp::Rename { share: share.clone(), path: "Dokumente/brief.txt".into(), new_name: "Brief.txt".into() })
            .await;
    assert!(code(&r).is_none(), "{r:?}");
    let r = op(RemoteOp::Trash { share: share.clone(), paths: vec!["Dokumente/Brief.txt".into()] }).await;
    assert!(code(&r).is_none(), "{r:?}");
    assert!(!pc_root.join("Dokumente/Brief.txt").exists(), "liegt im Papierkorb");
    // Endgültig löschen bleibt verboten
    std::fs::write(pc_root.join("Dokumente/rest.txt"), b"x").unwrap();
    let r = op(RemoteOp::Purge { share: share.clone(), paths: vec!["Dokumente/rest.txt".into()] }).await;
    assert_eq!(code(&r), Some(ErrorCode::PermissionDenied), "{r:?}");
    assert!(pc_root.join("Dokumente/rest.txt").exists());
    // Snaps eigene Daten (Schlüssel, Datenbank) bleiben unerreichbar
    let r = op(RemoteOp::Trash { share: share.clone(), paths: vec!["data".into()] }).await;
    assert!(code(&r).is_some(), "Snap-Daten dürfen nicht gelöscht werden: {r:?}");
    assert!(pc_root.join("data").is_dir());

    // Entziehen: sofort gesperrt
    let r = pc.request(Request::PairFullAccess { device: "Handy".into(), enable: false }).await;
    assert!(matches!(r, Response::Success { .. }), "{r:?}");
    let r = op(RemoteOp::Mkdir { share, parent: "Dokumente".into(), name: "Zweiter".into() }).await;
    assert!(code(&r).is_some(), "nach dem Entziehen gesperrt: {r:?}");
    assert!(!pc_root.join("Dokumente/Zweiter").exists());
    let r = rights(&pc.request(Request::PairList).await, &phone_id);
    assert!(!r.iter().any(|c| c == "files.write" || c == "clipboard.write"), "{r:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn vollzugriff_beim_beitreten_und_nur_lokal() {
    let tmp = tempfile::tempdir().unwrap();
    let pc = start(&tmp.path().join("pc"), "PC").await;
    let phone = start(&tmp.path().join("handy"), "Handy").await;
    // Ohne Haken: Standardrechte (kein Schreiben)
    pair(&pc, &phone, false, true).await;
    let phone_id = phone.node_id().to_string();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let r = rights(&pc.request(Request::PairList).await, &phone_id);
    assert!(!r.iter().any(|c| c == "files.write"), "ohne Haken kein Vollzugriff: {r:?}");
    // Der Beitretende hat dem Host Vollzugriff gegeben
    let back = rights(&phone.request(Request::PairList).await, &pc.node_id());
    assert!(back.iter().any(|c| c == "files.write"), "{back:?}");
    // Unbekanntes Gerät: Fehler, keine Rechte für Fremde
    let r = pc.request(Request::PairFullAccess { device: "Fremd".into(), enable: true }).await;
    assert_eq!(code(&r), Some(ErrorCode::NotFound), "{r:?}");
}
