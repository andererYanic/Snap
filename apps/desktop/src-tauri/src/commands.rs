//! Typisierte Befehle für die Oberfläche. Jeder Befehl baut genau eine Daemon-Anfrage; es gibt
//! bewusst keinen Befehl, der beliebige Anfragen durchreicht (siehe `bridge.rs`).

use crate::bridge::{is_risky_to_open, ui_path, Daemon, UiError, UiResult};
use crate::i18n::tr;
use serde_json::Value;
use space_core::drop::DropRequest;
use space_core::fileops::jobs::FileOp;
use space_core::fileops::ops::Conflict;
use space_core::ipc::Request;
use std::path::PathBuf;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

/// Nativer Bestätigungsdialog (außerhalb der Web-Ansicht). `true` = bestätigt.
async fn confirm(app: &AppHandle, title: String, text: String, ok: String) -> bool {
    let app = app.clone();
    let cancel = tr("Abbrechen", &[]);
    tokio::task::spawn_blocking(move || {
        app.dialog()
            .message(text)
            .title(title)
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(ok, cancel))
            .blocking_show()
    })
    .await
    .unwrap_or(false)
}

/// Frage mit zwei eigenen Knöpfen (`yes` ist vorausgewählt); `true` = `yes`.
async fn choose(app: &AppHandle, title: String, text: String, yes: String, no: String) -> bool {
    let app = app.clone();
    tokio::task::spawn_blocking(move || {
        app.dialog()
            .message(text)
            .title(title)
            .kind(MessageDialogKind::Info)
            .buttons(MessageDialogButtons::OkCancelCustom(yes, no))
            .blocking_show()
    })
    .await
    .unwrap_or(false)
}

/// Vollzugriff fragen (Entscheidung 2026-12-04: vorausgewählt, abwählbar) – im nativen Dialog,
/// damit eine manipulierte Web-Ansicht ihn nicht selbst vergeben kann.
async fn ask_full_access(app: &AppHandle, name: &str) -> bool {
    let text = tr(
        "Darf „{name}“ alle Dateien dieses Geräts lesen, bearbeiten und löschen? Gelöschtes landet im Papierkorb; Snaps eigene Daten und der Tresor bleiben geschützt. Unter „Geräte“ jederzeit änderbar.",
        &[("name", &short_text(name, 64))],
    );
    choose(app, tr("Vollzugriff geben?", &[]), text, tr("Vollzugriff", &[]), tr("Nur lesen", &[])).await
}

fn cancelled() -> UiError {
    UiError::new("Cancelled", "Abgebrochen.")
}

fn paths(list: Vec<String>) -> UiResult<Vec<std::path::PathBuf>> {
    if list.is_empty() || list.len() > 10_000 {
        return Err(UiError::new("InvalidInput", "Ungültige Auswahl."));
    }
    list.iter().map(|p| ui_path(p)).collect()
}

/// Kurze Liste der betroffenen Namen für Dialoge (Namen als reiner Text, gekürzt).
fn summary(list: &[std::path::PathBuf]) -> String {
    let mut s: Vec<String> = list
        .iter()
        .take(5)
        .map(|p| {
            let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let n: String = n.chars().filter(|c| !c.is_control()).take(80).collect();
            format!("• {n}")
        })
        .collect();
    if list.len() > 5 {
        s.push(tr("… und {n} weitere", &[("n", &(list.len() - 5).to_string())]));
    }
    s.join("\n")
}

// ---------------------------------------------------------------- Lesen

#[tauri::command]
pub async fn info(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::Info).await
}

#[tauri::command]
pub async fn list_dir(d: State<'_, Daemon>, path: String, show_hidden: bool, offset: u32) -> UiResult<Value> {
    d.request(Request::ListDir { path: ui_path(&path)?, show_hidden, offset, limit: 1000, after: None }).await
}

/// Volltextsuche im Inhalt von Dokumenten (lokaler Index).
#[tauri::command]
pub async fn content_search(d: State<'_, Daemon>, query: String) -> UiResult<Value> {
    if query.len() > 200 {
        return Err(UiError::new("InvalidInput", "Suchbegriff zu lang."));
    }
    d.request(Request::ContentSearch { query, limit: 100 }).await
}

#[tauri::command]
pub async fn search(d: State<'_, Daemon>, query: String, include_hidden: bool) -> UiResult<Value> {
    if query.len() > 200 {
        return Err(UiError::new("InvalidInput", "Suchbegriff zu lang."));
    }
    let filter = space_core::index::SearchFilter { include_hidden, ..Default::default() };
    d.request(Request::Search { query, filter, limit: 500 }).await
}

#[tauri::command]
pub async fn metadata(d: State<'_, Daemon>, path: String) -> UiResult<Value> {
    d.request(Request::Metadata { path: ui_path(&path)? }).await
}

#[tauri::command]
pub async fn index_roots(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::IndexRoots).await
}

#[tauri::command]
pub async fn trash_list(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::TrashList).await
}

#[tauri::command]
pub async fn stream_url(d: State<'_, Daemon>, path: String) -> UiResult<Value> {
    d.request(Request::StreamUrl { target: ui_path(&path)?.to_string_lossy().into_owned() }).await
}

#[tauri::command]
pub async fn timeline(d: State<'_, Daemon>, path: Option<String>, before: Option<String>) -> UiResult<Value> {
    let path = path.map(|p| ui_path(&p)).transpose()?;
    d.request(Request::Timeline { path, before, limit: 300 }).await
}

#[tauri::command]
pub async fn timeline_months(d: State<'_, Daemon>, path: Option<String>) -> UiResult<Value> {
    let path = path.map(|p| ui_path(&p)).transpose()?;
    d.request(Request::TimelineMonths { path }).await
}

// ---------------------------------------------------------------- Ändern (rückgängig machbar)

async fn file_op(d: &Daemon, op: FileOp) -> UiResult<Value> {
    d.request(Request::FileOp { op, wait: false }).await
}

#[tauri::command]
pub async fn copy_items(d: State<'_, Daemon>, sources: Vec<String>, dest: String) -> UiResult<Value> {
    file_op(&d, FileOp::Copy { sources: paths(sources)?, dest: ui_path(&dest)?, conflict: Conflict::KeepBoth }).await
}

#[tauri::command]
pub async fn move_items(d: State<'_, Daemon>, sources: Vec<String>, dest: String) -> UiResult<Value> {
    file_op(&d, FileOp::Move { sources: paths(sources)?, dest: ui_path(&dest)?, conflict: Conflict::KeepBoth }).await
}

#[tauri::command]
pub async fn rename(d: State<'_, Daemon>, path: String, new_name: String) -> UiResult<Value> {
    file_op(&d, FileOp::Rename { path: ui_path(&path)?, new_name }).await
}

#[tauri::command]
pub async fn mkdir(d: State<'_, Daemon>, parent: String, name: String) -> UiResult<Value> {
    file_op(&d, FileOp::Mkdir { parent: ui_path(&parent)?, name }).await
}

#[tauri::command]
pub async fn create_file(d: State<'_, Daemon>, parent: String, name: String) -> UiResult<Value> {
    file_op(&d, FileOp::CreateFile { parent: ui_path(&parent)?, name }).await
}

/// Leeres Office-Dokument anlegen (kind: "docx" | "xlsx" | "pptx").
#[tauri::command]
pub async fn new_office(d: State<'_, Daemon>, parent: String, name: String, kind: String) -> UiResult<Value> {
    use space_core::fileops::office::OfficeKind;
    let kind = match kind.as_str() {
        "docx" => OfficeKind::Docx,
        "xlsx" => OfficeKind::Xlsx,
        "pptx" => OfficeKind::Pptx,
        _ => return Err(UiError::new("InvalidInput", "Unbekanntes Format.")),
    };
    file_op(&d, FileOp::CreateOffice { parent: ui_path(&parent)?, name, kind }).await
}

/// Verknüpfung (symbolischer Link) anlegen – nur lokal.
#[tauri::command]
pub async fn create_symlink(d: State<'_, Daemon>, parent: String, name: String, target: String) -> UiResult<Value> {
    file_op(&d, FileOp::CreateSymlink { parent: ui_path(&parent)?, name, target: ui_path(&target)? }).await
}

/// Lokale Dateien über den nativen Dialog wählen und auf die Freigabe eines gekoppelten Geräts
/// hochladen (das Zielgerät zieht den Inhalt – geprüfte Upload-Schnittstelle, kein neuer Datenweg).
#[tauri::command]
pub async fn upload_to_device(
    app: AppHandle,
    d: State<'_, Daemon>,
    device: String,
    share: String,
    dest_dir: String,
) -> UiResult<Value> {
    let app2 = app.clone();
    let picked = tokio::task::spawn_blocking(move || {
        app2.dialog().file().set_title(tr("Auf Gerät senden", &[])).blocking_pick_files()
    })
    .await
    .unwrap_or(None);
    let Some(files) = picked else { return Err(cancelled()) };
    let list: Vec<std::path::PathBuf> = files.into_iter().filter_map(|f| f.into_path().ok()).collect();
    if list.is_empty() {
        return Err(cancelled());
    }
    let mut paths: Vec<String> = Vec::new();
    for path in list {
        d.request(Request::Upload {
            device: device.clone(),
            share: share.clone(),
            dest_dir: dest_dir.clone(),
            path: path.clone(),
        })
        .await?;
        paths.push(path.to_string_lossy().into_owned());
    }
    // Die Pfade kommen zurück, damit die Oberfläche beim „Verschieben“ das lokale Original erst
    // nach bestätigtem Upload (Status „done“) in den Papierkorb legen kann.
    Ok(serde_json::json!({ "queued": paths.len(), "paths": paths }))
}

