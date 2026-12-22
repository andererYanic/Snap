//! Fernoperationen auf Dateien in Freigaben (Protokoll `snap/ops/1`).
//!
//! Ein gekoppeltes Gerät darf innerhalb einer Freigabe umbenennen, verschieben, kopieren,
//! Ordner anlegen, Archive entpacken, in den Papierkorb legen und – mit eigenem Recht –
//! endgültig löschen.
//!
//! Sicherheit:
//! - Identität aus TLS; nicht gekoppelte Gegenstellen werden vor dem Lesen getrennt.
//! - Pfade sind relativ zur Freigabe (strenge Prüfung, kein `..`, keine absoluten Pfade);
//!   Symlinks auf dem Weg werden abgelehnt, das Ziel wird zusätzlich kanonisiert geprüft.
//! - Jede Operation läuft durch die zentrale Rechteprüfung (`files.write`, `files.read`,
//!   `files.delete`, `files.purge`, jeweils ordnergebunden) und landet im Audit-Log.
//! - Löschen landet im Papierkorb; endgültig nur mit `files.purge` (nie Standard).
//! - Massenschutz: mehr als `ops_hourly_limit` veränderte Dateien pro Gerät und Stunde werden
//!   angehalten, bis der Nutzer am Zielgerät bestätigt.
//! - Nachrichten ≤ 64 KiB, strikte Typen, Zeitlimits, höchstens 4 Operationen gleichzeitig.
//! - Entpacken: Grenzen des Archivmoduls (Einträge, Größe, Verhältnis, Zip-Slip, keine Links),
//!   Massenschutz zählt die Einträge, höchstens ein Entpacken je Gerät, 5 falsche Passwörter je
//!   Archiv und Stunde. Passwörter nie in Protokollen oder der Datenbank (angehaltene Anfragen
//!   halten sie höchstens eine Stunde im Speicher).

use crate::api::auth::{authorize, Caller, Capability};
use crate::api::error::{code_of, ApiError, ErrorCode};
use crate::api_bail;
use crate::daemon::DaemonInner;
use crate::fileops::jobs::FileOp;
use crate::fileops::ops::{measure, validate_name, Conflict};
use crate::ipc::{read_frame_max, write_frame_max, Response};
use crate::ledger::{validate_rel_path, validate_share_name};
use crate::network::endpoint_addr;
use anyhow::{Context, Result};
use iroh::endpoint::Connection;
use iroh::protocol::{AcceptError, ProtocolHandler};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

pub const OPS_ALPN: &[u8] = b"snap/ops/1";
pub const PROTOCOL_VERSION: u32 = 1;
const MAX_FRAME: u32 = 64 * 1024;
/// Höchstzahl Pfade pro Fernoperation.
pub const MAX_PATHS: usize = 1_000;
const IO_TIMEOUT: Duration = Duration::from_secs(10);
/// So lange wartet der Auftraggeber auf das Ergebnis (große Kopien).
pub(crate) const REPLY_TIMEOUT: Duration = Duration::from_secs(600);
const MAX_CONCURRENT: usize = 4;
const WINDOW: Duration = Duration::from_secs(3600);

/// Eine Fernoperation. Pfade relativ zur Freigabe; `""` steht für die Wurzel (nur als Ziel).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "op", deny_unknown_fields)]
pub enum RemoteOp {
    Rename {
        share: String,
        path: String,
        new_name: String,
    },
    Move {
        share: String,
        paths: Vec<String>,
        dest_dir: String,
        #[serde(default)]
        conflict: Conflict,
    },
    Copy {
        share: String,
        paths: Vec<String>,
        dest_dir: String,
        #[serde(default)]
        conflict: Conflict,
    },
    Mkdir {
        share: String,
        parent: String,
        name: String,
    },
    /// In den Papierkorb des Zielgeräts.
    Trash {
        share: String,
        paths: Vec<String>,
    },
    /// Endgültig löschen (Recht `files.purge`).
    Purge {
        share: String,
        paths: Vec<String>,
    },
    /// Hochladen: Das Zielgerät holt den Inhalt `hash` (BLAKE3) vom Auftraggeber und legt ihn
    /// als `dest_dir/name` ab (Recht `files.write`). Fehlende Ordner werden angelegt.
    Import {
        share: String,
        dest_dir: String,
        name: String,
        hash: String,
        size: u64,
        #[serde(default = "keep_both")]
        conflict: Conflict,
    },
    /// Archiv (ZIP, TAR, TAR.GZ) in einen neuen Ordner daneben entpacken (Rechte `files.read` am
    /// Archiv, `files.write` im Ordner). Das Passwort reist nur in der verschlüsselten Verbindung,
    /// erscheint nie in Protokollen und wird nie gespeichert.
    Extract {
        share: String,
        archive: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password: Option<crate::fileops::archive::Password>,
    },
    /// Öffentlichen Freigabe-Link für eine Datei der Freigabe erstellen. Das Zielgerät verschlüsselt
    /// die Datei mit seinen eigenen Zugangsdaten und lädt sie hoch; zurück kommt nur der fertige
    /// Link. Rechte: `link.create` (geräteweit) und `files.read` am Pfad.
    Link {
        share: String,
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        days: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_downloads: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password: Option<String>,
    },
    /// Das Freigabe-Link-Ziel dieses Geräts einrichten (Speicher und Zugangsdaten). Recht `link.admin`.
    LinkSetup {
        settings: crate::links::LinkSettings,
    },
    /// Freigabe-Links dieses Geräts auflisten. Recht `link.create`.
    /// Leere Struct-Variante (nicht Unit), damit `deny_unknown_fields` auch hier Fremdfelder ablehnt.
    LinkList {},
    /// Einen Freigabe-Link dieses Geräts widerrufen. Recht `link.create`.
    LinkRevoke {
        id: String,
    },
    /// Eine Office-Datei der Freigabe mit OnlyOffice öffnen (Editor-Config zurückgeben).
    /// Recht `office.open` + `files.read` (ansehen) bzw. `files.write` (bearbeiten) am Pfad.
    OfficeOpen {
        share: String,
        path: String,
        #[serde(default)]
        write: bool,
    },
    /// Dem Empfänger die eigene Push-Adresse (zum Wecken) samt gemeinsamem Weck-Schlüssel
    /// hinterlegen. Läuft über den schon authentifizierten Ops-Kanal; der Empfänger speichert sie
    /// unter der node_id des Aufrufers. Kein besonderes Recht nötig (nur Kopplung) – das Gerät
    /// gibt damit nur sich selbst preis, wie es geweckt werden möchte.
    PushSet {
        url: String,
        wake_key: String,
    },
    /// Die hinterlegte Push-Adresse wieder entfernen (leere Struct-Variante wegen
    /// `deny_unknown_fields`).
    PushClear {},
}

/// Längstes Archiv-Passwort.
pub const MAX_PASSWORD: usize = 1024;
/// Falsche Passwörter je Gerät und Archiv pro Stunde.
pub const MAX_PASSWORD_FAILURES: usize = 5;

