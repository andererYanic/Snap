//! Snap Drop: Dateien an Personen in der Nähe senden.
//!
//! Protokoll und Dienst kommen aus der Bibliothek `snap-drop` (Git-Submodul `drop/`, Repository
//! `andererYanic/Snap-Drop`; Entwurf und Risiken: `drop/docs/DROP.md`). Hier steht nur die
//! Anbindung an Snap: Datenbank als Speicher, Ereignisbus, Medien- und Archivwerkzeuge.
//!
//! Getrennt vom Koppeln: Drop gibt nie Rechte auf Freigaben, es überträgt nur ausdrücklich
//! angebotene und angenommene Dateien.

use crate::database::DatabaseManager;
use crate::events::Event;
use anyhow::Result;
use snap_drop::{ContactRow, DropEvent, DropHost, DropStore};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use snap_drop::api::{DropRequest, DropResponse};
pub use snap_drop::service::DropEnv;
pub use snap_drop::{discovery, identity, service, wake, wire};
pub use snap_drop::{
    BlockedSender, ContactInfo, DropOptions, DropService, DropStatus, HistoryItem, HotspotOffer, IncomingOffer, Mode,
    NearbyPeer, OfferedFile, SendResult, WakeKey,
};

/// Anbindung für den Drop-Dienst: Snaps Datenbank, Ereignisbus und Werkzeuge.
pub fn env(db: Arc<DatabaseManager>) -> DropEnv {
    let bus = db.clone();
    DropEnv { store: db, events: Arc::new(move |e| bus.events().emit(e.into())), host: Arc::new(SnapHost) }
}

/// Abgelaufene empfangene Dateien in den Papierkorb (nur normale Dateien, nie über Symlinks;
/// verschobene oder gelöschte Dateien werden übersprungen). Blockierend.
pub(crate) fn expire_due(inner: &crate::daemon::DaemonInner) {
    let now = crate::database::now_unix();
    let Ok(paths) = inner.db.take_expired_drops(now, 500) else { return };
    let mut n = 0;
    for p in paths {
        let path = std::path::Path::new(&p);
        let regular = std::fs::symlink_metadata(path).map(|m| m.is_file()).unwrap_or(false);
        if regular && inner.files.trash.trash(path).is_ok() {
            n += 1;
        }
    }
    if n > 0 {
        tracing::info!("Snap Drop: {n} abgelaufene Datei(en) in den Papierkorb gelegt");
    }
}

/// Snaps gehärtete Medien- und Archivmodule für Drop.
struct SnapHost;

impl DropHost for SnapHost {
    fn free_space(&self, dir: &Path) -> Result<u64> {
        crate::fileops::archive::free_space(dir)
    }

    fn detect(&self, head: &[u8], name: &str) -> (bool, Option<&'static str>) {
        let (kind, mime) = crate::media::detect(head, name);
        (kind == crate::media::MediaKind::Image, mime)
    }

    fn thumbnail(&self, path: &Path, edge: u32) -> Option<image::RgbImage> {
        let file = std::fs::File::open(path).ok()?;
        crate::media::render_thumbnail_limited(std::io::BufReader::new(file), edge, 64 * 1024 * 1024).ok()
    }

    fn pack_folder(&self, children: &[PathBuf], work: &Path, name: &str) -> Result<PathBuf> {
        let progress = crate::fileops::ops::Progress::default();
        Ok(crate::fileops::archive::compress_into(children, work, Some(name), &progress)?.archive)
    }

    fn unpack_folder(&self, zip: &Path) -> Result<PathBuf> {
        let limits = zip.parent().map(crate::fileops::archive::Limits::for_target).transpose()?;
        let progress = crate::fileops::ops::Progress::default();
        Ok(crate::fileops::archive::extract(zip, None, limits, &progress)?.dir)
    }
}