/// Laufende/abgeschlossene Uploads (für „Verschieben“: lokale Datei erst nach „done“ löschen).
#[tauri::command]
pub async fn upload_list(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::UploadList).await
}

/// In den Papierkorb – wiederherstellbar, daher ohne Rückfrage (wie in gängigen Dateimanagern).
#[tauri::command]
pub async fn trash(d: State<'_, Daemon>, items: Vec<String>) -> UiResult<Value> {
    file_op(&d, FileOp::Trash { paths: paths(items)? }).await
}

#[tauri::command]
pub async fn undo(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::Undo).await
}

#[tauri::command]
pub async fn trash_restore(d: State<'_, Daemon>, id: String) -> UiResult<Value> {
    d.request(Request::TrashRestore { id, keep_both: true }).await
}

// ---------------------------------------------------------------- Endgültig (native Bestätigung)

#[tauri::command]
pub async fn delete_permanently(app: AppHandle, d: State<'_, Daemon>, items: Vec<String>) -> UiResult<Value> {
    let list = paths(items)?;
    let question = if list.len() == 1 {
        tr("Dieses Element endgültig löschen? Das kann nicht rückgängig gemacht werden.", &[])
    } else {
        tr(
            "Diese {n} Elemente endgültig löschen? Das kann nicht rückgängig gemacht werden.",
            &[("n", &list.len().to_string())],
        )
    };
    let text = format!("{question}\n\n{}", summary(&list));
    if !confirm(&app, tr("Endgültig löschen", &[]), text, tr("Endgültig löschen", &[])).await {
        return Err(cancelled());
    }
    file_op(&d, FileOp::Delete { paths: list }).await
}

#[tauri::command]
pub async fn trash_empty(app: AppHandle, d: State<'_, Daemon>) -> UiResult<Value> {
    let text = tr("Alle Elemente im Papierkorb endgültig löschen?", &[]);
    if !confirm(&app, tr("Papierkorb leeren", &[]), text, tr("Leeren", &[])).await {
        return Err(cancelled());
    }
    d.request(Request::TrashEmpty).await
}

/// Öffnet eine Datei mit dem Standardprogramm. Ausführbare/riskante Dateien nur nach Rückfrage.
#[tauri::command]
pub async fn open_path(app: AppHandle, path: String) -> UiResult<()> {
    use std::os::unix::fs::PermissionsExt;
    let p = ui_path(&path)?;
    let meta = std::fs::metadata(&p).map_err(|e| UiError::new("NotFound", e.to_string()))?;
    if !meta.is_file() {
        return Err(UiError::new("InvalidInput", "Nur Dateien lassen sich öffnen."));
    }
    if is_risky_to_open(&p, meta.permissions().mode()) {
        let name = summary(std::slice::from_ref(&p)).trim_start_matches("• ").to_string();
        let text = tr(
            "„{name}“ kann Programme ausführen. Nur öffnen, wenn die Datei aus einer vertrauenswürdigen Quelle stammt.",
            &[("name", &name)],
        );
        if !confirm(&app, tr("Datei öffnen?", &[]), text, tr("Trotzdem öffnen", &[])).await {
            return Err(cancelled());
        }
    }
    // Kein Shell-Aufruf: Pfad als einzelnes Argument.
    std::process::Command::new("xdg-open")
        .arg(&p)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| UiError::new("Internal", format!("Öffnen nicht möglich: {e}")))?;
    Ok(())
}

/// Startet den Dienst, falls er nicht läuft (systemd-Benutzerdienst, sonst `space-daemon start`).
///
/// In Flatpak startet der Dienst über das Flatpak-Portal (`flatpak-spawn` ohne `--host`) in einer
/// eigenen Instanz der App mit denselben Rechten: So läuft er weiter, wenn das Fenster geschlossen
/// wird (ein Kindprozess im Fenster-Sandkasten endet mit ihm). Kein Zugriff auf das Hostsystem.
#[tauri::command]
pub async fn start_daemon(d: State<'_, Daemon>) -> UiResult<()> {
    if d.connect().await.is_ok() {
        return Ok(());
    }
    let started = if std::env::var_os("FLATPAK_ID").is_some() {
        spawn_flatpak_daemon()
    } else {
        std::process::Command::new("systemctl")
            .args(["--user", "start", "snap.service"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    if !started {
        // Neben der App installiert oder im PATH.
        let bin = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|d| d.join("space-daemon")))
            .filter(|p| p.is_file())
            .unwrap_or_else(|| "space-daemon".into());
        std::process::Command::new(bin)
            .arg("start")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| UiError::new("DaemonDown", format!("Snap-Dienst nicht startbar: {e}")))?;
    }
    for _ in 0..50 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        if d.connect().await.is_ok() {
            return Ok(());
        }
    }
    Err(UiError::new("DaemonDown", "Der Snap-Dienst startet nicht. Details: space-daemon start im Terminal."))
}

// ---------------------------------------------------------------- Autostart des Dienstes

/// Ordner für Autostart-Einträge (XDG). In Flatpak der echte Host-Ordner (`$HOME/.config`), weil
/// die Anmeldung des Nutzers dort liest – `--filesystem=host` macht ihn beschreibbar.
fn autostart_dir() -> UiResult<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).ok_or_else(|| UiError::new("Internal", "Kein HOME."))?;
    let base = if std::env::var_os("FLATPAK_ID").is_some() {
        home.join(".config")
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"))
    };
    Ok(base.join("autostart"))
}

fn autostart_file() -> UiResult<PathBuf> {
    Ok(autostart_dir()?.join("snap-daemon.desktop"))
}

/// Befehl, der den Dienst bei der Anmeldung startet: in Flatpak eine eigene Instanz über den
/// Host-`flatpak`-Befehl, sonst der mitgelieferte `space-daemon` (oder aus dem PATH).
fn autostart_exec() -> String {
    if let Ok(id) = std::env::var("FLATPAK_ID") {
        format!("flatpak run --command=space-daemon {id} start")
    } else {
        let bin = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|d| d.join("space-daemon")))
            .filter(|p| p.is_file())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "space-daemon".into());
        format!("{bin} start")
    }
}

fn autostart_entry(exec: &str) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Snap-Dienst\n\
         Comment=Startet den Snap-Hintergrunddienst bei der Anmeldung\n\
         Exec={exec}\n\
         Icon=de.snap.desktop\n\
         Terminal=false\n\
         NoDisplay=true\n\
         X-GNOME-Autostart-enabled=true\n",
    )
}

/// Startet der Dienst bei der Anmeldung? (Autostart-Eintrag vorhanden)
#[tauri::command]
pub async fn autostart_state() -> UiResult<Value> {
    Ok(serde_json::json!({ "enabled": autostart_file()?.is_file() }))
}

/// Autostart des Dienstes bei der Anmeldung ein- oder ausschalten (XDG-Autostart-Eintrag).
#[tauri::command]
pub async fn set_autostart(enabled: bool) -> UiResult<Value> {
    let file = autostart_file()?;
    if enabled {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| UiError::new("Internal", format!("Autostart-Ordner: {e}")))?;
        }
        std::fs::write(&file, autostart_entry(&autostart_exec()))
            .map_err(|e| UiError::new("Internal", format!("Autostart nicht einrichtbar: {e}")))?;
    } else if file.exists() {
        std::fs::remove_file(&file)
            .map_err(|e| UiError::new("Internal", format!("Autostart nicht entfernbar: {e}")))?;
    }
    Ok(serde_json::json!({ "enabled": enabled }))
}

/// Markerdatei, die festhält, dass der Autostart-Standard einmal angewandt wurde.
fn autostart_default_marker() -> UiResult<PathBuf> {
    Ok(invoice_dir()?.join("autostart-default-done"))
}

/// Richtet den Autostart beim allerersten Start standardmäßig ein (Nutzerwunsch: der Dienst soll
/// ohne Zutun bei der Anmeldung laufen). Wird genau einmal angewandt – danach steuert der Nutzer
/// den Schalter selbst, eine spätere Abwahl bleibt also bestehen. Fehler werden bewusst
/// geschluckt: der App-Start darf daran nicht scheitern.
pub fn ensure_autostart_default() {
    let marker = match autostart_default_marker() {
        Ok(m) => m,
        Err(_) => return,
    };
    if marker.exists() {
        return;
    }
    if let Ok(file) = autostart_file() {
        if !file.is_file() {
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&file, autostart_entry(&autostart_exec()));
        }
    }
    if let Some(dir) = marker.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&marker, b"1");
}

