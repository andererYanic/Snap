//! Zentrale Konfiguration und Pfadauflösung.
//!
//! Reihenfolge (höchste Priorität zuerst):
//! 1. Umgebungsvariablen (`SPACE_CONFIG`, `SPACE_DATA_DIR`, `SPACE_SOCKET`, `SPACE_DOWNLOAD_DIR`)
//! 2. Werte aus `config.toml`
//! 3. XDG-Standardpfade
//!
//! Standardpfade unter Linux:
//! - Konfiguration: `~/.config/snap/config.toml`
//! - Daten (DB, Blobs, Schlüssel): `~/.local/share/snap/`
//! - IPC-Socket: `$XDG_RUNTIME_DIR/snap/snap.sock` (Fallback: `<data_dir>/snap.sock`)
//! - Hintergrund-Downloads: `~/Downloads/snap/`

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const APP_NAME: &str = "snap";

/// Inhalt der `config.toml`. Alle Felder sind optional, damit auch eine
/// unvollständige Datei gültig ist.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(default, deny_unknown_fields)]
pub struct ConfigFile {
    /// Verzeichnis für Datenbank, Blob-Store und Node-Schlüssel.
    pub data_dir: Option<PathBuf>,
    /// Pfad zum IPC-Socket.
    pub socket_path: Option<PathBuf>,
    /// Zielordner für Downloads ohne expliziten Zielpfad (z. B. aus der Warteschlange).
    pub download_dir: Option<PathBuf>,
    /// Wie viele Tage gelöschte Dateien im Papierkorb bleiben, bevor sie endgültig entfernt werden.
    pub retention_days: Option<u32>,
    /// Timeout für den Verbindungsaufbau zu einem Peer (Sekunden).
    pub connect_timeout_secs: Option<u64>,
    /// Fester UDP-Port für Iroh (z. B. für Docker / Portfreigaben). Ohne Angabe: zufällig.
    pub bind_port: Option<u16>,
    /// `false` = keine öffentlichen n0-Relais und kein n0-DNS (reiner LAN-/Direktmodus).
    /// Tickets enthalten dann direkte IP-Adressen.
    pub use_relay: Option<bool>,
    /// Eigene Iroh-Relais (z. B. `https://relay.example.org`). Leer = öffentliche n0-Relais.
    #[serde(default)]
    pub relay_urls: Vec<String>,
    /// Mit eigenen Relais zusätzlich die n0-Relais als Ausweich verwenden. Standard: true.
    pub relay_fallback_n0: Option<bool>,
    /// Anzeigename dieses Geräts für gekoppelte Geräte. Standard: Hostname.
    pub device_name: Option<String>,
    /// Intervall für den automatischen Ledger-Abgleich in Stunden (±30 % Zufall). 0 = aus.
    pub sync_interval_hours: Option<f64>,
    /// Stehende Verbindungen zu gekoppelten Geräten („immer live“). Standard: true.
    pub live_connections: Option<bool>,
    /// Zielordner für gepinnte (offline verfügbare) Dateien. Standard: ~/Snap
    pub pin_dir: Option<PathBuf>,
    /// Kontingent für gepinnte Dateien in GB (0 = unbegrenzt).
    pub pin_max_gb: Option<f64>,
    /// Lokale Suche: Home-Ordner und angeschlossene Laufwerke indexieren. Standard: true.
    pub index_enabled: Option<bool>,
    /// Angeschlossene Laufwerke (/media, /run/media) automatisch indexieren. Standard: true.
    pub index_drives: Option<bool>,
    /// Höchstzahl beobachteter Ordner (inotify). Darüber hinaus gleicht der periodische
    /// Abgleich ab. Standard: 50 000.
    pub index_max_watches: Option<usize>,
    /// Gekoppelte Geräte: verändernde Operationen (Dateien) pro Stunde ohne Bestätigung.
    /// Standard: 100. 0 = jede Fernänderung muss bestätigt werden.
    pub ops_hourly_limit: Option<u32>,
    /// Höchstgröße des Vorschaubild-Caches in MB. Standard: 500.
    pub thumb_cache_mb: Option<u64>,
    /// Port des lokalen Streaming-Servers (nur 127.0.0.1). Standard: frei gewählt.
    pub stream_port: Option<u16>,
    /// Größe des Streaming-Caches in MB (angesehene Teile von Videos usw.). Standard: 2048.
    pub stream_cache_mb: Option<u64>,
    /// Gekoppelte Geräte: höchstens so viele GB pro Tag hochladen. Standard: 20.
    pub upload_daily_gb: Option<u64>,
    /// So viel Platz muss nach dem Empfang frei bleiben (GB). Standard: 5.
    pub upload_reserve_gb: Option<u64>,
    /// Gültigkeit neuer Freigabelinks in Tagen. Standard: 7.
    pub link_default_days: Option<u32>,
    /// Snap Drop: Ablage für empfangene Dateien. Standard: `<Downloads>/Snap Drop`.
    pub drop_dir: Option<PathBuf>,
}