fn keep_both() -> Conflict {
    Conflict::KeepBoth
}

/// Hash aus fremder Eingabe: nur genau 64 Hex-Zeichen. `Hash::from_str` aus iroh-blobs stürzt
/// bei 64 Zeichen mit Mehrbyte-Unicode ab (Panic in data-encoding; gefunden per Fuzzing).
pub fn parse_hash_hex(s: &str) -> Option<iroh_blobs::Hash> {
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    s.parse().ok()
}

/// Größte Datei, die hochgeladen werden kann.
pub const MAX_IMPORT_BYTES: u64 = 1 << 40;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OpsRequest {
    pub v: u32,
    pub op: RemoteOp,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OpsReply {
    pub ok: bool,
    pub code: Option<ErrorCode>,
    pub message: String,
    #[serde(default)]
    pub approval_id: Option<i64>,
    /// Ergebnis (z. B. Pfad der hochgeladenen Datei relativ zur Freigabe).
    #[serde(default)]
    pub result: Option<String>,
}

impl OpsReply {
    fn error(e: &anyhow::Error) -> Self {
        Self { ok: false, code: Some(code_of(e)), message: format!("{e:#}"), approval_id: None, result: None }
    }
}

impl RemoteOp {
    pub fn share(&self) -> &str {
        match self {
            RemoteOp::Rename { share, .. }
            | RemoteOp::Move { share, .. }
            | RemoteOp::Copy { share, .. }
            | RemoteOp::Mkdir { share, .. }
            | RemoteOp::Trash { share, .. }
            | RemoteOp::Purge { share, .. }
            | RemoteOp::Import { share, .. }
            | RemoteOp::Extract { share, .. }
            | RemoteOp::Link { share, .. }
            | RemoteOp::OfficeOpen { share, .. } => share,
            RemoteOp::LinkSetup { .. }
            | RemoteOp::LinkList {}
            | RemoteOp::LinkRevoke { .. }
            | RemoteOp::PushSet { .. }
            | RemoteOp::PushClear {} => "",
        }
    }

    /// Link- und Office-Operationen laufen über einen eigenen Zweig (keine Freigabe-/Massenschutz-Maschinerie).
    fn is_special(&self) -> bool {
        matches!(
            self,
            RemoteOp::Link { .. }
                | RemoteOp::LinkSetup { .. }
                | RemoteOp::LinkList {}
                | RemoteOp::LinkRevoke { .. }
                | RemoteOp::OfficeOpen { .. }
                | RemoteOp::PushSet { .. }
                | RemoteOp::PushClear {}
        )
    }

    pub fn kind(&self) -> &'static str {
        match self {
            RemoteOp::Rename { .. } => "ops.rename",
            RemoteOp::Move { .. } => "ops.move",
            RemoteOp::Copy { .. } => "ops.copy",
            RemoteOp::Mkdir { .. } => "ops.mkdir",
            RemoteOp::Trash { .. } => "ops.trash",
            RemoteOp::Purge { .. } => "ops.purge",
            RemoteOp::Import { .. } => "ops.import",
            RemoteOp::Extract { .. } => "ops.extract",
            RemoteOp::Link { .. } => "link.create",
            RemoteOp::LinkSetup { .. } => "link.setup",
            RemoteOp::LinkList {} => "link.list",
            RemoteOp::LinkRevoke { .. } => "link.revoke",
            RemoteOp::OfficeOpen { .. } => "office.open",
            RemoteOp::PushSet { .. } => "push.set",
            RemoteOp::PushClear {} => "push.clear",
        }
    }

    /// Lesbare Beschreibung für Bestätigung und Audit-Log.
    pub fn summary(&self) -> String {
        let list = |paths: &[String]| {
            let shown: Vec<&str> = paths.iter().take(3).map(String::as_str).collect();
            let more = if paths.len() > 3 { format!(" und {} weitere", paths.len() - 3) } else { String::new() };
            format!("{}{more}", shown.join(", "))
        };
        match self {
            RemoteOp::Rename { share, path, new_name } => format!("{share}/{path} umbenennen in '{new_name}'"),
            RemoteOp::Move { share, paths, dest_dir, .. } => {
                format!("in '{share}' verschieben nach '/{dest_dir}': {}", list(paths))
            }
            RemoteOp::Copy { share, paths, dest_dir, .. } => {
                format!("in '{share}' kopieren nach '/{dest_dir}': {}", list(paths))
            }
            RemoteOp::Mkdir { share, parent, name } => format!("Ordner '{name}' in '{share}/{parent}' anlegen"),
            RemoteOp::Trash { share, paths } => format!("in '{share}' in den Papierkorb: {}", list(paths)),
            RemoteOp::Purge { share, paths } => format!("in '{share}' ENDGÜLTIG löschen: {}", list(paths)),
            RemoteOp::Import { share, dest_dir, name, size, .. } => {
                format!("'{name}' ({:.1} MB) nach '{share}/{dest_dir}' hochladen", *size as f64 / 1e6)
            }
            // Ohne Passwort: die Beschreibung landet im Audit-Log und in Bestätigungen.
            RemoteOp::Extract { share, archive, .. } => format!("'{share}/{archive}' entpacken"),
            // Ohne Passwort: die Beschreibung landet im Audit-Log.
            RemoteOp::Link { share, path, .. } => format!("Öffentlichen Link für '{share}/{path}' erstellen"),
            RemoteOp::LinkSetup { .. } => "Freigabe-Link-Ziel einrichten".to_string(),
            RemoteOp::LinkList {} => "Freigabe-Links auflisten".to_string(),
            RemoteOp::LinkRevoke { id } => format!("Freigabe-Link {id} widerrufen"),
            RemoteOp::OfficeOpen { share, path, write } => {
                format!("'{share}/{path}' mit OnlyOffice {}", if *write { "bearbeiten" } else { "ansehen" })
            }
            RemoteOp::PushSet { .. } => "Push-Adresse zum Wecken hinterlegen".to_string(),
            RemoteOp::PushClear {} => "Push-Adresse zum Wecken entfernen".to_string(),
        }
    }

    /// Statische Prüfung ohne Dateisystem (auch für das Fuzz-Ziel).
    pub fn validate(&self) -> Result<()> {
        let bad = |what: &str| -> anyhow::Error { ApiError::new(ErrorCode::InvalidInput, what.to_string()).into() };
        // Link-Operationen ohne Freigabe-Bezug zuerst prüfen (self.share() ist hier leer).
        match self {
            RemoteOp::LinkList {} => return Ok(()),
            RemoteOp::LinkRevoke { id } => {
                return if id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
                    Err(bad("Ungültige Link-Kennung"))
                } else {
                    Ok(())
                };
            }
            RemoteOp::LinkSetup { settings } => {
                return settings.validate().map_err(|_| bad("Ungültige Freigabe-Einstellungen"));
            }
            RemoteOp::PushClear {} => return Ok(()),
            RemoteOp::PushSet { url, wake_key } => {
                crate::push::PushUrl::parse(url).map_err(|_| bad("Ungültige Push-Adresse"))?;
                return if crate::push::valid_wake_key(wake_key) {
                    Ok(())
                } else {
                    Err(bad("Ungültiger Weck-Schlüssel"))
                };
            }
            _ => {}
        }
        validate_share_name(self.share()).map_err(|_| bad("Ungültiger Freigabe-Name"))?;
        let rel = |p: &str| validate_rel_path(p).map_err(|_| bad("Ungültiger Pfad"));
        let dir = |p: &str| if p.is_empty() { Ok(()) } else { rel(p) };
        let many = |paths: &[String]| -> Result<()> {
            if paths.is_empty() || paths.len() > MAX_PATHS {
                return Err(bad("Ungültige Anzahl Pfade"));
            }
            paths.iter().try_for_each(|p| rel(p))
        };
        match self {
            RemoteOp::Rename { path, new_name, .. } => {
                rel(path)?;
                validate_name(new_name)
            }
            RemoteOp::Move { paths, dest_dir, .. } | RemoteOp::Copy { paths, dest_dir, .. } => {
                many(paths)?;
                dir(dest_dir)
            }
            RemoteOp::Mkdir { parent, name, .. } => {
                dir(parent)?;
                validate_name(name)
            }
            RemoteOp::Trash { paths, .. } | RemoteOp::Purge { paths, .. } => many(paths),
            RemoteOp::Import { dest_dir, name, hash, size, .. } => {
                dir(dest_dir)?;
                validate_name(name)?;
                // Keine versteckten Dateien (.bashrc, .git …) über das Netz anlegen.
                if name.starts_with('.') {
                    return Err(bad("Versteckte Dateien können nicht hochgeladen werden"));
                }
                if parse_hash_hex(hash).is_none() {
                    return Err(bad("Ungültiger Hash"));
                }
                if *size > MAX_IMPORT_BYTES {
                    return Err(bad("Datei ist zu groß"));
                }
                Ok(())
            }
            RemoteOp::Extract { archive, password, .. } => {
                rel(archive)?;
                if !crate::fileops::archive::is_archive_name(archive) {
                    return Err(bad("Kein unterstütztes Archiv (ZIP, TAR, TAR.GZ)"));
                }
                if password.as_ref().is_some_and(|p| p.0.is_empty() || p.0.len() > MAX_PASSWORD) {
                    return Err(bad("Ungültiges Passwort"));
                }
                Ok(())
            }
            RemoteOp::Link { path, days, max_downloads, password, .. } => {
                if path.is_empty() {
                    return Err(bad("Pfad fehlt"));
                }
                rel(path)?;
                if days.is_some_and(|d| d == 0 || d > 3650) {
                    return Err(bad("Ungültige Gültigkeitsdauer"));
                }
                if max_downloads == &Some(0) {
                    return Err(bad("Ungültiges Download-Limit"));
                }
                if password.as_ref().is_some_and(|p| p.is_empty() || p.len() > MAX_PASSWORD) {
                    return Err(bad("Ungültiges Passwort"));
                }
                Ok(())
            }
            RemoteOp::OfficeOpen { path, .. } => {
                if path.is_empty() {
                    return Err(bad("Pfad fehlt"));
                }
                rel(path)
            }
            // Oben bereits mit `return` behandelt.
            RemoteOp::LinkSetup { .. }
            | RemoteOp::LinkList {}
            | RemoteOp::LinkRevoke { .. }
            | RemoteOp::PushSet { .. }
            | RemoteOp::PushClear {} => unreachable!(),
        }
    }
}