// ---------------------------------------------------------------- Rechnungen (lokal gespeichert)

fn invoice_dir() -> UiResult<PathBuf> {
    directories::BaseDirs::new()
        .map(|b| b.config_dir().join("snap"))
        .ok_or_else(|| UiError::new("Internal", "Kein Konfigurationsordner."))
}

/// Datei eines lokalen Schlüssels (`<Konfig>/snap/<prefix>_<key>.json`); Schlüssel nur `a-z_`.
fn local_file(prefix: &str, key: &str) -> UiResult<PathBuf> {
    if key.is_empty() || key.len() > 40 || !key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
        return Err(UiError::new("InvalidInput", "Ungültiger Schlüssel."));
    }
    Ok(invoice_dir()?.join(format!("{prefix}_{key}.json")))
}

fn invoice_file(key: &str) -> UiResult<PathBuf> {
    local_file("rechnung", key)
}

fn read_local(file: &std::path::Path) -> UiResult<Value> {
    match std::fs::read_to_string(file) {
        Ok(s) => serde_json::from_str(&s).map_err(|e| UiError::new("Internal", format!("Unlesbar: {e}"))),
        Err(_) => Ok(Value::Null),
    }
}

fn write_local(file: &std::path::Path, value: &Value) -> UiResult<()> {
    let data = serde_json::to_string(value).map_err(|e| UiError::new("Internal", e.to_string()))?;
    if data.len() > 1_000_000 {
        return Err(UiError::new("InvalidInput", "Zu groß."));
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| UiError::new("Internal", e.to_string()))?;
    }
    // Erst in eine Nachbardatei schreiben, dann umbenennen: nie eine halb geschriebene Datei.
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, data)
        .and_then(|_| std::fs::rename(&tmp, file))
        .map_err(|e| UiError::new("Internal", format!("Speichern nicht möglich: {e}")))
}

/// Lokale Oberflächen-Daten lesen (Favoriten, zuletzt verwendet …); fehlt die Datei: null.
/// Bewusst nicht im Browser-Speicher der App – der bleibt unter WebKitGTK nicht zuverlässig.
#[tauri::command]
pub async fn ui_get(key: String) -> UiResult<Value> {
    read_local(&local_file("ui", &key)?)
}

/// Lokale Oberflächen-Daten speichern (nur auf diesem Gerät, nie abgeglichen).
#[tauri::command]
pub async fn ui_set(key: String, value: Value) -> UiResult<()> {
    write_local(&local_file("ui", &key)?, &value)
}

/// Gespeicherte Rechnungsdaten (Stammdaten bzw. Entwurf) lesen; fehlt die Datei: null.
#[tauri::command]
pub async fn invoice_get(key: String) -> UiResult<Value> {
    let file = invoice_file(&key)?;
    match std::fs::read_to_string(&file) {
        Ok(s) => serde_json::from_str(&s).map_err(|e| UiError::new("Internal", format!("Unlesbar: {e}"))),
        Err(_) => Ok(Value::Null),
    }
}

/// Rechnungsdaten lokal speichern – nur auf diesem Gerät, nicht über den Dienst.
#[tauri::command]
pub async fn invoice_set(key: String, value: Value) -> UiResult<()> {
    let file = invoice_file(&key)?;
    let data = serde_json::to_string(&value).map_err(|e| UiError::new("Internal", e.to_string()))?;
    if data.len() > 1_000_000 {
        return Err(UiError::new("InvalidInput", "Zu groß."));
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| UiError::new("Internal", e.to_string()))?;
    }
    std::fs::write(&file, data).map_err(|e| UiError::new("Internal", format!("Speichern nicht möglich: {e}")))?;
    Ok(())
}

/// Fertiges PDF (`bytes`) über einen Speichern-Dialog ablegen. Erzeugt wird es in der Oberfläche
/// mit pdf-lib – unabhängig vom Druck des Webviews (der unter WebKitGTK oft fehlt).
#[tauri::command]
pub async fn save_pdf(app: AppHandle, bytes: Vec<u8>, name: String) -> UiResult<Value> {
    if bytes.len() < 5 || &bytes[..5] != b"%PDF-" || bytes.len() > 32 * 1024 * 1024 {
        return Err(UiError::new("InvalidInput", "Kein gültiges PDF."));
    }
    let clean: String =
        name.rsplit(['/', '\\']).next().unwrap_or("").chars().filter(|c| !c.is_control()).take(120).collect();
    let stem = if clean.trim().is_empty() { "Rechnung".to_string() } else { clean.trim().to_string() };
    let fname = if stem.to_ascii_lowercase().ends_with(".pdf") { stem } else { format!("{stem}.pdf") };
    let app2 = app.clone();
    let picked = tokio::task::spawn_blocking(move || {
        app2.dialog().file().add_filter("PDF", &["pdf"]).set_file_name(&fname).blocking_save_file()
    })
    .await
    .map_err(|e| UiError::new("Internal", e.to_string()))?;
    let Some(picked) = picked else { return Err(cancelled()) };
    let path = picked.into_path().map_err(|_| UiError::new("InvalidInput", "Ungültiger Pfad."))?;
    std::fs::write(&path, &bytes).map_err(|e| UiError::new("Internal", format!("Speichern nicht möglich: {e}")))?;
    Ok(serde_json::json!({ "saved": true }))
}

/// Startet `space-daemon start` als eigene Flatpak-Instanz. Die Anzeige-Variablen werden
/// mitgegeben, weil die neue Instanz die Umgebung des Portals erbt (für den Abgleich der
/// Zwischenablage). Ohne `--watch-bus`: der Dienst überlebt das Fenster.
fn spawn_flatpak_daemon() -> bool {
    let mut cmd = std::process::Command::new("flatpak-spawn");
    for var in ["WAYLAND_DISPLAY", "DISPLAY", "XDG_SESSION_TYPE", "XDG_CURRENT_DESKTOP", "LANG"] {
        if let Ok(v) = std::env::var(var) {
            // Nur einfache Werte weitergeben (kein Zeilenumbruch, begrenzte Länge).
            if v.len() <= 256 && !v.contains(['\n', '\0']) {
                cmd.arg(format!("--env={var}={v}"));
            }
        }
    }
    cmd.args(["/app/bin/space-daemon", "start"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
}

/// Orte für die Seitenleiste: persönlicher Ordner und Standardordner (nur vorhandene).
#[tauri::command]
pub async fn places() -> UiResult<Value> {
    let mut out = Vec::new();
    if let Some(u) = directories::UserDirs::new() {
        out.push(serde_json::json!({ "kind": "home", "name": "Persönlicher Ordner", "path": u.home_dir() }));
        let dirs = [
            ("desktop", "Schreibtisch", u.desktop_dir()),
            ("documents", "Dokumente", u.document_dir()),
            ("downloads", "Downloads", u.download_dir()),
            ("pictures", "Bilder", u.picture_dir()),
            ("music", "Musik", u.audio_dir()),
            ("videos", "Videos", u.video_dir()),
        ];
        for (kind, name, dir) in dirs {
            if let Some(d) = dir.filter(|d| d.is_dir() && Some(*d) != Some(u.home_dir())) {
                out.push(serde_json::json!({ "kind": kind, "name": name, "path": d }));
            }
        }
    }
    Ok(Value::Array(out))
}

// ================================================================ 3b: Geräte, Sicherungen, Einstellungen

fn short_text(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect()
}

#[tauri::command]
pub async fn devices(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::PairList).await
}

/// Audit-Log (Operationen fremder Geräte, neueste zuerst).
#[tauri::command]
pub async fn audit(d: State<'_, Daemon>, limit: u32) -> UiResult<Value> {
    d.request(Request::Audit { limit }).await
}

#[tauri::command]
pub async fn peers(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::Peers).await
}

/// Erzeugt einen Einladungscode (zeitlich begrenzt, einmalig) für ein neues Gerät.
#[tauri::command]
pub async fn pair_invite(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::PairInvite).await
}

/// Wartet, bis die Einladung angenommen wurde oder abläuft.
#[tauri::command]
pub async fn pair_invite_wait(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::PairInviteWait).await
}

/// Mit dem Code eines anderen Geräts koppeln. Der Nutzer hat den Code selbst eingegeben; die
/// Kopplung gibt dem anderen Gerät noch keine Rechte (die werden einzeln gewährt).
#[tauri::command]
pub async fn pair_join(app: AppHandle, d: State<'_, Daemon>, code: String) -> UiResult<Value> {
    if code.len() > 4096 {
        return Err(UiError::new("InvalidInput", "Code zu lang."));
    }
    let res = d.request(Request::PairJoin { code: code.trim().to_string(), full_access: false }).await?;
    // Erst nach erfolgreicher Kopplung fragen (Name des anderen Geräts ist dann bekannt)
    if let Some(node) = res.pointer("/device/node_id").and_then(|v| v.as_str()) {
        let name = res.pointer("/device/name").and_then(|v| v.as_str()).unwrap_or("Gerät").to_string();
        if ask_full_access(&app, &name).await {
            d.request(Request::PairFullAccess { device: node.to_string(), enable: true }).await?;
        }
    }
    Ok(res)
}