/// Vollständig aufgelöste Laufzeitkonfiguration.
#[derive(Debug, Clone)]
pub struct Config {
    pub data_dir: PathBuf,
    pub socket_path: PathBuf,
    pub download_dir: PathBuf,
    pub retention_days: u32,
    pub connect_timeout_secs: u64,
    pub bind_port: Option<u16>,
    pub use_relay: bool,
    /// Eigene Relais (geprüft: nur https). Leer = n0-Relais.
    pub relay_urls: Vec<String>,
    pub relay_fallback_n0: bool,
    pub device_name: String,
    /// 0.0 = periodischer Abgleich deaktiviert.
    pub sync_interval_hours: f64,
    pub live_connections: bool,
    pub pin_dir: PathBuf,
    /// 0 = unbegrenzt.
    pub pin_max_bytes: u64,
    pub index_enabled: bool,
    /// Home-Ordner beim ersten Start als Ort anlegen (in Tests aus).
    pub index_home: bool,
    pub index_drives: bool,
    pub index_max_watches: usize,
    /// Höchstens so viele Dateien gleichzeitig hashen (Freigabe-Scans); 0 = Kernzahl (2…16).
    /// Am Handy klein, damit die Oberfläche flüssig bleibt.
    pub scan_parallel: usize,
    /// Home-Papierkorb (freedesktop): `$XDG_DATA_HOME/Trash`.
    pub trash_dir: PathBuf,
    /// Verändernde Fernoperationen pro Gerät und Stunde, darüber wird Bestätigung verlangt.
    pub ops_hourly_limit: u32,
    pub thumb_cache_bytes: u64,
    pub stream_port: u16,
    pub stream_cache_bytes: u64,
    pub upload_daily_gb: u64,
    pub upload_reserve_gb: u64,
    pub link_default_days: u32,
    /// Snap Drop: Ablage für empfangene Dateien.
    pub drop_dir: PathBuf,
    /// Wurzel für „Alle Dateien“ (Android: gemeinsamer Speicher; sonst das Home-Verzeichnis).
    pub storage_root: Option<PathBuf>,
    /// Snap Drop: Gerätetyp für das Symbol beim Gegenüber.
    pub drop_kind: crate::drop::wire::DeviceKind,
    /// Snap Drop: im Netz per mDNS finden/gefunden werden (in Tests aus).
    pub drop_mdns: bool,
    /// Snap Drop: kann einem Hotspot beitreten (Offline-Weg).
    pub drop_hotspot: bool,
}

/// Prüft eigene Relais-Adressen: nur `https://` mit Rechnername, ohne Zugangsdaten, höchstens 8.
fn check_relay_urls(urls: &[String]) -> Result<Vec<String>> {
    if urls.len() > 8 {
        anyhow::bail!("Höchstens 8 eigene Relais (relay_urls).");
    }
    urls.iter()
        .map(|u| {
            let url = reqwest::Url::parse(u.trim()).map_err(|e| anyhow::anyhow!("Ungültiges Relais {u:?}: {e}"))?;
            if url.scheme() != "https" || url.host_str().is_none_or(str::is_empty) {
                anyhow::bail!("Relais {u:?} muss https:// mit Rechnernamen verwenden.");
            }
            if !url.username().is_empty() || url.password().is_some() || url.query().is_some() {
                anyhow::bail!("Relais {u:?}: keine Zugangsdaten oder Parameter in der Adresse.");
            }
            Ok(url.to_string())
        })
        .collect()
}

