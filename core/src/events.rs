//! Ereignis-Stream für Live-Updates der Oberflächen.
//!
//! Ereignisse entstehen in der Datenbankschicht direkt nach dem Commit jeder Änderung –
//! so kann keine Aufrufstelle ein Ereignis vergessen. Abonnenten (Desktop/Mobile über
//! IPC oder FFI) erhalten sie über einen Broadcast-Kanal. Langsame Abonnenten verlieren
//! alte Ereignisse und bekommen stattdessen `Lagged` – sie laden dann neu.

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

/// Kapazität des Kanals. Ein Abonnent, der mehr als so viele Ereignisse zurückliegt,
/// erhält `Lagged`.
const CAPACITY: usize = 1024;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type")]
pub enum Event {
    /// Eigene Freigaben haben sich geändert (veröffentlicht, gelöscht, endgültig entfernt).
    LocalCatalogChanged,
    /// Dateilisten anderer Geräte haben sich geändert.
    RemoteCatalogChanged {
        new_entries: usize,
    },
    /// Ein Peer ist erreichbar geworden oder nicht mehr erreichbar.
    PeerStatusChanged {
        node_id: String,
        status: String,
    },
    JobQueued {
        job_id: i64,
    },
    JobCompleted {
        job_id: i64,
    },
    JobFailed {
        job_id: i64,
        error: String,
    },
    JobRemoved {
        job_id: i64,
    },
    DevicePaired {
        node_id: String,
        name: String,
    },
    DeviceRemoved {
        node_id: String,
    },
    /// Ein Gerät will sich mit dem Einladungscode koppeln: Prüfcode vergleichen und bestätigen.
    PairConfirm {
        code: String,
        name: String,
    },
    /// Die wartende Bestätigung ist erledigt (abgelehnt oder abgelaufen).
    PairConfirmClosed,
    /// Dieses Gerät koppelt sich gerade: Prüfcode, der auf dem anderen Gerät zu bestätigen ist.
    PairCode {
        code: String,
    },
    /// Ein eigenes Gerät hat etwas in die Zwischenablage gelegt (nur an lokale Oberflächen).
    ClipboardReceived {
        node_id: String,
        name: String,
        text: String,
    },
    /// Zwei-Wege-Sync: viele Löschungen auf einmal wurden angehalten und warten auf Bestätigung.
    SyncHeld {
        pin_id: i64,
        share: String,
        deletes: usize,
    },
    /// Der Tresor wurde gesperrt (automatisch oder auf Wunsch).
    VaultLocked,
    /// Ein eigenes Gerät lässt dieses klingeln (Gerät finden); `secs == 0` heißt: aufhören.
    Ring {
        node_id: String,
        name: String,
        secs: u32,
    },
    /// Die Gegenseite hat die Kopplung aufgehoben; hier wurde daraufhin ebenfalls entkoppelt.
    DeviceUnpairedByPeer {
        node_id: String,
        name: String,
    },
    /// Eine Ordner-Freigabe wurde (neu) gescannt.
    ShareScanned {
        name: String,
        changed: usize,
        deleted: usize,
        total: usize,
    },
    /// Pins wurden abgeglichen (neue Downloads, entfernte Kopien, Konflikte).
    PinsChanged {
        queued: usize,
        removed: usize,
        conflicts: usize,
    },
    /// Rechte eines Geräts wurden geändert.
    GrantsChanged {
        node_id: String,
    },
    /// Fortschritt einer Dateioperation (höchstens 4× pro Sekunde).
    FileOpProgress {
        job: u64,
        done_files: u64,
        total_files: u64,
        done_bytes: u64,
        total_bytes: u64,
    },
    /// Dateioperation beendet (erfolgreich, fehlgeschlagen oder abgebrochen).
    FileOpFinished {
        job: u64,
        ok: bool,
        message: String,
    },
    /// Ein Gerät hat mehr Änderungen angefragt als erlaubt – wartet auf Bestätigung.
    ApprovalRequested {
        id: i64,
        node_id: String,
        summary: String,
    },
    /// Ein Upload-Auftrag hat seinen Zustand geändert ('pending' | 'done' | 'failed').
    UploadChanged {
        id: i64,
        state: String,
        message: String,
    },
    /// Eine Sicherung ist fertig (oder fehlgeschlagen).
    BackupFinished {
        id: String,
        ok: bool,
        message: String,
    },
    /// Fortschritt der Duplikatsuche (höchstens 2× pro Sekunde).
    DuplicateScanProgress {
        done_bytes: u64,
        total_bytes: u64,
    },
    /// Eine Einstellung wurde zur Laufzeit geändert.
    SettingChanged {
        key: String,
        value: i64,
    },
    /// Snap Drop: Ein Angebot wartet auf Annehmen oder Ablehnen.
    DropOffer {
        id: u64,
        /// Bereinigter, vom Absender gewählter Name.
        name: String,
        /// Name des gespeicherten Kontakts, falls der Absender einer ist (am Schlüssel erkannt).
        contact: Option<String>,
        /// Prüfcode, auf beiden Bildschirmen gleich.
        code: String,
        files: u32,
        total: u64,
        /// Grobe Arten (z. B. `image`, `video`, `pdf`), ohne Doppelungen.
        kinds: Vec<String>,
        preview: bool,
        /// Vorschlag des Senders: nach so vielen Sekunden in den Papierkorb.
        #[serde(default)]
        expire: Option<u32>,
        /// Die ersten (höchstens drei) Dateinamen – bereinigt wie beim Speichern (keine
        /// Steuer- oder Richtungszeichen). Für Mitteilung und Popup; nur entsperrt anzeigen.
        #[serde(default)]
        names: Vec<String>,
        /// Geteilter Link (nur http/https, vom Kern geprüft), damit Popup und App ihn direkt
        /// öffnen können; nur entsperrt anzeigen.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<String>,
    },
    /// Ein Angebot ist ohne Antwort weggefallen (`cancelled`, `timeout`).
    DropOfferClosed {
        id: u64,
        reason: String,
    },
    /// Prüfcode einer ausgehenden Sendung, sobald die Verbindung steht – vor dem Annehmen. Der
    /// Empfänger sieht denselben Code; weicht er ab, sitzt jemand dazwischen.
    DropSending {
        id: u64,
        code: String,
    },
    /// Kontakt war nicht erreichbar und wird über seinen Push-Dienst geweckt (bis zu 30 Sekunden).
    DropWaking {
        id: u64,
        peer: String,
    },
    /// Fortschritt einer Drop-Übertragung (höchstens 4× pro Sekunde).
    DropProgress {
        id: u64,
        incoming: bool,
        done_bytes: u64,
        total_bytes: u64,
    },
    /// Drop-Übertragung beendet.
    DropFinished {
        id: u64,
        incoming: bool,
        ok: bool,
        peer: String,
        /// Gespeicherte Dateien (nur beim Empfang).
        files: Vec<String>,
        error: Option<String>,
        /// Gegenüber kann jetzt als Kontakt gespeichert werden.
        can_save_contact: bool,
        /// Empfangener Text (bereinigt), falls geteilt.
        #[serde(default)]
        text: Option<String>,
        /// Text ist genau ein Link (nur http/https).
        #[serde(default)]
        link: Option<String>,
    },
    /// Sichtbarkeit für Snap Drop hat sich geändert (`off`, `contacts`, `everyone`).
    DropVisibilityChanged {
        mode: String,
        until: Option<i64>,
    },
    /// Die Liste der Geräte in der Nähe hat sich geändert.
    DropNearbyChanged,
    /// Der Abonnent hat Ereignisse verpasst und sollte seinen Zustand neu laden.
    Lagged {
        missed: u64,
    },
}