/// Vollzugriff eines gekoppelten Geräts ein- oder ausschalten (Einschalten nur nach Rückfrage
/// im nativen Dialog).
#[tauri::command]
pub async fn pair_full_access(
    app: AppHandle,
    d: State<'_, Daemon>,
    device: String,
    name: String,
    enable: bool,
) -> UiResult<Value> {
    if device.len() > 128 {
        return Err(UiError::new("InvalidInput", "Ungültiges Gerät."));
    }
    if enable && !ask_full_access(&app, &name).await {
        return Err(cancelled());
    }
    d.request(Request::PairFullAccess { device, enable }).await
}

#[tauri::command]
pub async fn pair_remove(app: AppHandle, d: State<'_, Daemon>, device: String, name: String) -> UiResult<Value> {
    let text = tr(
        "„{name}“ entkoppeln? Beide Geräte sehen danach die Dateien des anderen nicht mehr; Offline-Kopien und Vorschaubilder werden gelöscht. Heruntergeladene Dateien bleiben.",
        &[("name", &short_text(&name, 80))],
    );
    if !confirm(&app, tr("Gerät entkoppeln", &[]), text, tr("Entkoppeln", &[])).await {
        return Err(cancelled());
    }
    d.request(Request::PairRemove { device }).await
}

/// Ein Recht gewähren – sicherheitsrelevant, daher immer mit nativer Bestätigung.
#[tauri::command]
pub async fn pair_grant(
    app: AppHandle,
    d: State<'_, Daemon>,
    device: String,
    name: String,
    capability: String,
    folder: Option<String>,
) -> UiResult<Value> {
    let folder = folder.map(|f| ui_path(&f)).transpose()?;
    let vars = [("name", short_text(&name, 80)), ("right", short_text(&capability, 40))];
    let mut vars: Vec<(&str, &str)> = vars.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let folder_text = folder.as_ref().map(|f| short_text(&f.to_string_lossy(), 120));
    let question = match &folder_text {
        Some(f) => {
            vars.push(("folder", f));
            tr("„{name}“ das Recht „{right}“ für {folder} geben?", &vars)
        }
        None => tr("„{name}“ das Recht „{right}“ geben?", &vars),
    };
    let text = format!("{question}\n\n{}", tr("Gib Rechte nur Geräten, die dir gehören.", &[]));
    if !confirm(&app, tr("Recht gewähren", &[]), text, tr("Gewähren", &[])).await {
        return Err(cancelled());
    }
    d.request(Request::PairGrant { device, capability, folder }).await
}

/// Ein Recht entziehen (schränkt nur ein – ohne Rückfrage).
#[tauri::command]
pub async fn pair_revoke(
    d: State<'_, Daemon>,
    device: String,
    capability: String,
    folder: Option<String>,
) -> UiResult<Value> {
    let folder = folder.map(|f| ui_path(&f)).transpose()?;
    d.request(Request::PairRevoke { device, capability, folder }).await
}

/// Ausstehende Fernoperationen anderer Geräte.
#[tauri::command]
pub async fn ops_pending(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::OpsPending).await
}

#[tauri::command]
pub async fn ops_approve(app: AppHandle, d: State<'_, Daemon>, id: i64, summary: String) -> UiResult<Value> {
    let text = format!("{}\n\n{}", tr("Diese Änderung eines anderen Geräts zulassen?", &[]), short_text(&summary, 300));
    if !confirm(&app, tr("Fernzugriff zulassen", &[]), text, tr("Zulassen", &[])).await {
        return Err(cancelled());
    }
    d.request(Request::OpsApprove { id }).await
}

#[tauri::command]
pub async fn ops_reject(d: State<'_, Daemon>, id: i64) -> UiResult<Value> {
    d.request(Request::OpsReject { id }).await
}

#[tauri::command]
pub async fn backups(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::BackupList).await
}

/// Neue Sicherung. Ziel: Ordner (z. B. externe Platte) oder `r2`.
#[tauri::command]
pub async fn backup_create(
    d: State<'_, Daemon>,
    target: Option<String>,
    sources: Vec<String>,
    password: String,
) -> UiResult<Value> {
    let target = match target {
        Some(p) => space_core::backup::repo::BackupTarget::Dir { path: ui_path(&p)? },
        None => space_core::backup::repo::BackupTarget::S3,
    };
    d.request(Request::BackupCreate { target, sources: paths(sources)?, password }).await
}

#[tauri::command]
pub async fn backup_run(d: State<'_, Daemon>, id: String) -> UiResult<Value> {
    d.request(Request::BackupRun { id }).await
}

#[tauri::command]
pub async fn backup_snapshots(d: State<'_, Daemon>, id: String) -> UiResult<Value> {
    d.request(Request::BackupSnapshots { id }).await
}

#[tauri::command]
pub async fn backup_browse(d: State<'_, Daemon>, id: String, snapshot: String, path: String) -> UiResult<Value> {
    d.request(Request::BackupBrowse { id, snapshot, path: ui_path(&path)? }).await
}

/// Wiederherstellen schreibt nur neue Dateien (nie überschreiben) – ohne Rückfrage.
#[tauri::command]
pub async fn backup_restore(
    d: State<'_, Daemon>,
    id: String,
    snapshot: String,
    path: String,
    dest: String,
) -> UiResult<Value> {
    d.request(Request::BackupRestore { id, snapshot, path: ui_path(&path)?, dest: ui_path(&dest)? }).await
}

/// Frühere Fassungen einer Datei aus allen Sicherungen (neueste zuerst).
#[tauri::command]
pub async fn backup_file_versions(d: State<'_, Daemon>, path: String) -> UiResult<Value> {
    d.request(Request::BackupFileVersions { path: ui_path(&path)? }).await
}

#[tauri::command]
pub async fn backup_remove(app: AppHandle, d: State<'_, Daemon>, id: String) -> UiResult<Value> {
    let text = tr("Diese Sicherung aus Snap entfernen? Die gesicherten Daten am Ziel bleiben erhalten und lassen sich mit Passwort oder Wiederherstellungsschlüssel wieder verbinden.", &[]);
    if !confirm(&app, tr("Sicherung entfernen", &[]), text, tr("Entfernen", &[])).await {
        return Err(cancelled());
    }
    d.request(Request::BackupRemove { id }).await
}

#[tauri::command]
pub async fn settings(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::Settings).await
}

/// Grenze ändern (`None` = Standard). Der Daemon prüft Bereich und Einheit.
#[tauri::command]
pub async fn setting_set(d: State<'_, Daemon>, key: String, value: Option<i64>) -> UiResult<Value> {
    if key.len() > 64 {
        return Err(UiError::new("InvalidInput", "Ungültige Einstellung."));
    }
    d.request(Request::SettingSet { key, value }).await
}

/// Sprache der nativen Dialoge (gleiche Wahl wie die Oberfläche). Unbekannte Kürzel → Deutsch.
#[tauri::command]
pub fn set_language(code: String) {
    crate::i18n::set(&code);
}

// ---------------------------------------------------------------- Freigabelinks

#[tauri::command]
pub async fn links(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::LinkList).await
}

/// Freigabelinks einrichten. Das Geheimnis geht nur an den Dienst und kommt nie zurück.
#[tauri::command]
pub async fn link_setup(
    d: State<'_, Daemon>,
    base_url: String,
    endpoint: String,
    bucket: String,
    access_key_id: String,
    secret_access_key: String,
) -> UiResult<Value> {
    if [&base_url, &endpoint, &bucket, &access_key_id, &secret_access_key].iter().any(|s| s.len() > 512) {
        return Err(UiError::new("InvalidInput", "Eingabe zu lang."));
    }
    let s3 = space_core::links::s3::S3Config {
        endpoint: endpoint.trim().to_string(),
        bucket: bucket.trim().to_string(),
        region: "auto".into(),
        access_key_id: access_key_id.trim().to_string(),
        secret_access_key,
    };
    d.request(Request::LinkSetup(space_core::links::LinkSettings { base_url: base_url.trim().to_string(), s3 })).await
}