impl Config {
    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("snap.db")
    }

    pub fn blob_store_path(&self) -> PathBuf {
        self.data_dir.join("blobs")
    }

    pub fn drop_key_path(&self) -> PathBuf {
        self.data_dir.join("drop.key")
    }

    pub fn secret_key_path(&self) -> PathBuf {
        self.data_dir.join("secret.key")
    }

    pub fn thumb_dir(&self) -> PathBuf {
        self.data_dir.join("thumbs")
    }

    pub fn index_path(&self) -> PathBuf {
        self.data_dir.join("index.db")
    }

    /// Standardpfad der Konfigurationsdatei (oder `SPACE_CONFIG`).
    pub fn default_config_path() -> Result<PathBuf> {
        if let Some(p) = env_path("SPACE_CONFIG") {
            return Ok(p);
        }
        let dirs = project_dirs()?;
        Ok(dirs.config_dir().join("config.toml"))
    }

    /// Lädt die Konfiguration. Existiert die Datei nicht, wird eine kommentierte
    /// Vorlage angelegt. Umgebungsvariablen überschreiben Dateiwerte.
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let path = match path {
            Some(p) => p.to_path_buf(),
            None => Self::default_config_path()?,
        };

        let file = if path.exists() {
            let contents =
                fs::read_to_string(&path).with_context(|| format!("Konfiguration {} nicht lesbar", path.display()))?;
            toml::from_str::<ConfigFile>(&contents)
                .with_context(|| format!("Konfiguration {} ist ungültig", path.display()))?
        } else {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("Konfigurationsordner {} nicht anlegbar", parent.display()))?;
            }
            fs::write(&path, CONFIG_TEMPLATE)
                .with_context(|| format!("Konfiguration {} nicht schreibbar", path.display()))?;
            ConfigFile::default()
        };

        Self::resolve(file)
    }

    /// Kombiniert Dateiwerte, Umgebungsvariablen und Standardpfade.
    pub fn resolve(file: ConfigFile) -> Result<Self> {
        let dirs = project_dirs()?;

        let data_dir = env_path("SPACE_DATA_DIR")
            .or(file.data_dir.map(expand_tilde))
            .unwrap_or_else(|| dirs.data_dir().to_path_buf());

        let socket_path = env_path("SPACE_SOCKET")
            .or(file.socket_path.map(expand_tilde))
            .or_else(|| {
                flatpak_socket(
                    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
                    std::env::var("FLATPAK_ID").ok().as_deref(),
                )
            })
            .unwrap_or_else(|| match dirs.runtime_dir() {
                Some(rt) => rt.join("snap.sock"),
                None => data_dir.join("snap.sock"),
            });

        let download_dir =
            env_path("SPACE_DOWNLOAD_DIR").or(file.download_dir.map(expand_tilde)).unwrap_or_else(|| {
                directories::UserDirs::new()
                    .and_then(|u| u.download_dir().map(|d| d.to_path_buf()))
                    .unwrap_or_else(|| data_dir.join("downloads"))
                    .join(APP_NAME)
            });
        let drop_dir = file.drop_dir.map(expand_tilde).unwrap_or_else(|| {
            directories::UserDirs::new()
                .and_then(|u| u.download_dir().map(|d| d.to_path_buf()))
                .unwrap_or_else(|| data_dir.join("downloads"))
                .join("Snap Drop")
        });

        let pin_dir = env_path("SPACE_PIN_DIR").or(file.pin_dir.map(expand_tilde)).unwrap_or_else(|| {
            directories::BaseDirs::new().map(|b| b.home_dir().join("Snap")).unwrap_or_else(|| data_dir.join("pinned"))
        });

        let trash_dir = home_trash_dir(
            std::env::var_os("HOST_XDG_DATA_HOME").map(PathBuf::from),
            std::env::var_os("FLATPAK_ID").is_some(),
            directories::BaseDirs::new().map(|b| (b.home_dir().to_path_buf(), b.data_dir().to_path_buf())),
        )
        .unwrap_or_else(|| data_dir.join("Trash"));
        Ok(Self {
            data_dir,
            socket_path,
            download_dir,
            retention_days: file.retention_days.unwrap_or(30),
            connect_timeout_secs: file.connect_timeout_secs.unwrap_or(10).max(1),
            bind_port: file.bind_port,
            use_relay: file.use_relay.unwrap_or(true),
            relay_urls: check_relay_urls(&file.relay_urls)?,
            relay_fallback_n0: file.relay_fallback_n0.unwrap_or(true),
            device_name: file
                .device_name
                .map(|n| n.trim().to_string())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(hostname),
            sync_interval_hours: file.sync_interval_hours.unwrap_or(6.0).max(0.0),
            live_connections: file.live_connections.unwrap_or(true),
            pin_dir,
            pin_max_bytes: (file.pin_max_gb.unwrap_or(0.0).max(0.0) * 1e9) as u64,
            index_enabled: file.index_enabled.unwrap_or(true),
            index_home: true,
            index_drives: file.index_drives.unwrap_or(true),
            index_max_watches: file.index_max_watches.unwrap_or(50_000),
            scan_parallel: 0,
            trash_dir,
            ops_hourly_limit: file.ops_hourly_limit.unwrap_or(100),
            thumb_cache_bytes: file.thumb_cache_mb.unwrap_or(500).max(10) * 1024 * 1024,
            stream_port: file.stream_port.unwrap_or(0),
            stream_cache_bytes: file.stream_cache_mb.unwrap_or(2048) * 1024 * 1024,
            upload_daily_gb: file.upload_daily_gb.unwrap_or(20),
            upload_reserve_gb: file.upload_reserve_gb.unwrap_or(5),
            link_default_days: file.link_default_days.unwrap_or(7).clamp(1, 3650),
            drop_dir,
            storage_root: None,
            drop_kind: crate::drop::wire::DeviceKind::Laptop,
            drop_mdns: true,
            drop_hotspot: false,
        })
    }

    /// Konfiguration mit allen Daten unterhalb eines Wurzelordners (für Tests / portable Setups).
    pub fn portable(root: &Path) -> Self {
        Self {
            data_dir: root.join("data"),
            socket_path: root.join("run").join("snap.sock"),
            download_dir: root.join("downloads"),
            retention_days: 30,
            connect_timeout_secs: 5,
            bind_port: None,
            use_relay: true,
            relay_urls: Vec::new(),
            relay_fallback_n0: true,
            device_name: "Testgerät".to_string(),
            sync_interval_hours: 0.0,
            live_connections: true,
            pin_dir: root.join("Snap"),
            pin_max_bytes: 0,
            index_enabled: true,
            index_home: false,
            index_drives: false,
            index_max_watches: 10_000,
            scan_parallel: 0,
            trash_dir: root.join("Trash"),
            ops_hourly_limit: 100,
            thumb_cache_bytes: 50 * 1024 * 1024,
            stream_port: 0,
            stream_cache_bytes: 256 * 1024 * 1024,
            upload_daily_gb: 20,
            upload_reserve_gb: 0,
            link_default_days: 7,
            drop_dir: root.join("Snap Drop"),
            storage_root: None,
            drop_kind: crate::drop::wire::DeviceKind::Laptop,
            drop_mdns: false,
            drop_hotspot: false,
        }
    }
}