#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<Event>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self { tx: broadcast::channel(CAPACITY).0 }
    }
}

impl EventBus {
    /// Sendet ein Ereignis. Ohne Abonnenten kostet das praktisch nichts.
    pub fn emit(&self, event: Event) {
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> Subscription {
        Subscription { rx: self.tx.subscribe() }
    }
}

pub struct Subscription {
    rx: broadcast::Receiver<Event>,
}

impl Subscription {
    /// Nächstes Ereignis; `None`, wenn der Bus geschlossen wurde.
    pub async fn next(&mut self) -> Option<Event> {
        match self.rx.recv().await {
            Ok(e) => Some(e),
            Err(broadcast::error::RecvError::Lagged(missed)) => Some(Event::Lagged { missed }),
            Err(broadcast::error::RecvError::Closed) => None,
        }
    }

    /// Nächstes bereits vorliegendes Ereignis, ohne zu warten.
    pub fn try_next(&mut self) -> Option<Event> {
        match self.rx.try_recv() {
            Ok(e) => Some(e),
            Err(broadcast::error::TryRecvError::Lagged(missed)) => Some(Event::Lagged { missed }),
            Err(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn lagging_subscriber_gets_lagged_event() {
        let bus = EventBus::default();
        let mut sub = bus.subscribe();
        for i in 0..(CAPACITY as i64 + 10) {
            bus.emit(Event::JobQueued { job_id: i });
        }
        assert!(matches!(sub.next().await, Some(Event::Lagged { missed: 10 })));
        assert!(matches!(sub.next().await, Some(Event::JobQueued { job_id: 10 })));
    }

    #[test]
    fn events_serialize_with_type_tag() {
        let json =
            serde_json::to_string(&Event::PeerStatusChanged { node_id: "a".into(), status: "online".into() }).unwrap();
        assert_eq!(json, r#"{"type":"PeerStatusChanged","node_id":"a","status":"online"}"#);
    }
}