/// Link für eine Datei erstellen. Die Datei wird verschlüsselt hochgeladen – daher bestätigt
/// der Nutzer im nativen Dialog (eine manipulierte Web-Ansicht kann so nichts unbemerkt teilen).
#[tauri::command]
pub async fn link_create(
    app: AppHandle,
    d: State<'_, Daemon>,
    path: String,
    days: Option<u32>,
    max_downloads: Option<u32>,
    password: Option<String>,
) -> UiResult<Value> {
    let p = ui_path(&path)?;
    if password.as_ref().is_some_and(|pw| pw.len() > 256) {
        return Err(UiError::new("InvalidInput", "Passwort zu lang."));
    }
    let name = summary(std::slice::from_ref(&p)).trim_start_matches("• ").to_string();
    // Ziel aus dem Dienst (nicht aus der Web-Ansicht) anzeigen: eine manipulierte Einrichtung
    // fiele hier auf.
    let target = d
        .request(Request::LinkList)
        .await
        .ok()
        .and_then(|v| v.get("base_url").and_then(|u| u.as_str()).map(|u| short_text(u, 120)))
        .unwrap_or_default();
    let text = tr(
        "„{name}“ verschlüsselt hochladen und einen Link erstellen? Wer den Link hat, kann die Datei herunterladen.\n\nZiel: {target}",
        &[("name", &name), ("target", &target)],
    );
    if !confirm(&app, tr("Link erstellen", &[]), text, tr("Link erstellen", &[])).await {
        return Err(cancelled());
    }
    let password = password.filter(|pw| !pw.is_empty());
    d.request(Request::LinkCreate { path: p, days, max_downloads, password }).await
}

#[tauri::command]
pub async fn link_revoke(d: State<'_, Daemon>, id: String) -> UiResult<Value> {
    if id.is_empty() || id.len() > 128 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(UiError::new("InvalidInput", "Ungültige Link-ID."));
    }
    d.request(Request::LinkRevoke { id }).await
}

// ---------------------------------------------------------------- Speicheranalyse

#[tauri::command]
pub async fn space_usage(d: State<'_, Daemon>, path: String) -> UiResult<Value> {
    d.request(Request::SpaceUsage { path: ui_path(&path)?, limit: 50, category: None }).await
}

#[tauri::command]
pub async fn duplicates(d: State<'_, Daemon>, path: Option<String>) -> UiResult<Value> {
    let path = path.map(|p| ui_path(&p)).transpose()?;
    d.request(Request::Duplicates { path, min_size: Some(1024 * 1024), limit: 200 }).await
}

// ---------------------------------------------------------------- Schriftart

/// Höchstgröße einer eigenen Schriftdatei.
const MAX_FONT: u64 = 16 * 1024 * 1024;

fn font_dir() -> UiResult<std::path::PathBuf> {
    directories::ProjectDirs::from("de", "snap", "snap")
        .map(|d| d.data_dir().join("fonts"))
        .ok_or_else(|| UiError::new("Internal", "Kein Datenordner."))
}

/// Erkennt TrueType/OpenType an den ersten Bytes (keine weitere Auswertung hier – die
/// Schrift lädt die Web-Ansicht in ihrem eigenen Prozess).
pub fn is_font(head: &[u8]) -> bool {
    matches!(head.get(..4), Some([0, 1, 0, 0]) | Some(b"OTTO") | Some(b"true"))
}

/// Gespeicherte eigene Schriftart (Bytes) oder leer.
#[tauri::command]
pub async fn font_get() -> UiResult<tauri::ipc::Response> {
    let file = font_dir()?.join("eigene.font");
    let bytes = match std::fs::metadata(&file) {
        Ok(m) if m.is_file() && m.len() <= MAX_FONT => std::fs::read(&file).unwrap_or_default(),
        _ => Vec::new(),
    };
    Ok(tauri::ipc::Response::new(if is_font(&bytes) { bytes } else { Vec::new() }))
}

/// Schriftdatei im nativen Dialog wählen, prüfen und als eigene Schrift speichern.
/// Ergebnis: Dateiname (zur Anzeige) oder Abbruch.
#[tauri::command]
pub async fn font_pick(app: AppHandle) -> UiResult<String> {
    let app2 = app.clone();
    let picked = tokio::task::spawn_blocking(move || {
        app2.dialog().file().add_filter("Schriftart", &["ttf", "otf"]).blocking_pick_file()
    })
    .await
    .map_err(|e| UiError::new("Internal", e.to_string()))?;
    let Some(picked) = picked else { return Err(cancelled()) };
    let src = picked.into_path().map_err(|_| UiError::new("InvalidInput", "Ungültige Datei."))?;
    let meta = std::fs::metadata(&src).map_err(|e| UiError::new("NotFound", e.to_string()))?;
    if !meta.is_file() || meta.len() > MAX_FONT {
        return Err(UiError::new("InvalidInput", "Keine Schriftdatei (höchstens 16 MB)."));
    }
    let bytes = std::fs::read(&src).map_err(|e| UiError::new("Internal", e.to_string()))?;
    if !is_font(&bytes) {
        return Err(UiError::new("InvalidInput", "Keine TrueType- oder OpenType-Schrift."));
    }
    let dir = font_dir()?;
    std::fs::create_dir_all(&dir).map_err(|e| UiError::new("Internal", e.to_string()))?;
    let tmp = dir.join(".eigene.font.tmp");
    std::fs::write(&tmp, &bytes).and_then(|_| std::fs::rename(&tmp, dir.join("eigene.font"))).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        UiError::new("Internal", e.to_string())
    })?;
    let name = src
        .file_stem()
        .map(|n| n.to_string_lossy().chars().filter(|c| !c.is_control()).take(80).collect())
        .unwrap_or_default();
    let _ = std::fs::write(dir.join("eigene.name"), &name);
    Ok(name)
}

/// Name der eigenen Schrift (leer = Inconsolata).
#[tauri::command]
pub async fn font_name() -> UiResult<String> {
    let dir = font_dir()?;
    if !dir.join("eigene.font").is_file() {
        return Ok(String::new());
    }
    Ok(std::fs::read_to_string(dir.join("eigene.name")).unwrap_or_default().chars().take(80).collect())
}

/// Zurück zu Inconsolata.
#[tauri::command]
pub async fn font_reset() -> UiResult<()> {
    let dir = font_dir()?;
    let _ = std::fs::remove_file(dir.join("eigene.font"));
    let _ = std::fs::remove_file(dir.join("eigene.name"));
    Ok(())
}

#[cfg(test)]
mod font_tests {
    use super::is_font;

    #[test]
    fn erkennt_nur_schriftdateien() {
        assert!(is_font(&[0, 1, 0, 0, 9]));
        assert!(is_font(b"OTTO...."));
        assert!(is_font(b"true...."));
        assert!(!is_font(b"wOFF")); // Web-Schrift: nicht unterstützt
        assert!(!is_font(b"<svg"));
        assert!(!is_font(&[]));
        assert!(!is_font(&[0, 1]));
    }
}

// ---------------------------------------------------------------- Snap Drop

fn drop_id(s: &str) -> UiResult<()> {
    let hex = s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    let code =
        s.starts_with("snapdrop1-") && s.len() <= 1024 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if hex || code {
        Ok(())
    } else {
        Err(UiError::new("InvalidInput", "Ungültiges Gerät."))
    }
}

#[tauri::command]
pub async fn drop_status(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::Drop(DropRequest::DropStatus)).await
}

#[tauri::command]
pub async fn drop_set_visibility(d: State<'_, Daemon>, mode: String) -> UiResult<Value> {
    let mode = match mode.as_str() {
        "off" => space_core::drop::Mode::Off,
        "contacts" => space_core::drop::Mode::Contacts,
        "everyone" => space_core::drop::Mode::Everyone,
        _ => return Err(UiError::new("InvalidInput", "Ungültige Sichtbarkeit.")),
    };
    d.request(Request::Drop(DropRequest::DropSetVisibility { mode })).await
}

#[tauri::command]
pub async fn drop_browse(d: State<'_, Daemon>, on: bool) -> UiResult<Value> {
    d.request(Request::Drop(DropRequest::DropBrowse { on })).await
}

#[tauri::command]
pub async fn drop_nearby(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::Drop(DropRequest::DropNearby)).await
}

#[tauri::command]
pub async fn drop_add_code(d: State<'_, Daemon>, code: String) -> UiResult<Value> {
    let code = code.trim().to_string();
    drop_id(&code)?;
    d.request(Request::Drop(DropRequest::DropAddCode { code })).await
}

/// Dateien an ein Gerät in der Nähe senden. Der Empfänger stammt aus der Liste des Dienstes
/// (nicht aus der Web-Ansicht); der Nutzer bestätigt im nativen Dialog – eine manipulierte
/// Web-Ansicht kann so keine Dateien unbemerkt an fremde Geräte schicken.
#[tauri::command]
pub async fn drop_send(
    app: AppHandle,
    d: State<'_, Daemon>,
    peer: String,
    paths: Vec<String>,
    expire: Option<u32>,
) -> UiResult<Value> {
    drop_id(&peer)?;
    let list = self::paths(paths)?;
    if list.len() > 1000 {
        return Err(UiError::new("InvalidInput", "Höchstens 1000 Dateien."));
    }
    let name = if peer.starts_with("snapdrop1-") {
        tr("Gerät per Code", &[])
    } else {
        let nearby = d.request(Request::Drop(DropRequest::DropNearby)).await?;
        let hit = nearby
            .get("peers")
            .and_then(|p| p.as_array())
            .and_then(|a| a.iter().find(|p| p.get("id").and_then(|i| i.as_str()) == Some(peer.as_str())).cloned())
            .ok_or_else(|| UiError::new("NotFound", "Gerät ist nicht mehr in der Nähe."))?;
        let n = hit
            .get("contact")
            .and_then(|c| c.as_str())
            .or_else(|| hit.get("name").and_then(|c| c.as_str()))
            .unwrap_or("?");
        short_text(n, 64)
    };
    let text = tr("An „{name}“ senden?\n\n{files}", &[("name", &name), ("files", &summary(&list))]);
    if !confirm(&app, tr("In der Nähe senden", &[]), text, tr("Senden", &[])).await {
        return Err(cancelled());
    }
    d.request(Request::Drop(DropRequest::DropSend { peer, paths: list, text: None, expire })).await
}