impl DropStore for DatabaseManager {
    fn setting(&self, key: &str) -> Result<Option<i64>> {
        Ok(self.settings()?.into_iter().find(|(k, _)| k == key).map(|(_, v)| v))
    }
    fn put_setting(&self, key: &str, value: Option<i64>) -> Result<()> {
        DatabaseManager::put_setting(self, key, value)
    }
    fn meta(&self, key: &str) -> Result<Option<String>> {
        self.drop_meta(key)
    }
    fn set_meta(&self, key: &str, value: Option<&str>) -> Result<()> {
        self.set_drop_meta(key, value)
    }
    fn contacts(&self) -> Result<Vec<ContactRow>> {
        self.drop_contacts()
    }
    fn upsert_contact(&self, c: &ContactRow) -> Result<()> {
        self.upsert_drop_contact(c)
    }
    fn set_contact_remote_ok(&self, key: &str, ok: bool) -> Result<bool> {
        self.set_drop_contact_remote_ok(key, ok)
    }
    fn set_contact_alias(&self, key: &str, alias: Option<&str>) -> Result<bool> {
        self.set_drop_contact_alias(key, alias)
    }
    fn remove_contact(&self, key: &str) -> Result<bool> {
        self.remove_drop_contact(key)
    }
    fn blocked(&self) -> Result<Vec<snap_drop::store::BlockedRow>> {
        self.drop_blocked()
    }
    fn is_blocked(&self, key: &str) -> Result<bool> {
        self.is_drop_blocked(key)
    }
    fn block(&self, key: &str, name: &str, now: i64) -> Result<()> {
        self.block_drop(key, name, now)
    }
    fn unblock(&self, key: &str) -> Result<bool> {
        self.unblock_drop(key)
    }
    fn add_history(&self, peer: &str, kind: &str, files: &[String]) -> Result<()> {
        self.add_drop_history(peer, kind, files)
    }
    fn history(&self, limit: usize) -> Result<Vec<snap_drop::store::HistoryRow>> {
        self.drop_history(limit)
    }
    fn clear_history(&self) -> Result<()> {
        self.clear_drop_history()
    }
    fn add_expiry(&self, paths: &[String], expires_at: i64) -> Result<()> {
        self.add_drop_expiry(paths, expires_at)
    }
}

impl From<DropEvent> for Event {
    fn from(e: DropEvent) -> Self {
        match e {
            DropEvent::DropOffer { id, name, contact, code, files, total, kinds, preview, expire, names, link } => {
                Event::DropOffer { id, name, contact, code, files, total, kinds, preview, expire, names, link }
            }
            DropEvent::DropOfferClosed { id, reason } => Event::DropOfferClosed { id, reason },
            DropEvent::DropSending { id, code } => Event::DropSending { id, code },
            DropEvent::DropWaking { id, peer } => Event::DropWaking { id, peer },
            DropEvent::DropProgress { id, incoming, done_bytes, total_bytes } => {
                Event::DropProgress { id, incoming, done_bytes, total_bytes }
            }
            DropEvent::DropFinished { id, incoming, ok, peer, files, error, can_save_contact, text, link } => {
                Event::DropFinished { id, incoming, ok, peer, files, error, can_save_contact, text, link }
            }
            DropEvent::DropVisibilityChanged { mode, until } => Event::DropVisibilityChanged { mode, until },
            DropEvent::DropNearbyChanged => Event::DropNearbyChanged,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Die JSON-Form der Ereignisse ist Schnittstelle zu den Apps: muss nach der Umwandlung
    /// gleich bleiben.
    #[test]
    fn ereignisse_behalten_ihre_json_form() {
        let samples = vec![
            DropEvent::DropOffer {
                id: 1,
                name: "Ben".into(),
                contact: None,
                code: "123456".into(),
                files: 2,
                total: 9,
                kinds: vec!["image".into()],
                preview: true,
                expire: Some(60),
                names: vec!["a.jpg".into()],
                link: None,
            },
            DropEvent::DropOfferClosed { id: 1, reason: "timeout".into() },
            DropEvent::DropSending { id: 2, code: "654321".into() },
            DropEvent::DropWaking { id: 2, peer: "Ben".into() },
            DropEvent::DropProgress { id: 2, incoming: false, done_bytes: 1, total_bytes: 2 },
            DropEvent::DropFinished {
                id: 2,
                incoming: true,
                ok: true,
                peer: "Anna".into(),
                files: vec!["/x".into()],
                error: None,
                can_save_contact: true,
                text: Some("hi".into()),
                link: Some("https://example.org".into()),
            },
            DropEvent::DropVisibilityChanged { mode: "off".into(), until: None },
            DropEvent::DropNearbyChanged,
        ];
        for d in samples {
            let a = serde_json::to_value(&d).unwrap();
            let b = serde_json::to_value(Event::from(d)).unwrap();
            assert_eq!(a, b);
        }
    }
}