/// Dekodiert und prüft eine Anfrage (Fuzz-Ziel).
pub fn decode_request(bytes: &[u8]) -> Result<OpsRequest> {
    let req: OpsRequest = serde_json::from_slice(bytes)?;
    req.op.validate()?;
    Ok(req)
}

/// Absoluter Pfad in einer Freigabe. Symlinks auf dem Weg werden abgelehnt.
pub fn resolve_in_share(root: &Path, rel: &str) -> Result<PathBuf> {
    if rel.is_empty() {
        return Ok(root.to_path_buf());
    }
    if validate_rel_path(rel).is_err() {
        api_bail!(InvalidInput, "Ungültiger Pfad");
    }
    let parts: Vec<&str> = rel.split('/').collect();
    let mut cur = root.to_path_buf();
    for part in &parts[..parts.len() - 1] {
        cur.push(part);
        if std::fs::symlink_metadata(&cur).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
            api_bail!(PermissionDenied, "Pfad führt über einen Symlink");
        }
    }
    Ok(root.join(rel))
}

/// Vorbereitete Operation: absolute Pfade und die nötigen Rechte.
/// Was nach der Prüfung ausgeführt wird.
enum Action {
    File(FileOp),
    Import { dest: PathBuf, name: String, hash: iroh_blobs::Hash, size: u64, conflict: Conflict },
    Extract { archive: PathBuf, password: Option<crate::fileops::archive::Password> },
}

struct Prepared {
    op: Action,
    checks: Vec<(Capability, PathBuf)>,
    /// Pfade, deren Dateien für den Massenschutz zählen.
    weighted: Vec<PathBuf>,
}

