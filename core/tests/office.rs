//! OnlyOffice-Fernöffnen (`RemoteOfficeOpen`) über echte Daemons – Angriffstests für das
//! Rechte- und Validierungs-Gate: ohne `office.open` kein Öffnen, Bearbeiten nur mit
//! `files.write`, keine Pfadtricks, entkoppelt abgewiesen. Das HTTP-/JWT-/SSRF-Verhalten des
//! Host-Endpunkts prüfen die Unit-Tests in `office.rs`.

use iroh::{endpoint::presets, Endpoint, RelayMode};
use space_core::api::error::ErrorCode;
use space_core::ipc::{Request, Response};
use space_core::{Config, Daemon};
use std::path::{Path, PathBuf};

async fn start(root: &Path, name: &str) -> Daemon {
    let mut c = Config::portable(root);
    c.use_relay = false;
    c.bind_port = None;
    c.connect_timeout_secs = 3;
    c.device_name = name.into();
    c.live_connections = false;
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

async fn setup(tmp: &Path) -> (Daemon, Daemon, PathBuf) {
    let share = tmp.join("fotos");
    std::fs::create_dir_all(share.join("2024")).unwrap();
    std::fs::write(share.join("2024/brief.docx"), b"PKdocx").unwrap();
    std::fs::create_dir_all(tmp.join("geheim")).unwrap();
    std::fs::write(tmp.join("geheim/passwort.txt"), b"x").unwrap();
    let a = start(&tmp.join("a"), "PC").await;
    let b = start(&tmp.join("b"), "Handy").await;
    pair(&a, &b).await;
    assert!(matches!(
        a.request(Request::ShareAdd { path: share.clone(), name: Some("Fotos".into()), devices: None }).await,
        Response::ShareAdded { .. }
    ));
    (a, b, std::fs::canonicalize(&share).unwrap())
}

fn open(share: &str, path: &str, write: bool) -> Request {
    Request::RemoteOfficeOpen { device: "PC".into(), share: share.into(), path: path.into(), write }
}

#[tokio::test(flavor = "multi_thread")]
async fn office_open_rights_and_validation() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b, share) = setup(tmp.path()).await;

    // Ohne office.open: schon das Ansehen ist verboten (files.read allein genügt nicht).
    assert_eq!(code(&b.request(open("Fotos", "2024/brief.docx", false)).await), Some(ErrorCode::PermissionDenied));

    // Mit office.open (geräteweit) und vorhandenem files.read: Rechte reichen, es geht bis zur
    // Office-Schicht – die ist im Test nicht eingerichtet, also „Unavailable“ (kein PermissionDenied mehr).
    grant(&a, &b, "office.open", None).await;
    assert_eq!(code(&b.request(open("Fotos", "2024/brief.docx", false)).await), Some(ErrorCode::Unavailable));

    // Bearbeiten verlangt zusätzlich files.write; fehlt es, bleibt es verboten.
    assert_eq!(code(&b.request(open("Fotos", "2024/brief.docx", true)).await), Some(ErrorCode::PermissionDenied));
    grant(&a, &b, "files.write", Some(&share)).await;
    assert_eq!(code(&b.request(open("Fotos", "2024/brief.docx", true)).await), Some(ErrorCode::Unavailable));

    // Pfadtricks: nie außerhalb der Freigabe.
    for bad in ["../geheim/passwort.txt", "/etc/passwd", "2024/../../geheim", ""] {
        assert_eq!(code(&b.request(open("Fotos", bad, false)).await), Some(ErrorCode::InvalidInput), "{bad}");
    }
    assert!(tmp.path().join("geheim/passwort.txt").exists());

    // Unbekannte Freigabe.
    assert_eq!(code(&b.request(open("Steuer", "x.docx", false)).await), Some(ErrorCode::NotFound));

    // Entkoppelt: keine Fernsteuerung mehr.
    a.request(Request::PairRemove { device: "Handy".into() }).await;
    assert!(code(&b.request(open("Fotos", "2024/brief.docx", false)).await).is_some());

    a.shutdown().await;
    b.shutdown().await;
}

/// Fremde (nicht gekoppelte) Gegenstelle bekommt keine Antwort auf dem Ops-Protokoll.
#[tokio::test(flavor = "multi_thread")]
async fn office_stranger_rejected() {
    use space_core::ipc::{read_frame_max, write_frame_max};
    use space_core::remote_ops::{OpsReply, OPS_ALPN};
    let tmp = tempfile::tempdir().unwrap();
    let (a, _b, _share) = setup(tmp.path()).await;
    let a_addr = a.network().endpoint().addr();
    let stranger = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .bind_addr("127.0.0.1:0")
        .unwrap()
        .bind()
        .await
        .unwrap();
    let conn = stranger.connect(a_addr, OPS_ALPN).await.unwrap();
    let got = async {
        let (mut s, mut r) = conn.open_bi().await?;
        let req =
            serde_json::json!({"v":1,"op":{"op":"OfficeOpen","share":"Fotos","path":"2024/brief.docx","write":true}});
        write_frame_max(&mut s, &req, 64 * 1024).await?;
        s.finish()?;
        read_frame_max::<_, OpsReply>(&mut r, 64 * 1024).await
    }
    .await;
    assert!(got.is_err(), "Fremder bekommt keine Antwort: {got:?}");
    a.shutdown().await;
}
