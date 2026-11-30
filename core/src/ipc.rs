//! IPC-Protokoll zwischen CLI und Daemon über einen Unix-Socket.
//!
//! Jede Nachricht ist ein JSON-Dokument mit vorangestellter Länge (u32, Big Endian).
//! Nachrichten über [`MAX_FRAME_LEN`] werden abgelehnt.

use crate::api::error::ErrorCode;
use crate::database::{AuditEntry, DeviceInfo, FileRecord, PeerInfo, PendingJob, RemoteFile, ShareInfo};
use anyhow::{bail, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::path::PathBuf;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Maximale Größe einer IPC-Nachricht (1 MiB).
pub const MAX_FRAME_LEN: u32 = 1024 * 1024;

/// Version des API-Vertrags. Bei inkompatiblen Änderungen erhöhen.
pub const API_VERSION: u32 = 1;

/// Jede Anfrage über den Socket ist mit der API-Version umhüllt.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Envelope {
    pub v: u32,
    pub req: Request,
}

impl Envelope {
    pub fn new(req: Request) -> Self {
        Self { v: API_VERSION, req }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ScanResult {
    pub name: String,
    pub added_or_changed: usize,
    pub deleted: usize,
    pub unchanged: usize,
    pub skipped: usize,
}

/// Ein Pin mit Fortschritt.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct PinInfo {
    pub id: i64,
    pub origin: String,
    pub origin_name: Option<String>,
    pub share: String,
    pub prefix: String,
    /// Lokaler Ordner der Spiegelung.
    pub path: PathBuf,
    pub files_ok: u64,
    pub files_pending: u64,
    pub conflicts: u64,
    pub bytes: u64,
    /// Zwei-Wege-Sync eingeschaltet.
    #[serde(default)]
    pub two_way: bool,
    /// Angehaltene Löschungen (warten auf Bestätigung).
    #[serde(default)]
    pub held_deletes: u64,
}

/// Seitenweise Abfrage des Katalogs (für Oberflächen).
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct BrowseQuery {
    /// `None` = alle Geräte, `Some("self")` = dieses Gerät, sonst Node-ID.
    pub device: Option<String>,
    /// Teilstring im Dateinamen (ohne Groß-/Kleinschreibung).
    pub search: Option<String>,
    /// Für einfache Fälle. Bei großen Katalogen besser `after` verwenden (konstant schnell).
    pub offset: u32,
    /// Maximal [`MAX_BROWSE_LIMIT`]; 0 = Standard (100).
    pub limit: u32,
    /// Fortsetzung hinter diesem Eintrag (Keyset-Pagination, `next` der vorigen Seite).
    #[serde(default)]
    pub after: Option<BrowseCursor>,
}

/// Position im Katalog: Sortierschlüssel des letzten Eintrags einer Seite.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct BrowseCursor {
    pub name: String,
    /// Leer = dieses Gerät.
    pub origin: String,
    pub hash: String,
}

pub const MAX_BROWSE_LIMIT: u32 = 500;

/// Eine Seite eines Ordners im Katalog eines anderen Geräts.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteDirPage {
    /// Direkte Unterordner (in der Wurzel: Freigaben).
    pub dirs: Vec<String>,
    pub files: Vec<CatalogItem>,
    /// Fortsetzung für die nächste Seite (`after`).
    pub next: Option<String>,
}

/// Eine Textmarker-Ebene aus der Oberfläche.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct PdfLayer {
    pub page: usize,
    pub strokes: Vec<crate::pdfsign::pdf::Stroke>,
    /// Farbe als "#rrggbb".
    pub color: String,
    /// Strichbreite relativ zur Seitenbreite.
    pub width: f32,
}