/// Hostname des Systems als Standard-Gerätename.
fn hostname() -> String {
    ["/proc/sys/kernel/hostname", "/etc/hostname"]
        .iter()
        .find_map(|p| fs::read_to_string(p).ok())
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "snap-gerät".to_string())
}

fn project_dirs() -> Result<directories::ProjectDirs> {
    directories::ProjectDirs::from("", "", APP_NAME)
        .context("Home-Verzeichnis konnte nicht ermittelt werden (ist $HOME gesetzt?)")
}

/// Home-Papierkorb (`$XDG_DATA_HOME/Trash`). Im Flatpak ist `$XDG_DATA_HOME` der App-eigene
/// Ordner unter `~/.var/app/…` – ein eigener Einhängepunkt, in den sich Dateien aus dem
/// Home-Ordner nicht umbenennen lassen (EXDEV). Dort gilt daher der Papierkorb des Systems
/// (`$HOST_XDG_DATA_HOME/Trash`, sonst `~/.local/share/Trash`), den auch andere Dateimanager zeigen.
fn home_trash_dir(host_data: Option<PathBuf>, flatpak: bool, base: Option<(PathBuf, PathBuf)>) -> Option<PathBuf> {
    let (home, data) = base?;
    if let Some(h) = host_data.filter(|h| h.is_absolute()) {
        return Some(h.join("Trash"));
    }
    if flatpak {
        return Some(home.join(".local/share/Trash"));
    }
    Some(data.join("Trash"))
}

