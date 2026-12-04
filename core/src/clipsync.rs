//! Zwischenablage am Linux-Desktop automatisch abgleichen (Entscheidung des Nutzers 2026-12-04).
//!
//! - Ein eigener Thread liest die Zwischenablage jede Sekunde (Wayland über das Data-Control-
//!   Protokoll, das Hyprland, Sway und KDE anbieten; sonst X11) und schickt neuen Text an alle
//!   eigenen Geräte ([`crate::clipboard::broadcast`]).
//! - Von einem Gerät Empfangenes legt er direkt in die Zwischenablage – auch ohne geöffnetes Fenster.
//! - Echo-Schutz: was gerade empfangen wurde, geht nicht wieder an alle zurück.
//! - Ohne Bildschirm (Server, Docker) startet er nicht. Der Text wird nie protokolliert.

use crate::daemon::DaemonInner;
use crate::events::Event;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

const POLL: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_secs(30);

/// Startet den Abgleich, falls eine grafische Sitzung da ist.
pub(crate) fn spawn(inner: &Arc<DaemonInner>) {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_none() {
        return;
    }
    let (tx, rx) = mpsc::channel::<String>();
    // Empfangenes an den Thread weiterreichen (er besitzt die Zwischenablage)
    let mut sub = inner.db.events().subscribe();
    tokio::spawn(async move {
        while let Some(ev) = sub.next().await {
            if let Event::ClipboardReceived { text, .. } = ev {
                if tx.send(text).is_err() {
                    return;
                }
            }
        }
    });
    let weak = Arc::downgrade(inner);
    let rt = tokio::runtime::Handle::current();
    let _ = std::thread::Builder::new().name("snap-clipboard".into()).spawn(move || run(weak, rt, rx));
}

fn run(weak: std::sync::Weak<DaemonInner>, rt: tokio::runtime::Handle, rx: mpsc::Receiver<String>) {
    loop {
        let mut cb = match arboard::Clipboard::new() {
            Ok(cb) => cb,
            Err(e) => {
                tracing::debug!("Zwischenablage nicht erreichbar: {e}");
                if wait_or_stop(&weak, RETRY) {
                    return;
                }
                continue;
            }
        };
        // Was beim Start schon drin ist, nicht verschicken – nur merken
        if let (Ok(t), Some(inner)) = (cb.get_text(), weak.upgrade()) {
            inner.clipboard.note(&t);
        }
        loop {
            let Some(inner) = weak.upgrade() else { return };
            // Empfangenes übernehmen (der Echo-Schutz ist schon beim Empfang gesetzt)
            while let Ok(text) = rx.try_recv() {
                if let Err(e) = cb.set_text(text) {
                    tracing::debug!("Zwischenablage nicht setzbar: {e}");
                }
            }
            match cb.get_text() {
                Ok(t) => {
                    let _g = rt.enter();
                    crate::clipboard::broadcast(&inner, t);
                }
                Err(arboard::Error::ContentNotAvailable) => {}
                Err(e) => {
                    tracing::debug!("Zwischenablage nicht lesbar, neu verbinden: {e}");
                    break;
                }
            }
            drop(inner);
            std::thread::sleep(POLL);
        }
        if wait_or_stop(&weak, RETRY) {
            return;
        }
    }
}

/// Wartet; `true`, wenn der Dienst inzwischen beendet ist.
fn wait_or_stop(weak: &std::sync::Weak<DaemonInner>, d: Duration) -> bool {
    std::thread::sleep(d);
    weak.upgrade().is_none()
}