/// Ein Eintrag im Katalog, egal ob lokal oder auf einem anderen Gerät.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct CatalogItem {
    /// `None` = dieses Gerät.
    pub origin: Option<String>,
    pub origin_name: Option<String>,
    pub hash: String,
    pub name: String,
    pub size: u64,
    pub created_at: i64,
    /// Lokaler Pfad (nur bei eigenen Dateien).
    pub path: Option<String>,
    /// Ordner-Freigabe (`None` = einzeln veröffentlicht).
    #[serde(default)]
    pub share: Option<String>,
    /// Pfad relativ zur Freigabe.
    #[serde(default)]
    pub rel_path: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum Request {
    /// Datei freigeben. `path` muss absolut sein (die CLI löst relative Pfade auf).
    Publish {
        path: PathBuf,
    },
    /// Datei herunterladen. `target` ist ein Ticket oder ein Hash(-Präfix) aus dem Katalog.
    Download {
        target: String,
        output: Option<PathBuf>,
        force: bool,
    },
    /// Datei(en) in den Papierkorb verschieben (Soft-Delete). Wird sofort nicht mehr ausgeliefert.
    Delete {
        hash: Option<String>,
        path: Option<PathBuf>,
    },
    /// Katalog anzeigen: eigene Freigaben und Dateien gekoppelter Geräte.
    /// Ist der Stand älter als 5 Minuten, wird im Hintergrund abgeglichen.
    List,
    /// Sofort mit allen gekoppelten Geräten abgleichen.
    Sync,
    /// Einladungscode für ein neues Gerät erzeugen.
    PairInvite,
    /// Warten, bis die aktuelle Einladung angenommen wurde (oder abläuft).
    PairInviteWait,
    /// Mit einem Einladungscode koppeln.
    PairJoin {
        code: String,
    },
    /// Gekoppelte Geräte auflisten.
    PairList,
    /// Gerät entkoppeln (Name oder Node-ID-Präfix).
    PairRemove {
        device: String,
    },
    /// Einem gekoppelten Gerät ein Recht gewähren (z. B. "files.read" für einen Ordner).
    PairGrant {
        device: String,
        capability: String,
        folder: Option<PathBuf>,
    },
    /// Ein Recht entziehen (`folder = None`: in allen Ordnern).
    PairRevoke {
        device: String,
        capability: String,
        folder: Option<PathBuf>,
    },
    /// Audit-Log der Operationen fremder Geräte (neueste zuerst).
    Audit {
        limit: u32,
    },
    /// Ordner freigeben. `devices = None`: alle gekoppelten (auch künftige) Geräte.
    ShareAdd {
        path: PathBuf,
        name: Option<String>,
        devices: Option<Vec<String>>,
    },
    ShareList,
    ShareRemove {
        name: String,
    },
    /// Freigabe(n) sofort neu scannen (`None` = alle).
    ShareRescan {
        name: Option<String>,
    },
    /// Freigabe (oder Unterordner) eines anderen Geräts offline verfügbar machen:
    /// "Fotos", "Fotos/2024" oder eindeutig "PC:Fotos/2024".
    PinAdd {
        target: String,
        /// Zwei-Wege-Sync: lokale Änderungen gehen zum Ursprung zurück (braucht dort
        /// `files.write` und `files.delete`).
        #[serde(default)]
        two_way: bool,
    },
    /// Zwei-Wege-Sync eines Pins ein- oder ausschalten.
    PinTwoWay {
        id: i64,
        enabled: bool,
    },
    /// Angehaltene Löschungen eines Zwei-Wege-Pins ausführen (`allow`) oder verwerfen (die
    /// Dateien bleiben erhalten und werden wiederhergestellt).
    PinAllowDeletes {
        id: i64,
        allow: bool,
    },
    PinList,
    /// Pin entfernen (die bereits gespiegelten Dateien bleiben liegen).
    PinRemove {
        id: i64,
    },
    /// Vollständiges Ticket einer freigegebenen Datei abfragen.
    Ticket {
        hash: String,
    },
    /// Offline-Warteschlange anzeigen.
    Queue,
    /// Job aus der Warteschlange entfernen.
    QueueCancel {
        id: i64,
    },
    /// Job sofort erneut versuchen (setzt auch das Backoff des Peers zurück).
    QueueRetry {
        id: i64,
    },
    /// Bekannte Peers mit Status anzeigen.
    Peers,
    /// Informationen über den laufenden Daemon.
    Info,
    /// Katalog seitenweise abfragen (für Oberflächen).
    Browse(BrowseQuery),
    /// Ordner im Katalog eines gekoppelten Geräts (lokale Kopie): Unterordner und Dateien.
    /// `share = None`: Wurzel (Freigaben und einzeln geteilte Dateien). Nur lokal.
    RemoteDir {
        device: String,
        #[serde(default)]
        share: Option<String>,
        #[serde(default)]
        dir: String,
        #[serde(default)]
        after: Option<String>,
        #[serde(default)]
        limit: u32,
    },
    /// Ereignisse abonnieren: Die Verbindung bleibt offen, der Daemon sendet
    /// fortlaufend `Response::Event`.
    Subscribe,
    /// Lokale Suche in den indexierten Orten (Name enthält `query`). Nur lokal.
    Search {
        query: String,
        #[serde(default)]
        filter: crate::index::SearchFilter,
        limit: u32,
    },
    /// Volltextsuche im Inhalt von Dokumenten (lokaler Index). Nur lokal.
    ContentSearch {
        query: String,
        limit: u32,
    },
    /// Ordnerinhalt live lesen (Explorer), Ordner zuerst, seitenweise. Nur lokal.
    ListDir {
        path: PathBuf,
        #[serde(default)]
        show_hidden: bool,
        #[serde(default)]
        offset: u32,
        limit: u32,
        /// Fortsetzung hinter diesem Eintrag (`next` der vorigen Seite); hat Vorrang vor `offset`.
        #[serde(default)]
        after: Option<String>,
    },
    /// Digitale ID zum Signieren: Stand (ohne Geheimnisse). Nur lokal.
    SignIdInfo,
    /// Neue digitale ID (ersetzt keine bestehende). Nur lokal.
    SignIdCreate {
        name: String,
        password: crate::fileops::archive::Password,
    },
    /// Verschlüsselte ID-Datei in den Ordner `dest` exportieren (zum Übertragen). Nur lokal.
    SignIdExport {
        dest: PathBuf,
    },
    /// ID-Datei importieren (ersetzt keine bestehende). Nur lokal.
    SignIdImport {
        path: PathBuf,
    },
    SignIdDelete,
    /// Gezeichnete Unterschrift speichern bzw. lesen (Striche, normiert). Nur lokal.
    SignatureSave {
        strokes: Vec<crate::pdfsign::pdf::Stroke>,
    },
    SignatureGet,
    /// Textmarker in ein PDF übernehmen. `mode`: "copy" (neue Datei) oder "temp" (für Ersetzen).
    PdfMark {
        path: PathBuf,
        layers: Vec<PdfLayer>,
        mode: String,
    },
    /// PDF signieren (sichtbar + PAdES). `mode` wie bei `PdfMark`. Nur lokal.
    PdfSign {
        path: PathBuf,
        placement: crate::pdfsign::Placement,
        password: crate::fileops::archive::Password,
        mode: String,
    },
    /// Signaturen eines PDFs prüfen. Nur lokal.
    PdfVerify {
        path: PathBuf,
    },
    /// Word-Datei (DOCX) als einfache Leseansicht lesen. Bilder landen in `image_dir`. Nur lokal.
    ReadDocx {
        path: PathBuf,
        #[serde(default)]
        image_dir: Option<PathBuf>,
    },
    /// Leseansicht für DOCX, ODT/ODS/ODP, EPUB, PPTX, XLSX (nach Endung). Nur lokal.
    ReadDocument {
        path: PathBuf,
        #[serde(default)]
        image_dir: Option<PathBuf>,
    },
    /// Inhalt eines Archivs (ZIP, TAR, TAR.GZ) auflisten, ohne zu entpacken. Nur lokal.
    ArchiveList {
        path: PathBuf,
    },
    /// Indexierte Orte anzeigen.
    IndexRoots,
    /// Ordner zur Suche hinzufügen (oder wieder aktivieren).
    IndexAdd {
        path: PathBuf,
    },
    /// Ort aus der Suche entfernen (bleibt deaktiviert, auch für erkannte Laufwerke).
    IndexRemove {
        id: i64,
    },
    /// Alle Orte sofort abgleichen.
    IndexRescan,
    /// Dateioperation ausführen. `wait = false`: sofort `FileOpStarted`, Fortschritt und Ende
    /// als Ereignisse; `wait = true`: Antwort erst nach Abschluss.
    FileOp {
        op: crate::fileops::jobs::FileOp,
        #[serde(default)]
        wait: bool,
    },
    /// Laufende Dateioperation abbrechen.
    FileOpCancel {
        job: u64,
    },
    /// Letzte Dateioperation rückgängig machen.
    Undo,
    TrashList,
    /// Eintrag wiederherstellen; `keep_both`: bei belegtem Ziel freien Namen wählen.
    TrashRestore {
        id: String,
        #[serde(default)]
        keep_both: bool,
    },
    /// Eintrag endgültig löschen.
    TrashPurge {
        id: String,
    },
    /// Papierkorb leeren (endgültig).
    TrashEmpty,
    /// Dateioperation auf einem gekoppelten Gerät ausführen (in dessen Freigaben).
    RemoteOp {
        device: String,
        op: crate::remote_ops::RemoteOp,
    },
    /// Angehaltene Fernoperationen anderer Geräte (Massenschutz).
    OpsPending,
    OpsApprove {
        id: i64,
    },
    OpsReject {
        id: i64,
    },
    /// Vorschaubild (JPEG im lokalen Cache) für eine Bilddatei.
    Thumbnail {
        path: PathBuf,
        #[serde(default)]
        size: crate::media::ThumbSize,
    },
    /// Metadaten (EXIF, Audio-/Video-Tags, erkannte Art).
    Metadata {
        path: PathBuf,
    },
    /// Lokale Streaming-Adresse (http://127.0.0.1:…) für eine Datei – auch von anderen Geräten.
    /// Ziel wie bei `Download`: Ticket, Hash-Präfix, Name oder Freigabe/Pfad.
    StreamUrl {
        target: String,
    },
    /// Vorschaubild einer Datei in der Freigabe eines gekoppelten Geräts (braucht dort files.read).
    RemoteThumbnail {
        device: String,
        share: String,
        path: String,
        #[serde(default)]
        size: crate::media::ThumbSize,
    },
    /// Einstellungen (Grenzen) mit aktuellen Werten und Standardwerten.
    Settings,
    /// Einstellung ändern (`value = None`: zurück zum Standard aus config.toml). Gilt sofort.
    SettingSet {
        key: String,
        value: Option<i64>,
    },
    /// Datei auf ein gekoppeltes Gerät hochladen (Warteschlange; wird nachgeholt, wenn es offline ist).
    Upload {
        device: String,
        share: String,
        #[serde(default)]
        dest_dir: String,
        path: PathBuf,
    },
    UploadList,
    UploadCancel {
        id: i64,
    },
    /// Wartende und fehlgeschlagene Uploads sofort erneut versuchen.
    UploadRetry,
    /// Ordner beobachten und neue Dateien automatisch hochladen (z. B. Kamera).
    UploadRuleAdd {
        path: PathBuf,
        device: String,
        share: String,
        #[serde(default)]
        dest_dir: String,
    },
    UploadRuleList,
    UploadRuleRemove {
        id: i64,
    },
    /// Freigabelinks einrichten (Cloudflare R2 oder anderer S3-Speicher + Worker-Adresse).
    LinkSetup(crate::links::LinkSettings),
    /// Link für eine Datei erstellen (verschlüsselt hochladen). `days`/`max_downloads`/`password` optional.
    LinkCreate {
        path: PathBuf,
        days: Option<u32>,
        max_downloads: Option<u32>,
        password: Option<String>,
    },
    LinkList,
    /// Snap Drop: Stand (Sichtbarkeit, Name, Fingerabdruck, Code).
    DropStatus,
    DropSetVisibility {
        mode: crate::drop::Mode,
    },
    /// Suche nach Geräten in der Nähe (mDNS) starten oder stoppen.
    DropBrowse {
        on: bool,
    },
    DropNearby,
    /// Gerät per Code (QR/Abtippen) hinzufügen und abfragen.
    DropAddCode {
        code: String,
    },
    /// Verbindungsdaten aus Bluetooth (Base64) übernehmen.
    DropAddPeer {
        info: String,
    },
    /// Eigene Verbindungsdaten für Bluetooth (Base64), solange sichtbar.
    DropConnectInfo,
    /// Sitzung neu starten (nach einem Netzwechsel, z. B. Hotspot-Beitritt); neue Verbindungsdaten.
    DropRefresh,
    /// Dateien senden (antwortet nach dem Ende der Übertragung).
    DropSend {
        peer: String,
        #[serde(default)]
        paths: Vec<PathBuf>,
        /// Geteilter Text oder Link (statt oder zusätzlich zu Dateien).
        #[serde(default)]
        text: Option<String>,
        /// Vorschlag: beim Empfänger nach so vielen Sekunden in den Papierkorb (3600, 86400, 604800).
        #[serde(default)]
        expire: Option<u32>,
    },
    DropOffers,
    DropRespond {
        id: u64,
        accept: bool,
        #[serde(default)]
        block: bool,
    },
    /// Vorschaubild eines Angebots (PNG, Base64).
    DropPreview {
        id: u64,
    },
    DropContacts,
    DropSaveContact {
        id: u64,
    },
    DropRemoveContact {
        key: String,
    },
    /// Kontakt lokal umbenennen (`None` = Name des Geräts).
    DropRenameContact {
        key: String,
        alias: Option<String>,
    },
    /// Eigenen Anzeigenamen setzen (`None` = Gerätename).
    DropSetName {
        name: Option<String>,
    },
    DropBlocked,
    DropUnblock {
        key: String,
    },
    /// „Alle Dateien“ dieses Geräts für alle gekoppelten Geräte sichtbar machen (oder nicht mehr).
    /// Ausgenommen: App-Daten, versteckte Ordner und Snap-eigene Ordner.
    ShareAll {
        enabled: bool,
    },
    /// Wartende Kopplung bestätigen oder ablehnen (nach Vergleich des Prüfcodes).
    PairConfirm {
        accept: bool,
    },
    /// Text in die Zwischenablage eines eigenen Geräts legen (braucht dort `clipboard.write`).
    ClipboardSend {
        device: String,
        text: String,
    },
    /// Zuletzt empfangene Zwischenablage abholen (einmalig, höchstens 5 Minuten alt).
    ClipboardPending,
    /// Gerät finden: ein eigenes Gerät 30 Sekunden klingeln lassen (`stop`: Klingeln beenden).
    /// Braucht dort das Recht `device.ring`.
    Ring {
        device: String,
        #[serde(default)]
        stop: bool,
    },
    /// Klingeln auf diesem Gerät beenden (alle Oberflächen hören auf).
    RingStop,
    /// Sicherheitsübersicht: Rechte, Freigaben, Links, Sichtbarkeit, Tresor, Hinweise. Nur lokal.
    SecurityOverview,
    /// Tresor: Zustand (gibt es ihn, entsperrt, Anzahl Dateien).
    VaultStatus,
    /// Tresor anlegen; Antwort enthält den Wiederherstellungscode (nur dieses eine Mal).
    VaultCreate {
        password: crate::fileops::archive::Password,
    },
    VaultUnlock {
        password: crate::fileops::archive::Password,
    },
    /// Mit dem Wiederherstellungscode entsperren und ein neues Passwort setzen.
    VaultRecover {
        code: crate::fileops::archive::Password,
        new_password: crate::fileops::archive::Password,
    },
    VaultChangePassword {
        old: crate::fileops::archive::Password,
        new: crate::fileops::archive::Password,
    },
    /// Entsperren per Biometrie einrichten: Passwort plus 32-Byte-Geräteschlüssel (Base64), den
    /// die App im Android-Keystore schützt. Der Schlüssel wird nie zurückgegeben.
    VaultDeviceEnable {
        password: crate::fileops::archive::Password,
        secret: crate::fileops::archive::Password,
    },
    /// Mit dem Geräteschlüssel entsperren (Base64).
    VaultDeviceUnlock {
        secret: crate::fileops::archive::Password,
    },
    /// Entsperren per Biometrie abschalten.
    VaultDeviceDisable,
    VaultLock,
    VaultList,
    /// Dateien/Ordner aufnehmen; `remove`: Originale danach löschen (nicht in den Papierkorb).
    VaultAdd {
        paths: Vec<PathBuf>,
        #[serde(default)]
        remove: bool,
    },
    /// Zum Ansehen entschlüsseln (privat, beim Sperren gelöscht).
    VaultOpen {
        id: String,
    },
    /// Entschlüsselt in einen Ordner holen (bleibt im Tresor).
    VaultExport {
        id: String,
        dest_dir: PathBuf,
    },
    VaultRemove {
        id: String,
    },
    /// Laufende Übertragung oder offenes Angebot abbrechen.
    DropCancel {
        id: u64,
    },
    /// Zuletzt empfangene Sendungen.
    DropHistory,
    /// Verlauf löschen (die Dateien bleiben).
    DropHistoryClear,
    /// Von überall empfangen (nur Kontakte) ein- oder ausschalten.
    DropSetRemote {
        enabled: bool,
    },
    /// Darf ein Kontakt von überall senden?
    DropContactRemote {
        key: String,
        ok: bool,
    },
    /// An einen gespeicherten Kontakt senden, egal wo er ist.
    DropSendContact {
        contact: String,
        #[serde(default)]
        paths: Vec<PathBuf>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        expire: Option<u32>,
    },
    /// Weck-Schlüssel der Kontakte in eine private Datei (0600) im Datenordner schreiben und bei
    /// jeder Kontaktänderung aktuell halten (`enable`) bzw. löschen. Nur für das Wecken im
    /// Hintergrund auf Android – die Schlüssel gehen nie über die API.
    DropWakeExport {
        enable: bool,
    },
    /// Im Hintergrund kurz empfangsbereit sein (`secs` = 0 beendet das). Ändert die gespeicherte
    /// Sichtbarkeit nicht. Mit `everyone` wird ein noch laufendes „Alle“-Fenster fortgesetzt.
    DropBackground {
        secs: u32,
        #[serde(default)]
        everyone: bool,
    },
    /// Offline-Weg: Kurzanfrage (Base64) aus Bluetooth prüfen.
    DropHotspotParse {
        data: String,
    },
    /// Offline-Weg: Kurzanfrage angenommen.
    DropHotspotAccept {
        data: String,
    },
    /// Offline-Weg (Sender): Kurzanfrage für einen eben geöffneten Hotspot bauen.
    DropHotspotRequest {
        ssid: String,
        passphrase: String,
        paths: Vec<PathBuf>,
    },
    /// Link widerrufen (ID-Präfix); löscht die verschlüsselte Kopie.
    LinkRevoke {
        id: String,
    },
    /// Speicheranalyse eines indexierten Ordners (Unterordner, Dateitypen, größte Dateien).
    SpaceUsage {
        path: PathBuf,
        #[serde(default)]
        limit: u32,
        /// Nur Dateien dieser Kategorie in `largest` (z. B. "Bilder"); `None` = alle.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        category: Option<String>,
    },
    /// Doppelte Dateien finden (`path = None`: alle indexierten Orte). Nur lesend.
    Duplicates {
        path: Option<PathBuf>,
        min_size: Option<u64>,
        #[serde(default)]
        limit: u32,
    },
    /// Foto-Zeitachse: Bilder und Videos nach Aufnahmezeit, neueste zuerst, seitenweise.
    Timeline {
        /// Nur unterhalb dieses indexierten Ordners (sonst alle Orte).
        path: Option<PathBuf>,
        /// Cursor aus der vorherigen Seite.
        before: Option<String>,
        #[serde(default)]
        limit: u32,
    },
    /// Anzahl Fotos/Videos je Monat (für Sprungmarken).
    TimelineMonths {
        path: Option<PathBuf>,
    },
    /// Sicherung einrichten (Ziel + Quellordner + Passwort); liefert den Wiederherstellungsschlüssel.
    BackupCreate {
        target: crate::backup::repo::BackupTarget,
        sources: Vec<PathBuf>,
        password: String,
    },
    /// Bestehende Sicherung verbinden (neues Gerät): Passwort oder Wiederherstellungsschlüssel.
    BackupConnect {
        target: crate::backup::repo::BackupTarget,
        id: String,
        secret: String,
    },
    BackupList,
    BackupSources {
        id: String,
        sources: Vec<PathBuf>,
    },
    BackupRun {
        id: String,
    },
    BackupSnapshots {
        id: String,
    },
    BackupBrowse {
        id: String,
        snapshot: String,
        path: PathBuf,
    },
    /// Datei/Ordner aus einem Stand in `dest` wiederherstellen (nie überschreibend).
    BackupRestore {
        id: String,
        snapshot: String,
        path: PathBuf,
        dest: PathBuf,
    },
    /// Sicherung prüfen (alle Bäume, `sample` Stücke; 0 = alle).
    BackupCheck {
        id: String,
        #[serde(default)]
        sample: u32,
    },
    /// Sicherung von diesem Gerät entfernen (Daten am Ziel bleiben).
    BackupRemove {
        id: String,
    },
}