fn prepare(inner: &DaemonInner, op: &RemoteOp) -> Result<Prepared> {
    op.validate()?;
    let shares = inner.db.list_shares()?;
    let Some(share) = shares.into_iter().find(|s| s.name == op.share()) else {
        api_bail!(NotFound, "Freigabe '{}' gibt es auf diesem Gerät nicht.", op.share());
    };
    let root = PathBuf::from(&share.root);
    let r = |rel: &str| resolve_in_share(&root, rel);
    let many = |paths: &[String]| paths.iter().map(|p| r(p)).collect::<Result<Vec<_>>>();
    Ok(match op {
        RemoteOp::Rename { path, new_name, .. } => {
            let p = r(path)?;
            Prepared {
                checks: vec![(Capability::FilesWrite, p.clone())],
                weighted: vec![],
                op: Action::File(FileOp::Rename { path: p, new_name: new_name.clone() }),
            }
        }
        RemoteOp::Move { paths, dest_dir, conflict, .. } => {
            let (sources, dest) = (many(paths)?, r(dest_dir)?);
            let mut checks: Vec<_> = sources.iter().map(|p| (Capability::FilesWrite, p.clone())).collect();
            checks.push((Capability::FilesWrite, dest.clone()));
            // „Ersetzen“ legt das alte Ziel in den Papierkorb → braucht auch files.delete.
            if *conflict == Conflict::Replace {
                checks.push((Capability::FilesDelete, dest.clone()));
            }
            Prepared {
                checks,
                weighted: sources.clone(),
                op: Action::File(FileOp::Move { sources, dest, conflict: *conflict }),
            }
        }
        RemoteOp::Copy { paths, dest_dir, conflict, .. } => {
            let (sources, dest) = (many(paths)?, r(dest_dir)?);
            let mut checks: Vec<_> = sources.iter().map(|p| (Capability::FilesRead, p.clone())).collect();
            checks.push((Capability::FilesWrite, dest.clone()));
            if *conflict == Conflict::Replace {
                checks.push((Capability::FilesDelete, dest.clone()));
            }
            Prepared { checks, weighted: vec![], op: Action::File(FileOp::Copy { sources, dest, conflict: *conflict }) }
        }
        RemoteOp::Mkdir { parent, name, .. } => {
            let p = r(parent)?;
            Prepared {
                checks: vec![(Capability::FilesWrite, p.clone())],
                weighted: vec![],
                op: Action::File(FileOp::Mkdir { parent: p, name: name.clone() }),
            }
        }
        RemoteOp::Trash { paths, .. } => {
            let paths = many(paths)?;
            Prepared {
                checks: paths.iter().map(|p| (Capability::FilesDelete, p.clone())).collect(),
                weighted: paths.clone(),
                op: Action::File(FileOp::Trash { paths }),
            }
        }
        RemoteOp::Purge { paths, .. } => {
            let paths = many(paths)?;
            Prepared {
                checks: paths.iter().map(|p| (Capability::FilesPurge, p.clone())).collect(),
                weighted: paths.clone(),
                op: Action::File(FileOp::Delete { paths }),
            }
        }
        RemoteOp::Import { dest_dir, name, hash, size, conflict, .. } => {
            let dest = r(dest_dir)?;
            let mut checks = vec![(Capability::FilesWrite, dest.join(name))];
            if *conflict == Conflict::Replace {
                checks.push((Capability::FilesDelete, dest.join(name)));
            }
            Prepared {
                checks,
                weighted: vec![],
                op: Action::Import {
                    dest,
                    name: name.clone(),
                    hash: parse_hash_hex(hash)
                        .ok_or_else(|| ApiError::new(ErrorCode::InvalidInput, "Ungültiger Hash"))?,
                    size: *size,
                    conflict: *conflict,
                },
            }
        }
        RemoteOp::Extract { archive, password, .. } => {
            let a = r(archive)?;
            let dir = a.parent().map(Path::to_path_buf).unwrap_or_else(|| root.clone());
            Prepared {
                // Gelesen wird das Archiv, geschrieben ein neuer Ordner daneben.
                checks: vec![(Capability::FilesRead, a.clone()), (Capability::FilesWrite, dir)],
                weighted: vec![],
                op: Action::Extract { archive: a, password: password.clone() },
            }
        }
        // Link-/Office-/Push-Operationen werden vorher in serve_special abgezweigt und erreichen prepare nie.
        RemoteOp::Link { .. }
        | RemoteOp::LinkSetup { .. }
        | RemoteOp::LinkList {}
        | RemoteOp::LinkRevoke { .. }
        | RemoteOp::OfficeOpen { .. }
        | RemoteOp::PushSet { .. }
        | RemoteOp::PushClear {} => {
            unreachable!("Link-/Office-/Push-Operationen laufen über serve_special")
        }
    })
}

/// Zustand für Fernoperationen: gleitendes Stundenfenster je Gerät und Parallelitätsgrenze.
pub struct RemoteOpsState {
    window: Mutex<HashMap<String, VecDeque<(Instant, u64)>>>,
    slots: Arc<tokio::sync::Semaphore>,
    /// Laufendes Entpacken je Gerät (höchstens eines).
    extracting: Mutex<std::collections::HashSet<String>>,
    /// Falsche Passwörter je (Gerät, Archiv) im Stundenfenster.
    pw_failures: Mutex<HashMap<(String, PathBuf), VecDeque<Instant>>>,
    /// Passwörter angehaltener Anfragen – nur im Speicher, nie in der Datenbank.
    held_passwords: Mutex<HashMap<i64, (Instant, crate::fileops::archive::Password)>>,
}

impl Default for RemoteOpsState {
    fn default() -> Self {
        Self {
            window: Mutex::new(HashMap::new()),
            slots: Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT)),
            extracting: Mutex::new(Default::default()),
            pw_failures: Mutex::new(HashMap::new()),
            held_passwords: Mutex::new(HashMap::new()),
        }
    }
}

/// Gibt den Entpack-Platz eines Geräts beim Verlassen frei.
struct ExtractSlot<'a> {
    state: &'a RemoteOpsState,
    peer: String,
}

impl Drop for ExtractSlot<'_> {
    fn drop(&mut self) {
        self.state.extracting.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.peer);
    }
}

impl RemoteOpsState {
    fn begin_extract(&self, peer: &str) -> Option<ExtractSlot<'_>> {
        let mut set = self.extracting.lock().unwrap_or_else(|e| e.into_inner());
        set.insert(peer.to_string()).then(|| ExtractSlot { state: self, peer: peer.to_string() })
    }

    fn password_blocked(&self, peer: &str, archive: &Path) -> bool {
        let now = Instant::now();
        let mut map = self.pw_failures.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, q| {
            while q.front().is_some_and(|t| now.duration_since(*t) > WINDOW) {
                q.pop_front();
            }
            !q.is_empty()
        });
        map.get(&(peer.to_string(), archive.to_path_buf())).is_some_and(|q| q.len() >= MAX_PASSWORD_FAILURES)
    }

    fn password_failed(&self, peer: &str, archive: &Path) {
        let mut map = self.pw_failures.lock().unwrap_or_else(|e| e.into_inner());
        map.entry((peer.to_string(), archive.to_path_buf())).or_default().push_back(Instant::now());
    }

    fn hold_password(&self, id: i64, pw: crate::fileops::archive::Password) {
        let now = Instant::now();
        let mut map = self.held_passwords.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, (t, _)| now.duration_since(*t) <= WINDOW);
        map.insert(id, (now, pw));
    }

    fn take_password(&self, id: i64) -> Option<crate::fileops::archive::Password> {
        let mut map = self.held_passwords.lock().unwrap_or_else(|e| e.into_inner());
        map.remove(&id).filter(|(t, _)| t.elapsed() <= WINDOW).map(|(_, p)| p)
    }
}

impl RemoteOpsState {
    /// Bucht `weight` Dateien für `peer`, wenn das Stundenlimit es erlaubt.
    fn try_take(&self, peer: &str, weight: u64, limit: u32) -> bool {
        if weight == 0 {
            return true;
        }
        let now = Instant::now();
        let mut map = self.window.lock().unwrap_or_else(|e| e.into_inner());
        let q = map.entry(peer.to_string()).or_default();
        while q.front().is_some_and(|(t, _)| now.duration_since(*t) > WINDOW) {
            q.pop_front();
        }
        let used: u64 = q.iter().map(|(_, w)| w).sum();
        if used + weight > limit as u64 {
            return false;
        }
        q.push_back((now, weight));
        true
    }
}

/// Prüft alle Rechte einer vorbereiteten Operation.
fn authorize_all(inner: &DaemonInner, peer: &str, op: &RemoteOp, prepared: &Prepared) -> Result<()> {
    let caller = Caller::Device(peer.to_string());
    let protected = inner.protected_paths();
    for (cap, path) in &prepared.checks {
        authorize(&inner.db, &protected, &caller, *cap, Some(path), op.kind())?;
    }
    Ok(())
}

