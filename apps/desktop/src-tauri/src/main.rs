//! Snap – Desktop-App (Tauri v2). Die Oberfläche liegt in `../src` (React).
#![deny(clippy::undocumented_unsafe_blocks)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bridge;
mod commands;
mod i18n;

use bridge::{percent_decode, Daemon};
use space_core::ipc::{read_frame, write_frame, Envelope, Request, Response};
use tauri::http::{header, Response as HttpResponse, StatusCode};
use tauri::{Emitter, Manager};

/// Leitet Ereignisse des Daemons an die Oberfläche weiter (`daemon-event`) und meldet, ob der
/// Dienst erreichbar ist (`daemon-status`). Verbindet sich bei Abbruch neu.
async fn forward_events(app: tauri::AppHandle, daemon: Daemon) {
    loop {
        if let Ok(mut stream) = daemon.connect().await {
            if write_frame(&mut stream, &Envelope::new(Request::Subscribe)).await.is_ok()
                && read_frame::<_, Response>(&mut stream).await.is_ok()
            {
                let _ = app.emit("daemon-status", true);
                while let Ok(Response::Event(ev)) = read_frame::<_, Response>(&mut stream).await {
                    let _ = app.emit("daemon-event", ev);
                }
            }
        }
        let _ = app.emit("daemon-status", false);
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

/// `thumb://localhost/<Pfad, URL-kodiert>?large` → JPEG-Vorschaubild aus dem Cache des Daemons.
/// Nur lesend; liefert ausschließlich Bilddaten.
async fn thumbnail(daemon: &Daemon, uri: &tauri::http::Uri) -> HttpResponse<Vec<u8>> {
    let not_found = || HttpResponse::builder().status(StatusCode::NOT_FOUND).body(Vec::new()).unwrap_or_default();
    let Some(path) = percent_decode(uri.path()).and_then(|p| bridge::ui_path(&p).ok()) else {
        return not_found();
    };
    let size = if uri.query() == Some("large") {
        space_core::media::ThumbSize::Large
    } else {
        space_core::media::ThumbSize::Small
    };
    let Ok(v) = daemon.request(Request::Thumbnail { path, size }).await else { return not_found() };
    let Some(file) = v.get("path").and_then(|p| p.as_str()) else { return not_found() };
    match tokio::fs::read(file).await {
        Ok(bytes) => HttpResponse::builder()
            .header(header::CONTENT_TYPE, "image/jpeg")
            .header(header::CACHE_CONTROL, "max-age=600")
            .body(bytes)
            .unwrap_or_else(|_| not_found()),
        Err(_) => not_found(),
    }
}

fn main() {
    // WebKitGTK streikt unter Linux je nach Grafiktreiber/Compositor auf zwei Arten: Unter Wayland
    // stürzt es bei manchen Kombinationen schon beim Start mit einem DMABUF-Protokollfehler ab
    // (Wayland-Fehler 71); auf anderen GPUs/Treibern (auch über XWayland) zeichnet es die
    // beschleunigte Oberfläche gar nicht und es bleibt nur eine graue Fläche. Damit Snap überall
    // ohne Handgriff startet, schalten wir beide Beschleunigungspfade defensiv ab, sofern der
    // Nutzer nichts anderes vorgegeben hat. Für Snaps kleines Fenster ist der Software-Rückfall
    // vernachlässigbar, „zeichnet überall“ wiegt schwerer. Muss vor dem Start von WebKitGTK
    // gesetzt werden; an dieser Stelle läuft noch kein weiterer Thread.
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() && std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none()
        {
            std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        }
        if std::env::var_os("WEBKIT_DISABLE_COMPOSITING_MODE").is_none() {
            std::env::set_var("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
        }
        // Beim allerersten Start den Hintergrunddienst standardmäßig in den Autostart setzen
        // (Nutzerwunsch). Danach steuert der Nutzer den Schalter selbst.
        commands::ensure_autostart_default();
    }

    let daemon = match Daemon::from_config() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Snap: {e:#}");
            std::process::exit(1);
        }
    };
    let thumb_daemon = daemon.clone();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(daemon.clone())
        .register_asynchronous_uri_scheme_protocol("thumb", move |_ctx, request, responder| {
            let d = thumb_daemon.clone();
            let uri = request.uri().clone();
            tauri::async_runtime::spawn(async move {
                responder.respond(thumbnail(&d, &uri).await);
            });
        })
        .setup(move |app| {
            tauri::async_runtime::spawn(forward_events(app.handle().clone(), daemon.clone()));
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_title("Snap");
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::info,
            commands::list_dir,
            commands::remote_dir,
            commands::remote_open,
            commands::search,
            commands::content_search,
            commands::metadata,
            commands::index_roots,
            commands::trash_list,
            commands::stream_url,
            commands::timeline,
            commands::timeline_months,
            commands::copy_items,
            commands::move_items,
            commands::rename,
            commands::mkdir,
            commands::create_file,
            commands::new_office,
            commands::create_symlink,
            commands::upload_to_device,
            commands::upload_list,
            commands::trash,
            commands::undo,
            commands::trash_restore,
            commands::delete_permanently,
            commands::trash_empty,
            commands::open_path,
            commands::start_daemon,
            commands::autostart_state,
            commands::set_autostart,
            commands::invoice_get,
            commands::ui_get,
            commands::ui_set,
            commands::invoice_set,
            commands::save_pdf,
            commands::places,
            commands::set_language,
            commands::devices,
            commands::audit,
            commands::peers,
            commands::pair_invite,
            commands::pair_invite_wait,
            commands::pair_join,
            commands::pair_full_access,
            commands::pair_remove,
            commands::pair_grant,
            commands::pair_revoke,
            commands::ops_pending,
            commands::ops_approve,
            commands::ops_reject,
            commands::backups,
            commands::backup_create,
            commands::backup_run,
            commands::backup_snapshots,
            commands::backup_file_versions,
            commands::backup_browse,
            commands::backup_restore,
            commands::backup_remove,
            commands::settings,
            commands::setting_set,
            commands::links,
            commands::link_setup,
            commands::link_create,
            commands::link_revoke,
            commands::space_usage,
            commands::duplicates,
            commands::font_get,
            commands::font_pick,
            commands::font_name,
            commands::font_reset,
            commands::drop_status,
            commands::drop_set_visibility,
            commands::drop_browse,
            commands::drop_nearby,
            commands::drop_add_code,
            commands::drop_send,
            commands::drop_send_contact,
            commands::drop_set_remote,
            commands::drop_cancel,
            commands::remote_office_open,
            commands::remote_mkdir,
            commands::remote_rename,
            commands::remote_trash,
            commands::remote_copy,
            commands::remote_move,
            commands::remote_purge,
            commands::remote_link_create,
            commands::create_on_device,
            commands::clipboard_send,
            commands::share_list,
            commands::share_all,
            commands::pair_confirm_prompt,
            commands::clipboard_pending,
            commands::ring,
            commands::pin_list,
            commands::security_overview,
            commands::vault_status,
            commands::vault_create,
            commands::vault_unlock,
            commands::vault_recover,
            commands::vault_lock,
            commands::vault_list,
            commands::vault_add,
            commands::vault_open,
            commands::vault_export,
            commands::vault_remove,
            commands::pin_two_way,
            commands::pin_remove,
            commands::pin_deletes_prompt,
            commands::ring_stop,
            commands::drop_history,
            commands::drop_history_clear,
            commands::drop_contact_remote,
            commands::drop_offers,
            commands::drop_respond,
            commands::drop_preview,
            commands::drop_contacts,
            commands::drop_save_contact,
            commands::drop_remove_contact,
            commands::drop_blocked,
            commands::drop_unblock,
            commands::drop_set_name,
            commands::drop_rename_contact,
            commands::open_link,
        ])
        .run(tauri::generate_context!())
        .unwrap_or_else(|e| {
            eprintln!("Snap konnte nicht starten: {e}");
            std::process::exit(1);
        });
}