/// Eine angehaltene Fernoperation, die auf Bestätigung wartet.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ApprovalInfo {
    pub id: i64,
    pub node_id: String,
    pub device_name: Option<String>,
    pub summary: String,
    pub created_at: i64,
}

/// Ein Eintrag beim Lesen eines Ordners.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct DirEntryInfo {
    pub name: String,
    pub kind: crate::index::NodeKind,
    /// Bytes (nur Dateien).
    pub size: u64,
    pub mtime: i64,
    pub hidden: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct DaemonInfo {
    pub node_id: String,
    pub data_dir: PathBuf,
    pub socket_path: PathBuf,
    pub download_dir: PathBuf,
    pub shared_files: u64,
    pub pending_jobs: u64,
    pub use_relay: bool,
    pub device_name: String,
    pub paired_devices: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SyncResult {
    pub node_id: String,
    pub name: String,
    pub ok: bool,
    pub new_entries: usize,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum Response {
    Success {
        message: String,
    },
    Published {
        ticket: String,
        hash: String,
        file_name: String,
        already_shared: bool,
    },
    Downloaded {
        path: PathBuf,
    },
    /// Peer nicht erreichbar – Auftrag liegt in der Warteschlange.
    Queued {
        job_id: i64,
        peer: String,
        reason: String,
        already_queued: bool,
    },
    Ticket {
        ticket: String,
    },
    Catalog {
        local: Vec<FileRecord>,
        remote: Vec<RemoteFile>,
        devices: Vec<DeviceInfo>,
        peers: Vec<PeerInfo>,
        /// Ein Abgleich läuft gerade im Hintergrund.
        syncing: bool,
    },
    SyncReport {
        results: Vec<SyncResult>,
    },
    PairInvite {
        code: String,
        expires_at: i64,
    },
    Paired {
        device: DeviceInfo,
    },
    Devices {
        devices: Vec<DeviceInfo>,
    },
    Audit {
        entries: Vec<AuditEntry>,
    },
    Shares {
        shares: Vec<ShareInfo>,
    },
    ShareAdded {
        share: ShareInfo,
        granted: Vec<String>,
    },
    Scanned {
        results: Vec<ScanResult>,
    },
    Pins {
        pins: Vec<PinInfo>,
        pin_dir: PathBuf,
        used_bytes: u64,
        max_bytes: u64,
    },
    PinAdded {
        pin: PinInfo,
        queued: usize,
    },
    RemoteDir(RemoteDirPage),
    BrowsePage {
        items: Vec<CatalogItem>,
        total: u64,
        /// Cursor für die nächste Seite (`None` = Ende erreicht).
        next: Option<BrowseCursor>,
    },
    Event(crate::events::Event),
    Queue {
        jobs: Vec<PendingJob>,
    },
    Peers {
        peers: Vec<PeerInfo>,
    },
    Info(DaemonInfo),
    SearchResults {
        hits: Vec<crate::index::SearchHit>,
    },
    Docx(crate::docx::DocxDoc),
    Archive(crate::docs::ArchiveListing),
    SignId {
        id: Option<crate::pdfsign::id::IdInfo>,
        /// Eine Unterschrift ist gespeichert.
        has_signature: bool,
    },
    Signature {
        strokes: Vec<crate::pdfsign::pdf::Stroke>,
    },
    PdfWritten {
        path: PathBuf,
    },
    PdfSignatures {
        items: Vec<crate::pdfsign::SignatureReport>,
    },
    DirListing {
        path: PathBuf,
        entries: Vec<DirEntryInfo>,
        /// Gesamtzahl (nach Filter „versteckt“), für die Seitenanzeige.
        total: u64,
        /// Cursor für die nächste Seite (`after`), `None` = letzte Seite.
        #[serde(default)]
        next: Option<String>,
    },
    FileOpStarted {
        job: u64,
    },
    Approvals {
        items: Vec<ApprovalInfo>,
    },
    Thumbnail(crate::media::Thumbnail),
    StreamUrl(crate::stream::StreamInfo),
    Settings {
        items: Vec<crate::settings::SettingInfo>,
    },
    Uploads {
        items: Vec<crate::database::UploadRow>,
    },
    Link(crate::links::LinkInfo),
    SpaceUsage(crate::analysis::SpaceUsage),
    BackupCreated(crate::backup::BackupCreated),
    Backups {
        jobs: Vec<crate::backup::BackupJob>,
    },
    Snapshot(crate::backup::repo::SnapshotInfo),
    Snapshots {
        items: Vec<crate::backup::repo::SnapshotInfo>,
    },
    BackupEntries {
        entries: Vec<crate::backup::engine::BrowseEntry>,
    },
    Restored {
        path: PathBuf,
        files: u64,
    },
    Duplicates(crate::analysis::DuplicateReport),
    Timeline(crate::photos::TimelinePage),
    TimelineMonths {
        months: Vec<crate::photos::MonthCount>,
    },
    DropStatus(crate::drop::DropStatus),
    DropNearby {
        peers: Vec<crate::drop::NearbyPeer>,
    },
    DropPeer(crate::drop::NearbyPeer),
    /// Base64; `None`, solange unsichtbar.
    DropConnectInfo {
        info: Option<String>,
    },
    DropSent(crate::drop::SendResult),
    DropOffers {
        offers: Vec<crate::drop::IncomingOffer>,
    },
    DropPreview {
        png: Option<String>,
    },
    DropContacts {
        contacts: Vec<crate::drop::ContactInfo>,
    },
    DropContact(crate::drop::ContactInfo),
    ClipboardPending {
        name: Option<String>,
        text: Option<String>,
    },
    DropHistory {
        items: Vec<crate::drop::HistoryItem>,
    },

    DropBlocked {
        blocked: Vec<crate::drop::BlockedSender>,
    },
    DropHotspot(crate::drop::HotspotOffer),
    /// Base64-Kurzanfrage für Bluetooth.
    DropHotspotRequest {
        data: String,
    },
    Links {
        items: Vec<crate::links::LinkInfo>,
        /// Worker-Adresse (`None` = noch nicht eingerichtet).
        base_url: Option<String>,
    },
    UploadRules {
        rules: Vec<crate::database::UploadRule>,
    },
    ContentHits {
        hits: Vec<crate::content::ContentHit>,
    },
    SecurityOverview(crate::security::SecurityReport),
    VaultStatus(crate::vault::VaultStatus),
    /// Nur beim Anlegen: zum Aufschreiben anzeigen, nie speichern.
    VaultCreated {
        recovery_code: String,
    },
    VaultEntries {
        entries: Vec<crate::vault::VaultEntry>,
    },
    VaultPath {
        path: PathBuf,
    },
    Metadata(crate::media::MediaInfo),
    FileOpDone {
        job: u64,
        outcome: crate::fileops::jobs::Outcome,
    },
    Trash {
        entries: Vec<crate::fileops::trash::TrashEntry>,
    },
    IndexRoots {
        roots: Vec<crate::index::IndexRoot>,
        /// Beobachtete Ordner (Änderungen sofort sichtbar); der Rest per periodischem Abgleich.
        watched_dirs: u64,
    },
    Error {
        code: ErrorCode,
        message: String,
    },
}

impl Response {
    pub fn error(code: ErrorCode, message: impl Into<String>) -> Self {
        Response::Error { code, message: message.into() }
    }

    /// Wandelt einen Fehler einer Operation in eine Antwort mit Fehlercode um.
    pub fn from_error(e: &anyhow::Error) -> Self {
        Response::Error { code: crate::api::error::code_of(e), message: format!("{e:#}") }
    }
}

/// Schreibt eine Nachricht mit Längenpräfix (maximal [`MAX_FRAME_LEN`]).
pub async fn write_frame<W, T>(writer: &mut W, value: &T) -> Result<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    write_frame_max(writer, value, MAX_FRAME_LEN).await
}

/// Schreibt eine Nachricht mit Längenpräfix und eigenem Größenlimit.
pub async fn write_frame_max<W, T>(writer: &mut W, value: &T, max: u32) -> Result<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() > max as usize {
        bail!("IPC-Nachricht zu groß ({} Byte)", bytes.len());
    }
    writer.write_u32(bytes.len() as u32).await?;
    writer.write_all(&bytes).await?;
    writer.flush().await?;
    Ok(())
}