async fn execute(inner: &Arc<DaemonInner>, peer: &str, op: &RemoteOp, prepared: Prepared) -> Result<OpsReply> {
    let result = match prepared.op {
        Action::File(file_op) => {
            let (job, p) = inner.files.register();
            crate::api::fileops::run_job(inner.clone(), job, p, file_op).await?;
            None
        }
        Action::Import { dest, name, hash, size, conflict } => {
            let root =
                inner.db.list_shares()?.into_iter().find(|s| s.name == op.share()).map(|s| PathBuf::from(s.root));
            let path = crate::upload::receive(inner, peer, &dest, &name, hash, size, conflict).await?;
            root.and_then(|r| path.strip_prefix(&r).ok().map(|p| p.to_string_lossy().into_owned()))
        }
        Action::Extract { archive, password } => {
            let Some(_slot) = inner.remote_ops.begin_extract(peer) else {
                api_bail!(Rejected, "Dieses Gerät entpackt bereits ein Archiv – bitte warten.");
            };
            if inner.remote_ops.password_blocked(peer, &archive) {
                api_bail!(
                    Rejected,
                    "Zu viele falsche Passwörter für dieses Archiv – in einer Stunde erneut versuchen."
                );
            }
            let had_password = password.is_some();
            let (job, p) = inner.files.register();
            let res = crate::api::fileops::run_job(
                inner.clone(),
                job,
                p,
                FileOp::Extract { archive: archive.clone(), password },
            )
            .await;
            match res {
                Ok(outcome) => {
                    let root = inner
                        .db
                        .list_shares()?
                        .into_iter()
                        .find(|s| s.name == op.share())
                        .map(|s| PathBuf::from(s.root));
                    outcome.done.first().and_then(|d| {
                        root.and_then(|r| d.to.strip_prefix(&r).ok().map(|p| p.to_string_lossy().into_owned()))
                    })
                }
                Err(e) => {
                    if had_password && code_of(&e) == ErrorCode::PasswordRequired {
                        inner.remote_ops.password_failed(peer, &archive);
                    }
                    return Err(e);
                }
            }
        }
    };
    Ok(OpsReply { ok: true, code: None, message: format!("Erledigt: {}", op.summary()), approval_id: None, result })
}

/// Bearbeitet eine Anfrage eines gekoppelten Geräts (Identität aus TLS).
pub(crate) async fn serve(inner: &Arc<DaemonInner>, peer: &str, req: OpsRequest) -> OpsReply {
    match serve_inner(inner, peer, req).await {
        Ok(r) => r,
        Err(e) => OpsReply::error(&e),
    }
}

async fn serve_inner(inner: &Arc<DaemonInner>, peer: &str, req: OpsRequest) -> Result<OpsReply> {
    if req.v != PROTOCOL_VERSION {
        api_bail!(VersionMismatch, "Protokollversion {} wird nicht unterstützt", req.v);
    }
    if !inner.db.is_paired(peer)? {
        let _ = inner.db.audit(peer, req.op.kind(), None, false, Some("nicht gekoppelt"));
        api_bail!(PermissionDenied, "Gerät ist nicht gekoppelt");
    }
    let op = req.op;
    // Link-Operationen laufen über einen eigenen Zweig – ohne Freigabe-Lookup, Massenschutz oder
    // Genehmigungs-Zwischenspeicher, damit Geheimnisse (Passwort, Zugangsdaten) nie in die DB gelangen.
    if op.is_special() {
        return serve_special(inner, peer, op).await;
    }
    let prepared = match prepare(inner, &op) {
        Ok(p) => p,
        Err(e) => {
            let _ = inner.db.audit(peer, op.kind(), Some(op.share()), false, Some(&format!("{e:#}")));
            return Err(e);
        }
    };
    authorize_all(inner, peer, &op, &prepared)?;
    // Massenschutz: betroffene Dateien zählen (erst nach der Rechteprüfung).
    let weighted = prepared.weighted.clone();
    let weight = match &op {
        RemoteOp::Rename { .. } => 1,
        // Hochladen verändert nichts Bestehendes (eigene Grenze: upload_daily_gb) – außer beim Ersetzen.
        RemoteOp::Import { conflict, .. } => u64::from(*conflict == Conflict::Replace),
        // Entpacken legt so viele Dateien an, wie das Archiv Einträge hat.
        RemoteOp::Extract { .. } => match &prepared.op {
            Action::Extract { archive, .. } => {
                let a = archive.clone();
                tokio::task::spawn_blocking(move || crate::fileops::archive::count_entries(&a, 100_001)).await??.max(1)
            }
            _ => 1,
        },
        _ => tokio::task::spawn_blocking(move || weighted.iter().map(|p| measure(p).0.max(1)).sum::<u64>()).await?,
    };
    if !inner.remote_ops.try_take(peer, weight, inner.settings.ops_hourly_limit()) {
        // Passwörter nie in die Datenbank: gespeichert wird die Anfrage ohne, das Passwort
        // bleibt bis zur Entscheidung (höchstens eine Stunde) im Speicher.
        let (stored, held) = match &op {
            RemoteOp::Extract { share, archive, password } => {
                (RemoteOp::Extract { share: share.clone(), archive: archive.clone(), password: None }, password.clone())
            }
            other => (other.clone(), None),
        };
        let json = serde_json::to_string(&stored)?;
        let id = inner.db.add_approval(peer, &json, &op.summary())?;
        if let Some(pw) = held {
            inner.remote_ops.hold_password(id, pw);
        }
        let _ = inner.db.audit(peer, op.kind(), Some(op.share()), false, Some("Massenschutz: wartet auf Bestätigung"));
        tracing::warn!(
            "Gerät {} überschreitet das Stundenlimit – Anfrage {id} wartet auf Bestätigung",
            &peer[..10.min(peer.len())]
        );
        return Ok(OpsReply {
            ok: false,
            code: Some(ErrorCode::NeedsApproval),
            message: format!(
                "Zu viele Änderungen in kurzer Zeit – die Anfrage {id} muss auf dem Zielgerät bestätigt werden."
            ),
            approval_id: Some(id),
            result: None,
        });
    }
    execute(inner, peer, &op, prepared).await
}