/// An einen gespeicherten Kontakt senden, egal wo er ist – ebenfalls nur nach Bestätigung im
/// nativen Dialog.
#[tauri::command]
pub async fn drop_send_contact(
    app: AppHandle,
    d: State<'_, Daemon>,
    contact: String,
    paths: Vec<String>,
    expire: Option<u32>,
) -> UiResult<Value> {
    if !(contact.len() == 64 && contact.bytes().all(|b| b.is_ascii_hexdigit())) {
        return Err(UiError::new("InvalidInput", "Ungültiger Kontakt."));
    }
    let list = self::paths(paths)?;
    if list.len() > 1000 {
        return Err(UiError::new("InvalidInput", "Höchstens 1000 Dateien."));
    }
    let contacts = d.request(Request::Drop(DropRequest::DropContacts)).await?;
    let hit = contacts
        .get("contacts")
        .and_then(|p| p.as_array())
        .and_then(|a| a.iter().find(|c| c.get("key").and_then(|k| k.as_str()) == Some(contact.as_str())).cloned())
        .ok_or_else(|| UiError::new("NotFound", "Kein solcher Kontakt."))?;
    let name = short_text(hit.get("name").and_then(|n| n.as_str()).unwrap_or("?"), 64);
    let text = tr("An „{name}“ senden?\n\n{files}", &[("name", &name), ("files", &summary(&list))]);
    if !confirm(&app, tr("Von überall senden", &[]), text, tr("Senden", &[])).await {
        return Err(cancelled());
    }
    d.request(Request::Drop(DropRequest::DropSendContact { contact, paths: list, text: None, expire })).await
}

/// Zwischenablage an ein eigenes Gerät (Text kommt aus der Web-Ansicht; das Zielgerät muss das
/// Recht `clipboard.write` vergeben haben).
/// Kopplungsanfrage im nativen Dialog bestätigen (Prüfcode vergleichen) – nicht aus der
/// Web-Ansicht heraus, damit eine manipulierte Oberfläche nicht selbst bestätigen kann.
#[tauri::command]
pub async fn pair_confirm_prompt(app: AppHandle, d: State<'_, Daemon>, name: String, code: String) -> UiResult<Value> {
    let code: String = code.chars().filter(|c| c.is_ascii_digit() || *c == ' ').take(7).collect();
    let text = tr(
        "„{name}“ möchte sich koppeln.\n\nPrüfcode: {code}\n\nNur bestätigen, wenn auf dem anderen Gerät derselbe Code steht.",
        &[("name", &short_text(&name, 64)), ("code", &code)],
    );
    let accept = confirm(&app, tr("Gerät koppeln?", &[]), text, tr("Bestätigen", &[])).await;
    let full_access = accept && ask_full_access(&app, &name).await;
    d.request(Request::PairConfirm { accept, full_access }).await
}

/// Freigaben dieses Geräts (nur zum Anzeigen).
#[tauri::command]
pub async fn share_list(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::ShareList).await
}

/// „Alle Dateien“ für alle gekoppelten Geräte sichtbar machen – nur nach Bestätigung im nativen
/// Dialog (eine manipulierte Web-Ansicht kann das nicht selbst einschalten).
#[tauri::command]
pub async fn share_all(app: AppHandle, d: State<'_, Daemon>, enabled: bool) -> UiResult<Value> {
    if enabled {
        let text = tr(
            "Alle gekoppelten Geräte – auch künftig gekoppelte – sehen dann alle deine Dateien. Beim ersten Mal erfasst Snap alle Dateien einmal; das kann etwas dauern.",
            &[],
        );
        if !confirm(&app, tr("Alle Dateien sichtbar machen?", &[]), text, tr("Sichtbar machen", &[])).await {
            return Err(cancelled());
        }
    }
    d.request(Request::ShareAll { enabled }).await
}

/// Ordner im Katalog eines gekoppelten Geräts (Seitenleiste „Geräte“): Unterordner und Dateien.
/// `share = None`: Wurzel des Geräts (Freigaben und einzeln geteilte Dateien).
#[tauri::command]
pub async fn remote_dir(
    d: State<'_, Daemon>,
    device: String,
    share: Option<String>,
    dir: String,
    after: Option<String>,
) -> UiResult<Value> {
    if device.len() > 128 || dir.len() > 4096 || share.as_ref().is_some_and(|s| s.len() > 255) {
        return Err(UiError::new("InvalidInput", "Ungültige Angabe."));
    }
    d.request(Request::RemoteDir { device, share, dir, after, limit: 500 }).await
}

/// Datei eines gekoppelten Geräts öffnen: in den eigenen Cache laden (Prüfsumme prüft der Dienst)
/// und mit dem Standardprogramm öffnen – riskante Dateien nur nach Rückfrage.
#[tauri::command]
pub async fn remote_open(app: AppHandle, d: State<'_, Daemon>, hash: String, name: String) -> UiResult<Value> {
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(UiError::new("InvalidInput", "Ungültige Datei."));
    }
    // Nur der letzte Namensteil, nie Pfade oder versteckte Namen aus dem fremden Katalog
    let clean: String =
        name.rsplit(['/', '\\']).next().unwrap_or("").chars().filter(|c| !c.is_control()).take(200).collect();
    let clean = clean.trim().trim_start_matches('.').to_string();
    let clean = if clean.is_empty() { "Datei".to_string() } else { clean };
    let base = directories::BaseDirs::new()
        .map(|b| b.cache_dir().join("snap").join("remote"))
        .ok_or_else(|| UiError::new("Internal", "Kein Cache-Ordner."))?;
    let dir = base.join(&hash[..16]);
    std::fs::create_dir_all(&dir).map_err(|e| UiError::new("Internal", e.to_string()))?;
    let out = dir.join(&clean);
    let res = d.request(Request::Download { target: hash, output: Some(out.clone()), force: true }).await?;
    if res.get("path").is_none() {
        // Gerät gerade nicht erreichbar: Auftrag liegt in der Warteschlange.
        return Ok(res);
    }
    open_path(app, out.to_string_lossy().into_owned()).await?;
    Ok(res)
}