/// Socket in Flatpak: Jede Instanz der App (Fenster, Dienst aus dem Autostart) hat ein eigenes
/// `$XDG_RUNTIME_DIR`; gemeinsam ist nur `$XDG_RUNTIME_DIR/app/<App-ID>` (von Flatpak mit 0700
/// angelegt, nur für diese App und den Nutzer erreichbar). Dort liegt der Socket, damit das Fenster
/// einen Dienst findet, der getrennt von ihm läuft.
fn flatpak_socket(runtime: Option<PathBuf>, flatpak_id: Option<&str>) -> Option<PathBuf> {
    let id = flatpak_id.filter(|id| {
        !id.is_empty()
            && id.len() <= 255
            && !id.starts_with('.')
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
    })?;
    let rt = runtime.filter(|r| r.is_absolute())?;
    Some(rt.join("app").join(id).join("snap.sock"))
}

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(|v| expand_tilde(PathBuf::from(v)))
}

/// Ersetzt ein führendes `~/` durch das Home-Verzeichnis.
fn expand_tilde(path: PathBuf) -> PathBuf {
    if let Ok(rest) = path.strip_prefix("~") {
        if let Some(home) = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf()) {
            return home.join(rest);
        }
    }
    path
}

impl Config {
    /// Wurzel für „Alle Dateien“: eingestellter Speicher oder das Home-Verzeichnis.
    pub fn device_root(&self) -> Option<PathBuf> {
        self.storage_root.clone().or_else(|| directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf()))
    }
}

const CONFIG_TEMPLATE: &str = r#"# Snap / space-daemon Konfiguration
# Alle Werte sind optional. Auskommentierte Werte zeigen den Standard.

# Datenbank, Blob-Store und Node-Schlüssel (secret.key)
# data_dir = "~/.local/share/snap"

# IPC-Socket zwischen CLI und Daemon (Standard: $XDG_RUNTIME_DIR/snap/snap.sock)
# socket_path = "/run/user/1000/snap/snap.sock"

# Zielordner für Downloads ohne expliziten Zielpfad
# download_dir = "~/Downloads/snap"

# Tage, die gelöschte Dateien im Papierkorb bleiben (0 = beim nächsten Aufräumen entfernen)
# retention_days = 30

# Timeout für den Verbindungsaufbau zu einem Peer in Sekunden
# connect_timeout_secs = 10

# Fester UDP-Port für Iroh (z. B. für Docker/Portfreigabe). Standard: zufällig
# bind_port = 11204

# false = keine öffentlichen n0-Relais / kein n0-DNS (nur direkte Verbindungen, z. B. im LAN).
# Tickets enthalten dann direkte IP-Adressen.
# use_relay = true

# Eigenes Iroh-Relais (Einrichtung: gateway/relay/README.md). Ohne Angabe: öffentliche n0-Relais.
# Relais sehen, welche Geräte wann verbunden sind, aber nie Inhalte (Ende-zu-Ende-verschlüsselt).
# relay_urls = ["https://relay.example.org"]
# Zusätzlich die n0-Relais als Ausweich, falls das eigene nicht erreichbar ist (Standard: true)
# relay_fallback_n0 = true

# Name dieses Geräts, wie er auf gekoppelten Geräten angezeigt wird (Standard: Hostname)
# device_name = "Arch-Desktop"

# Automatischer Abgleich der Dateilisten mit gekoppelten Geräten, in Stunden (±30 % Zufall).
# Zusätzlich wird bei Nutzung (list, sync) und bei Kontakt mit einem Gerät abgeglichen.
# 0 = nur bei Nutzung/Kontakt.
# sync_interval_hours = 6

# Stehende Verbindungen zu gekoppelten Geräten: Änderungen und Online-Status sofort.
# Hinweis: Relais/Netzbeobachter sehen dadurch, wann deine Geräte online sind.
# live_connections = true

# Gepinnte (offline verfügbare) Dateien anderer Geräte: ~/Snap/<Gerät>/<Freigabe>/…
# pin_dir = "~/Snap"
# Kontingent in GB (0 = unbegrenzt)
# pin_max_gb = 0