/// Behandelt Link- und Office-Operationen eines gekoppelten Geräts. Eigener, isolierter Pfad:
/// jede Operation prüft ihre Rechte selbst, Geheimnisse werden nie zwischengespeichert.
async fn serve_special(inner: &Arc<DaemonInner>, peer: &str, op: RemoteOp) -> Result<OpsReply> {
    if let Err(e) = op.validate() {
        let _ = inner.db.audit(peer, op.kind(), None, false, Some(&format!("{e:#}")));
        return Err(e);
    }
    let caller = Caller::Device(peer.to_string());
    let protected = inner.protected_paths();
    let limit = inner.settings.ops_hourly_limit();
    let ok =
        |result: Option<String>, message: String| OpsReply { ok: true, code: None, message, approval_id: None, result };
    match op {
        RemoteOp::Link { share, path, days, max_downloads, password } => {
            let shares = inner.db.list_shares()?;
            let Some(sh) = shares.into_iter().find(|s| s.name == share) else {
                api_bail!(NotFound, "Freigabe '{}' gibt es auf diesem Gerät nicht.", share);
            };
            let abs = resolve_in_share(Path::new(&sh.root), &path)?;
            // Nur echte Dateien verlinken – kein Symlink, kein Ordner.
            let meta = std::fs::symlink_metadata(&abs)
                .map_err(|_| ApiError::new(ErrorCode::NotFound, "Datei nicht gefunden"))?;
            if !meta.file_type().is_file() {
                api_bail!(InvalidInput, "Nur einzelne Dateien lassen sich verlinken.");
            }
            // Datei muss lesbar sein (ordnergebunden) UND das Gerät darf Links erstellen (geräteweit).
            authorize(&inner.db, &protected, &caller, Capability::FilesRead, Some(&abs), "link.create")?;
            authorize(&inner.db, &protected, &caller, Capability::LinkCreate, None, "link.create")?;
            if !inner.remote_ops.try_take(peer, 1, limit) {
                api_bail!(Rejected, "Zu viele Link-Anfragen in kurzer Zeit – bitte später erneut.");
            }
            let info = crate::links::create(inner, &abs, days, max_downloads, password).await?;
            Ok(ok(Some(serde_json::to_string(&info)?), format!("Link erstellt: {}", info.id)))
        }
        RemoteOp::LinkSetup { settings } => {
            authorize(&inner.db, &protected, &caller, Capability::LinkAdmin, None, "link.setup")?;
            crate::links::setup(inner, settings)?;
            Ok(ok(None, "Freigabe-Link-Ziel eingerichtet.".to_string()))
        }
        RemoteOp::LinkList {} => {
            authorize(&inner.db, &protected, &caller, Capability::LinkCreate, None, "link.list")?;
            let (items, _base_url) = crate::links::list(inner)?;
            Ok(ok(Some(serde_json::to_string(&items)?), format!("{} Freigabe-Links", items.len())))
        }
        RemoteOp::LinkRevoke { id } => {
            authorize(&inner.db, &protected, &caller, Capability::LinkCreate, None, "link.revoke")?;
            if !inner.remote_ops.try_take(peer, 1, limit) {
                api_bail!(Rejected, "Zu viele Anfragen in kurzer Zeit – bitte später erneut.");
            }
            let info = crate::links::revoke(inner, &id).await?;
            Ok(ok(Some(serde_json::to_string(&info)?), format!("Link {} widerrufen", info.id)))
        }
        RemoteOp::OfficeOpen { share, path, write } => {
            let shares = inner.db.list_shares()?;
            let Some(sh) = shares.into_iter().find(|s| s.name == share) else {
                api_bail!(NotFound, "Freigabe '{}' gibt es auf diesem Gerät nicht.", share);
            };
            let abs = resolve_in_share(Path::new(&sh.root), &path)?;
            let name = abs.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
            // Lesen immer nötig; Bearbeiten zusätzlich files.write. Dazu geräteweit office.open.
            authorize(&inner.db, &protected, &caller, Capability::FilesRead, Some(&abs), "office.open")?;
            if write {
                authorize(&inner.db, &protected, &caller, Capability::FilesWrite, Some(&abs), "office.open")?;
            }
            authorize(&inner.db, &protected, &caller, Capability::OfficeOpen, None, "office.open")?;
            if !inner.remote_ops.try_take(peer, 1, limit) {
                api_bail!(Rejected, "Zu viele Office-Anfragen in kurzer Zeit – bitte später erneut.");
            }
            let cfg = crate::office::open(inner, &share, &abs, &name, write)?;
            Ok(ok(Some(serde_json::to_string(&cfg)?), format!("Office-Sitzung für '{name}'")))
        }
        // Das Gerät gibt uns seine eigene Push-Adresse zum Wecken. Kein Dateizugriff, kein
        // besonderes Recht – nur Kopplung (in serve_inner geprüft); gespeichert unter seiner node_id.
        RemoteOp::PushSet { url, wake_key } => {
            if !inner.remote_ops.try_take(peer, 1, limit) {
                api_bail!(Rejected, "Zu viele Anfragen in kurzer Zeit – bitte später erneut.");
            }
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            inner.db.set_push_peer(peer, &url, &wake_key, now)?;
            Ok(ok(None, "Push-Adresse zum Wecken hinterlegt.".to_string()))
        }
        RemoteOp::PushClear {} => {
            inner.db.clear_push_peer(peer)?;
            Ok(ok(None, "Push-Adresse zum Wecken entfernt.".to_string()))
        }
        _ => unreachable!("serve_special nur für Link-/Office-/Push-Operationen"),
    }
}

/// Bestätigt eine angehaltene Fernoperation und führt sie aus (Rechte werden erneut geprüft).
pub(crate) async fn approve(inner: &Arc<DaemonInner>, id: i64) -> Result<Response> {
    let Some((peer, json)) = inner.db.decide_approval(id, true)? else {
        api_bail!(NotFound, "Keine offene Anfrage mit Nummer {id}.");
    };
    if !inner.db.is_paired(&peer)? {
        api_bail!(PermissionDenied, "Das Gerät ist nicht mehr gekoppelt.");
    }
    let mut op: RemoteOp = serde_json::from_str(&json).context("Gespeicherte Anfrage ist beschädigt")?;
    if let RemoteOp::Extract { password, .. } = &mut op {
        *password = inner.remote_ops.take_password(id);
    }
    let prepared = prepare(inner, &op)?;
    authorize_all(inner, &peer, &op, &prepared)?;
    let reply = execute(inner, &peer, &op, prepared).await?;
    let _ = inner.db.audit(&peer, op.kind(), Some(op.share()), true, Some(&format!("bestätigt (Anfrage {id})")));
    Ok(Response::Success { message: reply.message })
}

pub(crate) fn reject(inner: &DaemonInner, id: i64) -> Result<Response> {
    let _ = inner.remote_ops.take_password(id);
    let Some((peer, _)) = inner.db.decide_approval(id, false)? else {
        api_bail!(NotFound, "Keine offene Anfrage mit Nummer {id}.");
    };
    let _ = inner.db.audit(&peer, "ops.approval", None, false, Some(&format!("abgelehnt (Anfrage {id})")));
    Ok(Response::Success { message: format!("Anfrage {id} abgelehnt.") })
}

/// Sendet eine Fernoperation an ein gekoppeltes Gerät (Aufruf durch den lokalen Nutzer).
pub(crate) async fn send(inner: &Arc<DaemonInner>, device: &str, op: RemoteOp) -> Result<Response> {
    let (name, reply) = send_op(inner, device, op, REPLY_TIMEOUT).await?;
    if reply.ok {
        Ok(Response::Success { message: format!("{name}: {}", reply.message) })
    } else {
        Ok(Response::error(reply.code.unwrap_or(ErrorCode::Internal), format!("{name}: {}", reply.message)))
    }
}

