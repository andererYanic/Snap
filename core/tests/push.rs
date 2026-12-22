//! Push-Wecken: Adresstausch über das authentifizierte Ops-Protokoll (`RemoteOp::PushSet`).
//! Angriffstests: nur gekoppelte Geräte, strenge Adress-/Schlüsselprüfung, Fremde ohne Antwort.
//! Das eigentliche Wecken (HTTP an den Push-Dienst) prüfen die Unit-Tests in `push.rs`; hier geht
//! es ohne Netz nur um das Gate und die Speicherung über echte Daemons.

use iroh::{endpoint::presets, Endpoint, RelayMode};
use space_core::api::error::ErrorCode;
use space_core::ipc::{Request, Response};
use space_core::{Config, Daemon};
use std::path::Path;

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

fn code(r: &Response) -> Option<ErrorCode> {
    match r {
        Response::Error { code, .. } => Some(*code),
        _ => None,
    }
}

fn reg(url: &str) -> Request {
    Request::PushRegister { device: "PC".into(), url: url.into(), wake_key: "ab".repeat(32) }
}

#[tokio::test(flavor = "multi_thread")]
async fn push_register_gate_and_validation() {
    let tmp = tempfile::tempdir().unwrap();
    let a = start(&tmp.path().join("a"), "PC").await;
    let b = start(&tmp.path().join("b"), "Handy").await;
    pair(&a, &b).await;

    // Gültige Registrierung: das Handy hinterlegt seine Push-Adresse beim PC.
    assert!(matches!(b.request(reg("https://ntfy.sh/geheim")).await, Response::Success { .. }));

    // Ungültige Adressen werden abgewiesen (kein http, keine IP, kein localhost, keine Zugangsdaten).
    for bad in [
        "http://ntfy.sh/x",
        "https://127.0.0.1/x",
        "https://localhost/x",
        "https://user:pw@ntfy.sh/x",
        "https://ntfy.sh/x#frag",
    ] {
        assert_eq!(code(&b.request(reg(bad)).await), Some(ErrorCode::InvalidInput), "{bad}");
    }

    // Ungültiger Weck-Schlüssel (kein 64-stelliges Hex) → abgewiesen.
    assert_eq!(
        code(
            &b.request(Request::PushRegister {
                device: "PC".into(),
                url: "https://ntfy.sh/x".into(),
                wake_key: "zz".into(),
            })
            .await
        ),
        Some(ErrorCode::InvalidInput),
    );

    // Entfernen klappt.
    assert!(matches!(b.request(Request::PushUnregister { device: "PC".into() }).await, Response::Success { .. }));

    // Entkoppelt: keine Registrierung mehr möglich.
    a.request(Request::PairRemove { device: "Handy".into() }).await;
    assert!(code(&b.request(reg("https://ntfy.sh/geheim")).await).is_some());

    a.shutdown().await;
    b.shutdown().await;
}

/// Fremde (nicht gekoppelte) Gegenstelle kann keine Push-Adresse hinterlegen.
#[tokio::test(flavor = "multi_thread")]
async fn push_stranger_rejected() {
    use space_core::ipc::{read_frame_max, write_frame_max};
    use space_core::remote_ops::{OpsReply, OPS_ALPN};
    let tmp = tempfile::tempdir().unwrap();
    let a = start(&tmp.path().join("a"), "PC").await;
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
        let req = serde_json::json!({
            "v": 1,
            "op": { "op": "PushSet", "url": "https://ntfy.sh/x", "wake_key": "ab".repeat(32) }
        });
        write_frame_max(&mut s, &req, 64 * 1024).await?;
        s.finish()?;
        read_frame_max::<_, OpsReply>(&mut r, 64 * 1024).await
    }
    .await;
    assert!(got.is_err(), "Fremder bekommt keine Antwort: {got:?}");
    a.shutdown().await;
}