/// Eine Office-Datei eines gekoppelten Geräts mit OnlyOffice im Standard-Browser öffnen.
/// Der Editor läuft außerhalb der App (eigener Ursprung auf `127.0.0.1`); die strenge CSP des
/// Hauptfensters bleibt unberührt. Fehlt das Schreibrecht, wird automatisch nur angezeigt.
#[tauri::command]
pub async fn remote_office_open(
    d: State<'_, Daemon>,
    device: String,
    share: String,
    path: String,
    write: bool,
) -> UiResult<Value> {
    if device.len() > 128 || path.len() > 4096 || share.len() > 255 {
        return Err(UiError::new("InvalidInput", "Ungültige Angabe."));
    }
    let name: String = path.rsplit(['/', '\\']).next().unwrap_or("").to_string();
    // Erst mit Schreibrecht versuchen; fehlt es, zur Ansicht zurückfallen.
    let cfg = match d
        .request(Request::RemoteOfficeOpen { device: device.clone(), share: share.clone(), path: path.clone(), write })
        .await
    {
        Ok(v) => v,
        Err(e) if write && e.code == "PermissionDenied" => {
            d.request(Request::RemoteOfficeOpen { device, share, path, write: false }).await?
        }
        Err(e) => return Err(e),
    };
    let onlyoffice_url = cfg
        .get("onlyoffice_url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| UiError::new("Internal", "Antwort ohne OnlyOffice-Adresse."))?
        .to_string();
    let token = cfg
        .get("token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| UiError::new("Internal", "Antwort ohne Token."))?
        .to_string();
    let config = cfg.get("config").cloned().unwrap_or(Value::Null);
    let page = d.request(Request::OfficeLocalPage { onlyoffice_url, config, token, name }).await?;
    let url = page
        .get("url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| UiError::new("Internal", "Keine lokale Adresse."))?
        .to_string();
    open_browser(&url)?;
    Ok(serde_json::json!({ "opened": true }))
}

/// Öffnet eine lokale Loopback-Adresse im Standard-Browser (ausschließlich `http://127.0.0.1:`).
fn open_browser(url: &str) -> UiResult<()> {
    if !url.starts_with("http://127.0.0.1:") {
        return Err(UiError::new("Internal", "Nur lokale Adressen."));
    }
    std::process::Command::new("xdg-open")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| UiError::new("Internal", format!("Browser öffnen nicht möglich: {e}")))?;
    Ok(())
}

/// Ordner auf einem gekoppelten Gerät anlegen (Fern-Operation, Recht `files.write` dort).
#[tauri::command]
pub async fn remote_mkdir(
    d: State<'_, Daemon>,
    device: String,
    share: String,
    parent: String,
    name: String,
) -> UiResult<Value> {
    if device.len() > 128 || share.len() > 255 || parent.len() > 4096 || name.is_empty() || name.len() > 255 {
        return Err(UiError::new("InvalidInput", "Ungültige Angabe."));
    }
    d.request(Request::RemoteOp { device, op: space_core::remote_ops::RemoteOp::Mkdir { share, parent, name } }).await
}

/// Datei/Ordner auf einem gekoppelten Gerät umbenennen (Fern-Operation, Recht `files.write` dort).
#[tauri::command]
pub async fn remote_rename(
    d: State<'_, Daemon>,
    device: String,
    share: String,
    path: String,
    new_name: String,
) -> UiResult<Value> {
    if device.len() > 128 || share.len() > 255 || path.len() > 4096 || new_name.is_empty() || new_name.len() > 255 {
        return Err(UiError::new("InvalidInput", "Ungültige Angabe."));
    }
    d.request(Request::RemoteOp { device, op: space_core::remote_ops::RemoteOp::Rename { share, path, new_name } })
        .await
}

/// Öffentlichen Freigabe-Link für eine Serverdatei erstellen (das Zielgerät verschlüsselt und lädt
/// hoch; zurück kommt nur der fertige Link). Rechte dort: `link.create` + `files.read`.
#[tauri::command]
pub async fn remote_link_create(
    d: State<'_, Daemon>,
    device: String,
    share: String,
    path: String,
    days: Option<u32>,
    max_downloads: Option<u32>,
    password: Option<String>,
) -> UiResult<Value> {
    if device.len() > 128 || share.len() > 255 || path.is_empty() || path.len() > 4096 {
        return Err(UiError::new("InvalidInput", "Ungültige Angabe."));
    }
    d.request(Request::RemoteLinkCreate { device, share, path, days, max_downloads, password }).await
}

/// Leere Datei/Office-Datei direkt auf einem Gerät anlegen: lokal im Zwischenspeicher erzeugen und
/// per Upload in die Freigabe hochladen (das Zielgerät zieht den Inhalt). kind: "txt"|"docx"|"xlsx"|"pptx".
#[tauri::command]
pub async fn create_on_device(
    d: State<'_, Daemon>,
    device: String,
    share: String,
    dest_dir: String,
    name: String,
    kind: String,
) -> UiResult<Value> {
    use space_core::fileops::office::OfficeKind;
    if device.len() > 128 || share.len() > 255 || dest_dir.len() > 4096 || name.is_empty() || name.len() > 255 {
        return Err(UiError::new("InvalidInput", "Ungültige Angabe."));
    }
    let dir = std::env::temp_dir().join("snap-neu");
    std::fs::create_dir_all(&dir).map_err(|e| UiError::new("Internal", e.to_string()))?;
    // Eindeutiger Zwischenpfad, damit parallele Anlagen sich nicht ins Gehege kommen.
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let scratch = dir.join(format!("{stamp}"));
    std::fs::create_dir_all(&scratch).map_err(|e| UiError::new("Internal", e.to_string()))?;
    let made = match kind.as_str() {
        "txt" => space_core::fileops::ops::create_file(&scratch, &name)
            .map_err(|e| UiError::new("InvalidInput", e.to_string()))?,
        "docx" => space_core::fileops::office::create_office(&scratch, &name, OfficeKind::Docx)
            .map_err(|e| UiError::new("InvalidInput", e.to_string()))?,
        "xlsx" => space_core::fileops::office::create_office(&scratch, &name, OfficeKind::Xlsx)
            .map_err(|e| UiError::new("InvalidInput", e.to_string()))?,
        "pptx" => space_core::fileops::office::create_office(&scratch, &name, OfficeKind::Pptx)
            .map_err(|e| UiError::new("InvalidInput", e.to_string()))?,
        _ => return Err(UiError::new("InvalidInput", "Unbekanntes Format.")),
    };
    d.request(Request::Upload { device, share, dest_dir, path: made }).await
}

/// Dateien/Ordner auf einem Gerät innerhalb der Freigabe kopieren (Recht `files.write` dort).
/// Zielordner leer = Freigabe-Wurzel. Kopie in denselben Ordner → der Kern vergibt „Name (2)“.
#[tauri::command]
pub async fn remote_copy(
    d: State<'_, Daemon>,
    device: String,
    share: String,
    paths: Vec<String>,
    dest_dir: String,
) -> UiResult<Value> {
    if device.len() > 128
        || share.len() > 255
        || paths.is_empty()
        || paths.iter().any(|p| p.is_empty() || p.len() > 4096)
        || dest_dir.len() > 4096
    {
        return Err(UiError::new("InvalidInput", "Ungültige Angabe."));
    }
    let op = space_core::remote_ops::RemoteOp::Copy { share, paths, dest_dir, conflict: Conflict::KeepBoth };
    d.request(Request::RemoteOp { device, op }).await
}

/// Dateien/Ordner auf einem Gerät innerhalb der Freigabe verschieben (Recht `files.write` dort).
#[tauri::command]
pub async fn remote_move(
    d: State<'_, Daemon>,
    device: String,
    share: String,
    paths: Vec<String>,
    dest_dir: String,
) -> UiResult<Value> {
    if device.len() > 128
        || share.len() > 255
        || paths.is_empty()
        || paths.iter().any(|p| p.is_empty() || p.len() > 4096)
        || dest_dir.len() > 4096
    {
        return Err(UiError::new("InvalidInput", "Ungültige Angabe."));
    }
    let op = space_core::remote_ops::RemoteOp::Move { share, paths, dest_dir, conflict: Conflict::KeepBoth };
    d.request(Request::RemoteOp { device, op }).await
}

/// Dateien/Ordner auf einem Gerät endgültig löschen (Recht `files.purge` dort). Bestätigung im nativen Dialog.
#[tauri::command]
pub async fn remote_purge(
    app: AppHandle,
    d: State<'_, Daemon>,
    device: String,
    share: String,
    paths: Vec<String>,
) -> UiResult<Value> {
    if device.len() > 128
        || share.len() > 255
        || paths.is_empty()
        || paths.iter().any(|p| p.is_empty() || p.len() > 4096)
    {
        return Err(UiError::new("InvalidInput", "Ungültige Angabe."));
    }
    let text =
        tr("Endgültig auf dem Gerät löschen? Das lässt sich nicht rückgängig machen (nicht in den Papierkorb).", &[]);
    if !confirm(&app, tr("Endgültig löschen", &[]), text, tr("Endgültig löschen", &[])).await {
        return Err(cancelled());
    }
    d.request(Request::RemoteOp { device, op: space_core::remote_ops::RemoteOp::Purge { share, paths } }).await
}

/// Datei/Ordner auf einem gekoppelten Gerät in den Papierkorb legen (Recht `files.delete` dort).
#[tauri::command]
pub async fn remote_trash(d: State<'_, Daemon>, device: String, share: String, path: String) -> UiResult<Value> {
    if device.len() > 128 || share.len() > 255 || path.len() > 4096 || path.is_empty() {
        return Err(UiError::new("InvalidInput", "Ungültige Angabe."));
    }
    d.request(Request::RemoteOp { device, op: space_core::remote_ops::RemoteOp::Trash { share, paths: vec![path] } })
        .await
}

#[tauri::command]
pub async fn clipboard_send(d: State<'_, Daemon>, device: String, text: String) -> UiResult<Value> {
    if text.len() > 64 * 1024 {
        return Err(UiError::new("InvalidInput", "Zu viel Text (höchstens 64 KB)."));
    }
    d.request(Request::ClipboardSend { device, text }).await
}

/// Sicherheitsübersicht (nur lesend).
#[tauri::command]
pub async fn security_overview(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::SecurityOverview).await
}

// ---------------------------------------------------------------- Tresor

fn pw(s: String) -> space_core::fileops::archive::Password {
    space_core::fileops::archive::Password(s)
}

#[tauri::command]
pub async fn vault_status(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::VaultStatus).await
}

#[tauri::command]
pub async fn vault_create(d: State<'_, Daemon>, password: String) -> UiResult<Value> {
    d.request(Request::VaultCreate { password: pw(password) }).await
}

#[tauri::command]
pub async fn vault_unlock(d: State<'_, Daemon>, password: String) -> UiResult<Value> {
    d.request(Request::VaultUnlock { password: pw(password) }).await
}

#[tauri::command]
pub async fn vault_recover(d: State<'_, Daemon>, code: String, password: String) -> UiResult<Value> {
    d.request(Request::VaultRecover { code: pw(code), new_password: pw(password) }).await
}

#[tauri::command]
pub async fn vault_lock(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::VaultLock).await
}

#[tauri::command]
pub async fn vault_list(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::VaultList).await
}