/// Baut eine `snap/ops/1`-Verbindung zu einem Gerät auf. Ist es nicht gleich erreichbar und haben
/// wir seine Push-Adresse (es hat sie uns über `PushSet` gegeben), wird es geweckt und dann länger
/// gewartet. Ohne Push-Adresse bleibt es beim einen regulären Versuch.
async fn connect_ops_waking(
    inner: &Arc<DaemonInner>,
    dev: &crate::database::DeviceInfo,
    id: iroh::EndpointId,
    hints: &[String],
) -> Result<Connection> {
    let full = Duration::from_secs(inner.config.connect_timeout_secs);
    let connect = || inner.ledger.endpoint.connect(endpoint_addr(id, hints), OPS_ALPN);
    // Erst kurz versuchen (schneller Normalfall).
    let probe = full.min(Duration::from_secs(4));
    if let Ok(Ok(conn)) = tokio::time::timeout(probe, connect()).await {
        return Ok(conn);
    }
    // Nicht sofort erreichbar: wenn eine Push-Adresse hinterlegt ist, wecken und länger warten.
    if let Ok(Some((url, wake_key))) = inner.db.push_peer(&dev.node_id) {
        wake_peer(inner, &dev.node_id, &url, &wake_key).await;
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if let Ok(Ok(conn)) = tokio::time::timeout(Duration::from_secs(5), connect()).await {
                return Ok(conn);
            }
        }
    }
    // Letzter regulärer Versuch – für eine aussagekräftige Fehlermeldung.
    tokio::time::timeout(full, connect())
        .await
        .map_err(|_| ApiError::new(ErrorCode::Unavailable, format!("'{}' ist nicht erreichbar.", dev.name)))?
        .map_err(|e| ApiError::new(ErrorCode::Unavailable, format!("'{}' ist nicht erreichbar: {e}", dev.name)).into())
}

/// Schickt eine Weck-Nachricht an die Push-Adresse eines Geräts (bestmöglich). Antwortet der
/// Dienst mit „gibt es nicht mehr“ (404/410), wird die Adresse vergessen.
async fn wake_peer(inner: &Arc<DaemonInner>, node_id: &str, url: &str, wake_key_hex: &str) {
    let Ok(parsed) = crate::push::PushUrl::parse(url) else { return };
    let Ok(key) = data_encoding::HEXLOWER.decode(wake_key_hex.as_bytes()) else { return };
    let now =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let tag = crate::push::wake_tag(&key, crate::push::epoch(now));
    if let Ok(crate::push::Sent::Gone) = crate::push::send(&parsed, &tag).await {
        let _ = inner.db.clear_push_peer(node_id);
    }
}

/// Sendet eine Fernoperation und liefert (Gerätename, Antwort).
pub(crate) async fn send_op(
    inner: &Arc<DaemonInner>,
    device: &str,
    op: RemoteOp,
    reply_timeout: Duration,
) -> Result<(String, OpsReply)> {
    op.validate()?;
    let mut found = inner.db.find_devices(device)?;
    let dev = match found.len() {
        0 => api_bail!(NotFound, "Kein gekoppeltes Gerät '{device}'."),
        1 => found.remove(0),
        _ => api_bail!(Ambiguous, "'{device}' passt auf mehrere Geräte – bitte genauer angeben."),
    };
    let id: iroh::EndpointId = dev.node_id.parse().context("Ungültige Node-ID")?;
    let hints = inner.db.addr_hints(&dev.node_id).unwrap_or_default();
    let conn = connect_ops_waking(inner, &dev, id, &hints).await?;
    let result = async {
        let (mut s, mut r) = conn.open_bi().await?;
        write_frame_max(&mut s, &OpsRequest { v: PROTOCOL_VERSION, op }, MAX_FRAME).await?;
        s.finish()?;
        let reply: OpsReply = tokio::time::timeout(reply_timeout, read_frame_max(&mut r, MAX_FRAME))
            .await
            .map_err(|_| ApiError::new(ErrorCode::Timeout, "Zeitüberschreitung beim Warten auf das Ergebnis"))??;
        anyhow::Ok(reply)
    }
    .await;
    conn.close(0u32.into(), b"done");
    let reply = result.map_err(|e| {
        if crate::api::error::code_of(&e) == ErrorCode::Internal {
            ApiError::new(ErrorCode::Unavailable, format!("Verbindung zu '{}' abgebrochen: {e:#}", dev.name)).into()
        } else {
            e
        }
    })?;
    Ok((dev.name, reply))
}

/// Protokoll-Handler für eingehende Fernoperationen.
#[derive(Clone)]
pub struct OpsProtocol {
    /// Wird nach dem Start gesetzt (der Daemon entsteht nach dem Netzwerk). `Weak` vermeidet
    /// einen Referenzzyklus Daemon → Netzwerk → Handler → Daemon.
    pub inner: Arc<OnceLock<Weak<DaemonInner>>>,
}

impl std::fmt::Debug for OpsProtocol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OpsProtocol")
    }
}