/// Liest eine Nachricht mit Längenpräfix (maximal [`MAX_FRAME_LEN`]).
pub async fn read_frame<R, T>(reader: &mut R) -> Result<T>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    read_frame_max(reader, MAX_FRAME_LEN).await
}

/// Liest eine Nachricht mit Längenpräfix und eigenem Größenlimit.
pub async fn read_frame_max<R, T>(reader: &mut R, max: u32) -> Result<T>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let len = reader.read_u32().await?;
    if len > max {
        bail!("Nachricht zu groß ({len} Byte, maximal {max})");
    }
    let mut buf = vec![0u8; len as usize];
    reader.read_exact(&mut buf).await?;
    Ok(serde_json::from_slice(&buf)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frame_roundtrip() {
        let (mut a, mut b) = tokio::io::duplex(64 * 1024);
        let req = Request::Download { target: "abc".into(), output: None, force: true };
        write_frame(&mut a, &req).await.unwrap();
        let got: Request = read_frame(&mut b).await.unwrap();
        assert!(matches!(got, Request::Download { force: true, .. }));
    }

    #[tokio::test]
    async fn oversized_frame_is_rejected_without_allocation() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_u32(MAX_FRAME_LEN + 1).await.unwrap();
        let res: Result<Request> = read_frame(&mut b).await;
        assert!(res.is_err());
    }
}