# Lokale Suche über Home-Ordner und angeschlossene Laufwerke (Index bleibt auf diesem Gerät).
# index_enabled = true
# index_drives = true
# index_max_watches = 50000

# Gekoppelte Geräte: höchstens so viele Dateien pro Stunde verändern (umbenennen, verschieben,
# löschen), darüber wird eine Bestätigung auf diesem Gerät verlangt (space-daemon ops pending).
# ops_hourly_limit = 100

# Größe des Caches für Vorschaubilder (MB).
# thumb_cache_mb = 500

# Lokaler Streaming-Server (nur 127.0.0.1) für Player wie VLC/mpv. 0 = Port frei wählen.
# stream_port = 0
# stream_cache_mb = 2048

# Hochladen durch gekoppelte Geräte: GB pro Gerät und Tag, und wie viel Platz frei bleiben muss.
# Zur Laufzeit änderbar: space-daemon settings set upload_daily_gb 50
# upload_daily_gb = 20
# upload_reserve_gb = 5

# Freigabelinks (Cloudflare Worker + R2): Gültigkeit neuer Links in Tagen.
# Einrichtung: space-daemon links setup (siehe gateway/cloudflare/README.md)
# link_default_days = 7
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_in_flatpak_im_gemeinsamen_app_ordner() {
        let rt = Some(PathBuf::from("/run/user/1000"));
        assert_eq!(
            flatpak_socket(rt.clone(), Some("de.snap.desktop")),
            Some(PathBuf::from("/run/user/1000/app/de.snap.desktop/snap.sock"))
        );
        // Außerhalb von Flatpak, ohne Laufzeitordner oder mit seltsamer ID: Standardpfad.
        assert_eq!(flatpak_socket(rt.clone(), None), None);
        assert_eq!(flatpak_socket(None, Some("de.snap.desktop")), None);
        assert_eq!(flatpak_socket(Some(PathBuf::from("rel")), Some("de.snap.desktop")), None);
        for bad in ["", "..", "../x", "a/b", ".hidden", "de snap"] {
            assert_eq!(flatpak_socket(rt.clone(), Some(bad)), None, "{bad}");
        }
    }

    #[test]
    fn relay_urls_are_checked() {
        let ok = check_relay_urls(&["https://relay.example.org".into()]).unwrap();
        assert_eq!(ok, ["https://relay.example.org/"]);
        for bad in [
            "http://relay.example.org",
            "https://user:pw@relay.example.org",
            "https://relay.example.org/?token=x",
            "relay.example.org",
            "file:///etc/passwd",
        ] {
            assert!(check_relay_urls(&[bad.into()]).is_err(), "{bad}");
        }
        assert!(check_relay_urls(&vec!["https://a.example".to_string(); 9]).is_err());
        assert!(check_relay_urls(&[]).unwrap().is_empty());
    }

    #[test]
    fn template_parses() {
        let parsed: ConfigFile = toml::from_str(CONFIG_TEMPLATE).unwrap();
        assert!(parsed.data_dir.is_none());
    }

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(toml::from_str::<ConfigFile>("db_path = \"x\"").is_err());
    }

    #[test]
    fn tilde_is_expanded() {
        let p = expand_tilde(PathBuf::from("~/foo"));
        assert!(!p.starts_with("~"));
        assert!(p.ends_with("foo"));
    }

    #[test]
    fn papierkorb_im_flatpak_ist_der_des_systems() {
        let base = Some((PathBuf::from("/home/a"), PathBuf::from("/home/a/.var/app/de.snap.desktop/data")));
        assert_eq!(
            home_trash_dir(None, false, base.clone()),
            Some(PathBuf::from("/home/a/.var/app/de.snap.desktop/data/Trash"))
        );
        assert_eq!(home_trash_dir(None, true, base.clone()), Some(PathBuf::from("/home/a/.local/share/Trash")));
        assert_eq!(
            home_trash_dir(Some(PathBuf::from("/home/a/.daten")), true, base.clone()),
            Some(PathBuf::from("/home/a/.daten/Trash"))
        );
        // Relative Angaben aus der Umgebung werden ignoriert
        assert_eq!(
            home_trash_dir(Some(PathBuf::from("rel")), true, base),
            Some(PathBuf::from("/home/a/.local/share/Trash"))
        );
    }
}