impl ProtocolHandler for OpsProtocol {
    async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
        let peer = conn.remote_id().to_string();
        let Some(inner) = self.inner.get().and_then(Weak::upgrade) else {
            conn.close(2u32.into(), b"starting");
            return Ok(());
        };
        // Nicht gekoppelt: trennen, bevor irgendetwas gelesen wird.
        if !inner.db.is_paired(&peer).unwrap_or(false) {
            let _ = inner.db.audit(&peer, "ops.connect", None, false, Some("nicht gekoppelt"));
            crate::pairing::reject(&inner.db, &conn);
            return Ok(());
        }
        let result = async {
            let (mut send, mut recv) = tokio::time::timeout(IO_TIMEOUT, conn.accept_bi()).await??;
            let reply = match inner.remote_ops.slots.clone().try_acquire_owned() {
                Err(_) => OpsReply::error(&ApiError::new(ErrorCode::Unavailable, "Gerät ist beschäftigt").into()),
                Ok(_permit) => {
                    match tokio::time::timeout(IO_TIMEOUT, read_frame_max::<_, serde_json::Value>(&mut recv, MAX_FRAME))
                        .await
                    {
                        Ok(Ok(v)) => match serde_json::from_value::<OpsRequest>(v) {
                            Ok(req) => serve(&inner, &peer, req).await,
                            Err(e) => {
                                let _ = inner.db.audit(&peer, "ops", None, false, Some("ungültige Anfrage"));
                                OpsReply::error(
                                    &ApiError::new(ErrorCode::InvalidInput, format!("Ungültige Anfrage: {e}")).into(),
                                )
                            }
                        },
                        _ => OpsReply::error(
                            &ApiError::new(ErrorCode::InvalidInput, "Ungültige oder zu große Anfrage").into(),
                        ),
                    }
                }
            };
            write_frame_max(&mut send, &reply, MAX_FRAME).await?;
            send.finish()?;
            // Warten, bis die Gegenseite gelesen und geschlossen hat (sonst ginge die Antwort verloren).
            let _ = tokio::time::timeout(IO_TIMEOUT, conn.closed()).await;
            anyhow::Ok(())
        }
        .await;
        if let Err(e) = result {
            tracing::debug!("Fernoperation von {} abgebrochen: {e:#}", &peer[..10.min(peer.len())]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_strict() {
        let ok = br#"{"v":1,"op":{"op":"Trash","share":"Fotos","paths":["2024/a.jpg"]}}"#;
        assert!(decode_request(ok).is_ok());
        for bad in [
            &br#"{"v":1,"op":{"op":"Trash","share":"Fotos","paths":["../x"]}}"#[..],
            br#"{"v":1,"op":{"op":"Trash","share":"Fotos","paths":["/etc/passwd"]}}"#,
            br#"{"v":1,"op":{"op":"Trash","share":"Fotos","paths":[""]}}"#,
            br#"{"v":1,"op":{"op":"Trash","share":"Fotos","paths":[]}}"#,
            br#"{"v":1,"op":{"op":"Trash","share":"../x","paths":["a"]}}"#,
            br#"{"v":1,"op":{"op":"Trash","share":"Fotos","paths":["a"],"extra":1}}"#,
            br#"{"v":1,"op":{"op":"Format","share":"Fotos"}}"#,
            br#"{"v":1,"op":{"op":"Rename","share":"F","path":"a","new_name":"x/y"}}"#,
            br#"{"v":1,"op":{"op":"Rename","share":"F","path":"a","new_name":".."}}"#,
            br#"{"v":1,"op":{"op":"Move","share":"F","paths":["a"],"dest_dir":"../b"}}"#,
            br#"{"v":1,"op":{"op":"Mkdir","share":"F","parent":"a//b","name":"x"}}"#,
            br#"{"v":1,"op":{"op":"Trash","share":"F","paths":["a"]},"x":2}"#,
        ] {
            assert!(decode_request(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
        // Fuzzing-Fund: 64 Zeichen mit Mehrbyte-Unicode ließen Hash::from_str abstürzen.
        let evil = "{\"v\":1,\"op\":{\"op\":\"Import\",\"share\":\"F\",\"dest_dir\":\"\",\"name\":\"a\",\"hash\":\"00000000000000000fff$fFf\\ufffffffffffffffwfff$000000000000000000\",\"size\":1}}";
        assert!(decode_request(evil.as_bytes()).is_err());
        assert!(parse_hash_hex(&"0".repeat(64)).is_some());
        assert!(parse_hash_hex(&"ä".repeat(32)).is_none());
        let too_many = RemoteOp::Trash { share: "F".into(), paths: vec!["a".into(); MAX_PATHS + 1] };
        assert!(too_many.validate().is_err());

        // Link-Operationen: gültige Formen
        for ok in [
            &br#"{"v":1,"op":{"op":"Link","share":"F","path":"2024/a.jpg"}}"#[..],
            br#"{"v":1,"op":{"op":"Link","share":"F","path":"a.jpg","days":7,"max_downloads":3,"password":"geheim12"}}"#,
            br#"{"v":1,"op":{"op":"LinkList"}}"#,
            br#"{"v":1,"op":{"op":"LinkRevoke","id":"abc123DEF"}}"#,
        ] {
            assert!(decode_request(ok).is_ok(), "{}", String::from_utf8_lossy(ok));
        }
        // Link-Operationen: ungültige Formen (Pfadtricks, leere/zu große Werte, Fremdfelder)
        for bad in [
            &br#"{"v":1,"op":{"op":"Link","share":"F","path":"../geheim"}}"#[..],
            br#"{"v":1,"op":{"op":"Link","share":"F","path":"/etc/passwd"}}"#,
            br#"{"v":1,"op":{"op":"Link","share":"F","path":""}}"#,
            br#"{"v":1,"op":{"op":"Link","share":"../x","path":"a"}}"#,
            br#"{"v":1,"op":{"op":"Link","share":"F","path":"a","days":0}}"#,
            br#"{"v":1,"op":{"op":"Link","share":"F","path":"a","max_downloads":0}}"#,
            br#"{"v":1,"op":{"op":"Link","share":"F","path":"a","password":""}}"#,
            br#"{"v":1,"op":{"op":"Link","share":"F","path":"a","extra":1}}"#,
            br#"{"v":1,"op":{"op":"LinkList","x":1}}"#,
            br#"{"v":1,"op":{"op":"LinkRevoke","id":""}}"#,
            br#"{"v":1,"op":{"op":"LinkRevoke","id":"ab/cd"}}"#,
            br#"{"v":1,"op":{"op":"LinkSetup","settings":{"base_url":"http://evil.example","s3":{"endpoint":"https://x.example","bucket":"b","region":"auto","access_key_id":"k","secret_access_key":"s"}}}}"#,
        ] {
            assert!(decode_request(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
        // Überlanges Passwort und Link-Kennung
        let long_pw = RemoteOp::Link {
            share: "F".into(),
            path: "a".into(),
            days: None,
            max_downloads: None,
            password: Some("x".repeat(MAX_PASSWORD + 1)),
        };
        assert!(long_pw.validate().is_err());
        assert!(RemoteOp::LinkRevoke { id: "x".repeat(65) }.validate().is_err());
    }

    #[test]
    fn symlinks_on_the_way_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("share");
        std::fs::create_dir_all(root.join("echt")).unwrap();
        std::os::unix::fs::symlink(dir.path(), root.join("link")).unwrap();
        assert_eq!(resolve_in_share(&root, "echt/x").unwrap(), root.join("echt/x"));
        assert_eq!(resolve_in_share(&root, "").unwrap(), root);
        let e = resolve_in_share(&root, "link/share").unwrap_err();
        assert_eq!(code_of(&e), ErrorCode::PermissionDenied);
        assert!(resolve_in_share(&root, "../x").is_err());
        // Der Symlink selbst als Ziel ist erlaubt (Umbenennen/Löschen betrifft den Link)
        assert!(resolve_in_share(&root, "link").is_ok());
    }

    #[test]
    fn hourly_window() {
        let s = RemoteOpsState::default();
        assert!(s.try_take("a", 60, 100));
        assert!(s.try_take("a", 40, 100));
        assert!(!s.try_take("a", 1, 100));
        assert!(s.try_take("a", 0, 100), "nicht verändernde Operationen zählen nicht");
        assert!(s.try_take("b", 100, 100), "je Gerät getrennt");
        assert!(!s.try_take("c", 101, 100));
    }
}
#[cfg(test)]
mod ticket_parsing {
    #[test]
    fn ticket_parse_with_unicode_does_not_panic() {
        for s in [
            "blob".to_string() + &"ä".repeat(60),
            "blob".to_string() + &"\u{ffff}".repeat(40),
            "ä".repeat(32),
            "x".repeat(64),
        ] {
            let r = std::panic::catch_unwind(|| s.parse::<iroh_blobs::ticket::BlobTicket>().is_ok());
            assert!(r.is_ok(), "Panic beim Ticket-Parsen: {s:?}");
        }
    }
}