/// Dateien über den nativen Dialog wählen und aufnehmen; Originale nur nach Rückfrage löschen.
#[tauri::command]
pub async fn vault_add(app: AppHandle, d: State<'_, Daemon>) -> UiResult<Value> {
    let app2 = app.clone();
    let picked = tokio::task::spawn_blocking(move || {
        app2.dialog().file().set_title(tr("In den Tresor", &[])).blocking_pick_files()
    })
    .await
    .unwrap_or(None);
    let Some(files) = picked else { return Err(cancelled()) };
    let list: Vec<std::path::PathBuf> = files.into_iter().filter_map(|f| f.into_path().ok()).collect();
    if list.is_empty() {
        return Err(cancelled());
    }
    let remove = confirm(
        &app,
        tr("Originale löschen?", &[]),
        tr("Die Dateien liegen dann nur noch verschlüsselt im Tresor. Gelöscht wird endgültig, nicht in den Papierkorb.", &[]),
        tr("Originale löschen", &[]),
    )
    .await;
    d.request(Request::VaultAdd { paths: list, remove }).await
}

/// Zum Ansehen entschlüsseln und mit dem Standardprogramm öffnen (nach Rückfrage).
#[tauri::command]
pub async fn vault_open(app: AppHandle, d: State<'_, Daemon>, id: String, name: String) -> UiResult<Value> {
    let name: String = name.chars().filter(|c| !c.is_control()).take(120).collect();
    let text = tr("„{name}“ wird dafür unverschlüsselt an ein anderes Programm übergeben.", &[("name", &name)]);
    if !confirm(&app, tr("Mit anderem Programm öffnen?", &[]), text, tr("Öffnen", &[])).await {
        return Err(cancelled());
    }
    let r = d.request(Request::VaultOpen { id }).await?;
    if let Some(path) = r.get("path").and_then(|p| p.as_str()) {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| UiError::new("Internal", format!("Kein Programm zum Öffnen: {e}")))?;
    }
    Ok(r)
}

#[tauri::command]
pub async fn vault_export(d: State<'_, Daemon>, id: String) -> UiResult<Value> {
    let dest = directories::UserDirs::new()
        .and_then(|u| u.download_dir().map(|p| p.to_path_buf()))
        .ok_or_else(|| UiError::new("NotFound", "Kein Download-Ordner."))?;
    d.request(Request::VaultExport { id, dest_dir: dest }).await
}

#[tauri::command]
pub async fn vault_remove(app: AppHandle, d: State<'_, Daemon>, id: String, name: String) -> UiResult<Value> {
    let name: String = name.chars().filter(|c| !c.is_control()).take(120).collect();
    let text = tr("„{name}“ aus dem Tresor löschen? Das lässt sich nicht rückgängig machen.", &[("name", &name)]);
    if !confirm(&app, tr("Endgültig löschen", &[]), text, tr("Löschen", &[])).await {
        return Err(cancelled());
    }
    d.request(Request::VaultRemove { id }).await
}

/// Gespiegelte Ordner anderer Geräte (Pins).
#[tauri::command]
pub async fn pin_list(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::PinList).await
}

/// Zwei-Wege-Sync eines Pins umschalten.
#[tauri::command]
pub async fn pin_two_way(d: State<'_, Daemon>, id: i64, enabled: bool) -> UiResult<Value> {
    d.request(Request::PinTwoWay { id, enabled }).await
}

/// Pin beenden (die Dateien bleiben liegen).
#[tauri::command]
pub async fn pin_remove(d: State<'_, Daemon>, id: i64) -> UiResult<Value> {
    d.request(Request::PinRemove { id }).await
}

/// Angehaltene Löschungen ausführen oder Dateien behalten – nur nach Rückfrage im nativen Dialog.
#[tauri::command]
pub async fn pin_deletes_prompt(
    app: AppHandle,
    d: State<'_, Daemon>,
    id: i64,
    share: String,
    count: u64,
) -> UiResult<Value> {
    let share: String = share.chars().filter(|c| !c.is_control()).take(80).collect();
    let text = tr(
        "In „{share}“ wurden {n} Dateien gelöscht. Auch auf diesem Gerät löschen (in den Papierkorb)?",
        &[("share", &share), ("n", &count.to_string())],
    );
    let allow = confirm(&app, tr("Viele Dateien gelöscht", &[]), text, tr("Löschen", &[])).await;
    d.request(Request::PinAllowDeletes { id, allow }).await
}

/// Gerät finden: ein eigenes Gerät klingeln lassen bzw. das Klingeln dort beenden.
#[tauri::command]
pub async fn ring(d: State<'_, Daemon>, device: String, stop: bool) -> UiResult<Value> {
    d.request(Request::Ring { device, stop }).await
}

/// Klingeln auf diesem Gerät beenden.
#[tauri::command]
pub async fn ring_stop(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::RingStop).await
}

#[tauri::command]
pub async fn clipboard_pending(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::ClipboardPending).await
}

#[tauri::command]
pub async fn drop_cancel(d: State<'_, Daemon>, id: u64) -> UiResult<Value> {
    d.request(Request::Drop(DropRequest::DropCancel { id })).await
}

#[tauri::command]
pub async fn drop_history(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::Drop(DropRequest::DropHistory)).await
}

#[tauri::command]
pub async fn drop_history_clear(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::Drop(DropRequest::DropHistoryClear)).await
}

#[tauri::command]
pub async fn drop_set_remote(d: State<'_, Daemon>, enabled: bool) -> UiResult<Value> {
    d.request(Request::Drop(DropRequest::DropSetRemote { enabled })).await
}

#[tauri::command]
pub async fn drop_contact_remote(d: State<'_, Daemon>, key: String, ok: bool) -> UiResult<Value> {
    if !(key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())) {
        return Err(UiError::new("InvalidInput", "Ungültiger Kontakt."));
    }
    d.request(Request::Drop(DropRequest::DropContactRemote { key, ok })).await
}

#[tauri::command]
pub async fn drop_offers(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::Drop(DropRequest::DropOffers)).await
}

#[tauri::command]
pub async fn drop_respond(d: State<'_, Daemon>, id: u64, accept: bool, block: bool) -> UiResult<Value> {
    d.request(Request::Drop(DropRequest::DropRespond { id, accept, block })).await
}

#[tauri::command]
pub async fn drop_preview(d: State<'_, Daemon>, id: u64) -> UiResult<Value> {
    d.request(Request::Drop(DropRequest::DropPreview { id })).await
}

#[tauri::command]
pub async fn drop_contacts(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::Drop(DropRequest::DropContacts)).await
}

#[tauri::command]
pub async fn drop_save_contact(d: State<'_, Daemon>, id: u64) -> UiResult<Value> {
    d.request(Request::Drop(DropRequest::DropSaveContact { id })).await
}

fn drop_key(key: &str) -> UiResult<String> {
    if key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(key.to_string())
    } else {
        Err(UiError::new("InvalidInput", "Ungültiger Schlüssel."))
    }
}

#[tauri::command]
pub async fn drop_remove_contact(d: State<'_, Daemon>, key: String) -> UiResult<Value> {
    d.request(Request::Drop(DropRequest::DropRemoveContact { key: drop_key(&key)? })).await
}

#[tauri::command]
pub async fn drop_blocked(d: State<'_, Daemon>) -> UiResult<Value> {
    d.request(Request::Drop(DropRequest::DropBlocked)).await
}

#[tauri::command]
pub async fn drop_unblock(d: State<'_, Daemon>, key: String) -> UiResult<Value> {
    d.request(Request::Drop(DropRequest::DropUnblock { key: drop_key(&key)? })).await
}

#[tauri::command]
pub async fn drop_set_name(d: State<'_, Daemon>, name: Option<String>) -> UiResult<Value> {
    if name.as_ref().is_some_and(|n| n.chars().count() > 40) {
        return Err(UiError::new("InvalidInput", "Höchstens 40 Zeichen."));
    }
    d.request(Request::Drop(DropRequest::DropSetName { name })).await
}

#[tauri::command]
pub async fn drop_rename_contact(d: State<'_, Daemon>, key: String, alias: Option<String>) -> UiResult<Value> {
    if alias.as_ref().is_some_and(|n| n.chars().count() > 40) {
        return Err(UiError::new("InvalidInput", "Höchstens 40 Zeichen."));
    }
    d.request(Request::Drop(DropRequest::DropRenameContact { key: drop_key(&key)?, alias })).await
}

/// Empfangenen Link mit dem Standard-Browser öffnen – nur `http`/`https` (geprüft im Kern),
/// als einzelnes Argument ohne Shell.
#[tauri::command]
pub async fn open_link(url: String) -> UiResult<()> {
    let link = space_core::drop::wire::as_link(&url)
        .ok_or_else(|| UiError::new("InvalidInput", "Nur Web-Links lassen sich öffnen."))?;
    std::process::Command::new("xdg-open")
        .arg(&link)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| UiError::new("Internal", format!("Öffnen nicht möglich: {e}")))?;
    Ok(())
}
