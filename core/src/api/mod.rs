//! API-Schicht: alle Operationen, die CLI, Desktop- und Mobile-App aufrufen.
//!
//! Der Wire-Vertrag (`ipc::Request`/`ipc::Response`) ist für alle Oberflächen gleich:
//! Unix-Socket (CLI, Desktop), eingebettet per FFI (Mobile) oder direkt in Rust.

pub mod auth;
pub mod devices;
pub mod error;
pub mod explorer;
pub mod fileops;
pub mod files;
pub mod pdf;
pub mod pins;
pub mod shares;
pub mod transfer;

use crate::daemon::*;
use crate::ipc::{DaemonInfo, Request, Response};
use crate::sync::{spawn_sync_with, sync_all};
use anyhow::Result;
use devices::{pair_invite, pair_remove};
use files::{catalog, delete, publish, ticket};
use std::time::Duration;
use transfer::download;

pub(crate) async fn handle_request(
    inner: &std::sync::Arc<DaemonInner>,
    caller: &auth::Caller,
    req: Request,
) -> Response {
    // Einzige Prüfstelle: jede Anfrage braucht das passende Recht (lokal: alle).
    let cap = auth::required_capability(&req);
    let op = request_name(&req).unwrap_or("unbekannt");
    // Geschützte Pfade braucht nur die Prüfung fremder Geräte.
    let protected = match caller {
        auth::Caller::Local => Vec::new(),
        auth::Caller::Device(_) => inner.protected_paths(),
    };
    if let Err(e) = auth::authorize(&inner.db, &protected, caller, cap, None, op) {
        return Response::from_error(&e);
    }
    let result = match req {
        Request::Publish { path } => publish(inner, &path).await,
        Request::Download { target, output, force } => download(inner, &target, output, force).await,
        Request::Delete { hash, path } => delete(inner, hash, path).await,
        Request::List => catalog(inner),
        Request::Sync => Ok(Response::SyncReport { results: sync_all(inner).await }),
        Request::PairInvite => pair_invite(inner).await,
        Request::PairInviteWait => inner.pairing.state.wait_for_join().await.map(|device| {
            spawn_sync_with(inner, &device.node_id);
            Response::Paired { device }
        }),
        Request::PairJoin { code, full_access } => {
            let timeout = Duration::from_secs(inner.config.connect_timeout_secs);
            match crate::pairing::join(&inner.pairing, &code, timeout).await {
                Ok(device) => {
                    if full_access {
                        // Kopplung bleibt gültig, auch wenn das Freigeben scheitert (später nachholbar)
                        if let Err(e) = devices::set_full_access(inner, &device.node_id, true).await {
                            tracing::warn!("Vollzugriff nach dem Koppeln nicht vergeben: {e:#}");
                        }
                    }
                    spawn_sync_with(inner, &device.node_id);
                    Ok(Response::Paired { device })
                }
                Err(e) => Err(e),
            }
        }
        Request::PairFullAccess { device, enable } => match devices::find_one(inner, &device) {
            Ok(d) => devices::set_full_access(inner, &d.node_id, enable).await,
            Err(e) => Err(e),
        },
        Request::PairRemove { device } => pair_remove(inner, &device).await,
        Request::PairList => devices::pair_list(inner),
        Request::PairGrant { device, capability, folder } => devices::pair_grant(inner, &device, &capability, folder),
        Request::PairRevoke { device, capability, folder } => devices::pair_revoke(inner, &device, &capability, folder),
        Request::ShareAdd { path, name, devices } => shares::share_add(inner, &path, name, devices).await,
        Request::ShareList => inner.db.list_shares().map(|shares| Response::Shares { shares }),
        Request::ShareRemove { name } => shares::share_remove(inner, &name),
        Request::ShareRescan { name } => shares::share_rescan(inner, name).await,
        Request::PinAdd { target, two_way } => pins::pin_add(inner, &target, two_way).await,
        Request::PinTwoWay { id, enabled } => pins::pin_two_way(inner, id, enabled).await,
        Request::PinAllowDeletes { id, allow } => pins::pin_allow_deletes(inner, id, allow).await,
        Request::PinList => pins::pin_list(inner),
        Request::PinRemove { id } => pins::pin_remove(inner, id),
        Request::Audit { limit } => inner.db.audit_log(limit.clamp(1, 1000)).map(|entries| Response::Audit { entries }),
        Request::Ticket { hash } => ticket(inner, &hash),
        Request::Queue => inner.db.list_jobs().map(|jobs| Response::Queue { jobs }),
        Request::QueueCancel { id } => match inner.db.cancel_job(id) {
            Ok(true) => Ok(Response::Success { message: format!("Auftrag {id} entfernt.") }),
            Ok(false) => Ok(Response::error(error::ErrorCode::NotFound, format!("Kein Auftrag mit ID {id}."))),
            Err(e) => Err(e),
        },
        Request::QueueRetry { id } => match inner.db.retry_job(id) {
            Ok(true) => {
                inner.sync_notifier.notify_one();
                Ok(Response::Success { message: format!("Auftrag {id} wird jetzt erneut versucht.") })
            }
            Ok(false) => Ok(Response::error(error::ErrorCode::NotFound, format!("Kein Auftrag mit ID {id}."))),
            Err(e) => Err(e),
        },
        Request::Peers => inner.db.list_peers().map(|peers| Response::Peers { peers }),
        Request::Info => info(inner),
        Request::Browse(q) => files::browse(inner, q),
        Request::RemoteDir { device, share, dir, after, limit } => {
            files::remote_dir(inner, &device, share, &dir, after, limit)
        }
        Request::Search { query, filter, limit } => explorer::search(inner, query, filter, limit).await,
        Request::ContentSearch { query, limit } => explorer::content_search(inner, query, limit).await,
        Request::ReadDocx { path, image_dir } => read_docx(path, image_dir).await,
        Request::ReadDocument { path, image_dir } => read_document(path, image_dir).await,
        Request::ArchiveList { path } => archive_list(path).await,
        Request::SignIdInfo => pdf::id_info(inner),
        Request::SignIdCreate { name, password } => pdf::id_create(inner, name, password).await,
        Request::SignIdExport { dest } => pdf::id_export(inner, &dest),
        Request::SignIdImport { path } => pdf::id_import(inner, &path),
        Request::SignIdDelete => pdf::id_delete(inner),
        Request::SignatureSave { strokes } => pdf::signature_save(inner, strokes),
        Request::SignatureGet => pdf::signature_get(inner),
        Request::PdfMark { path, layers, mode } => pdf::mark(path, layers, mode).await,
        Request::PdfSign { path, placement, password, mode } => pdf::sign(inner, path, placement, password, mode).await,
        Request::PdfVerify { path } => pdf::verify(inner, path).await,
        Request::ListDir { path, show_hidden, offset, limit, after } => {
            explorer::list_dir(path, show_hidden, offset, limit, after).await
        }
        Request::IndexRoots => explorer::index_roots(inner),
        Request::IndexAdd { path } => explorer::index_add(inner, &path).await,
        Request::IndexRemove { id } => explorer::index_remove(inner, id).await,
        Request::IndexRescan => explorer::index_rescan(inner),
        Request::FileOp { op, wait } => fileops::file_op(inner, op, wait).await,
        Request::FileOpCancel { job } => fileops::cancel(inner, job),
        Request::Undo => fileops::undo(inner).await,
        Request::TrashList => fileops::trash_list(inner).await,
        Request::TrashRestore { id, keep_both } => fileops::trash_restore(inner, id, keep_both).await,
        Request::TrashPurge { id } => fileops::trash_purge(inner, id).await,
        Request::TrashEmpty => fileops::trash_empty(inner).await,
        Request::RemoteOp { device, op } => crate::remote_ops::send(inner, &device, op).await,
        Request::ClipboardSend { device, text } => crate::clipboard::send(inner, &device, text).await,
        Request::Ring { device, stop } => crate::ring::send(inner, &device, stop).await,
        Request::SecurityOverview => security_overview(inner).await,
        Request::VaultStatus
        | Request::VaultCreate { .. }
        | Request::VaultUnlock { .. }
        | Request::VaultRecover { .. }
        | Request::VaultChangePassword { .. }
        | Request::VaultDeviceEnable { .. }
        | Request::VaultDeviceUnlock { .. }
        | Request::VaultDeviceDisable
        | Request::VaultLock
        | Request::VaultList
        | Request::VaultAdd { .. }
        | Request::VaultOpen { .. }
        | Request::VaultExport { .. }
        | Request::VaultRemove { .. } => vault(inner, req).await,
        Request::RingStop => {
            inner.db.events().emit(crate::events::Event::Ring { node_id: String::new(), name: String::new(), secs: 0 });
            Ok(Response::Success { message: "Klingeln beendet.".into() })
        }
        Request::ShareAll { enabled } => share_all(inner, enabled).await,
        Request::PairConfirm { accept, full_access } => {
            // Vollzugriff erst, wenn das Gerät wirklich gekoppelt ist (Ereignis nach dem Eintragen)
            let waiter = (accept && full_access).then(|| inner.db.events().subscribe());
            if inner.pairing.state.answer(accept) {
                if let Some(mut sub) = waiter {
                    let inner = inner.clone();
                    tokio::spawn(async move {
                        let paired = tokio::time::timeout(Duration::from_secs(30), async {
                            while let Some(ev) = sub.next().await {
                                if let crate::events::Event::DevicePaired { node_id, .. } = ev {
                                    return Some(node_id);
                                }
                            }
                            None
                        })
                        .await;
                        if let Ok(Some(node_id)) = paired {
                            if let Err(e) = devices::set_full_access(&inner, &node_id, true).await {
                                tracing::warn!("Vollzugriff nach dem Koppeln nicht vergeben: {e:#}");
                            }
                        }
                    });
                }
                Ok(Response::Success { message: if accept { "Bestätigt".into() } else { "Abgelehnt".into() } })
            } else {
                Err(crate::api::error::ApiError::new(
                    crate::api::error::ErrorCode::NotFound,
                    "Keine Kopplung wartet auf Bestätigung",
                )
                .into())
            }
        }
        Request::ClipboardBroadcast { text } => {
            let sent = crate::clipboard::broadcast(inner, text);
            Ok(Response::Success { message: if sent { "Gesendet".into() } else { "Unverändert".into() } })
        }
        Request::ClipboardPending => {
            let p = inner.clipboard.take_pending();
            Ok(Response::ClipboardPending { name: p.as_ref().map(|x| x.0.clone()), text: p.map(|x| x.1) })
        }
        Request::OpsPending => fileops::ops_pending(inner),
        Request::OpsApprove { id } => crate::remote_ops::approve(inner, id).await,
        Request::OpsReject { id } => crate::remote_ops::reject(inner, id),
        Request::StreamUrl { target } => crate::stream::stream_url(inner, &target),
        Request::Settings => Ok(Response::Settings { items: inner.settings.list() }),
        Request::Upload { device, share, dest_dir, path } => {
            crate::upload::enqueue(inner, &device, &share, dest_dir.trim_matches('/'), &path, None)
                .map(|id| Response::Success { message: format!("Upload {id} eingeplant.") })
        }
        Request::UploadList => inner.db.list_uploads(200).map(|items| Response::Uploads { items }),
        Request::UploadCancel { id } => match inner.db.cancel_upload(id) {
            Ok(true) => Ok(Response::Success { message: format!("Upload {id} entfernt.") }),
            Ok(false) => Ok(Response::error(error::ErrorCode::NotFound, format!("Kein offener Upload {id}."))),
            Err(e) => Err(e),
        },
        Request::UploadRetry => inner.db.retry_uploads(None).map(|n| {
            inner.upload_notify.notify_one();
            Response::Success { message: format!("{n} Upload(s) werden erneut versucht.") }
        }),
        Request::UploadRuleAdd { path, device, share, dest_dir } => {
            fileops::upload_rule_add(inner, &path, &device, &share, &dest_dir)
        }
        Request::LinkSetup(s) => {
            crate::links::setup(inner, s).map(|_| Response::Success { message: "Freigabelinks eingerichtet.".into() })
        }
        Request::LinkCreate { path, days, max_downloads, password } => {
            crate::links::create(inner, &path, days, max_downloads, password).await.map(Response::Link)
        }
        Request::SpaceUsage { path, limit, category } => explorer::space_usage(inner, path, limit, category).await,
        Request::Duplicates { path, min_size, limit } => explorer::duplicates(inner, path, min_size, limit).await,
        Request::Timeline { path, before, limit } => explorer::timeline(inner, path, before, limit).await,
        Request::TimelineMonths { path } => explorer::timeline_months(inner, path).await,
        Request::BackupCreate { target, sources, password } => {
            crate::backup::create(inner, target, sources, password).await.map(Response::BackupCreated)
        }
        Request::BackupConnect { target, id, secret } => crate::backup::connect(inner, target, &id, secret)
            .await
            .map(|id| Response::Success { message: format!("Sicherung {} verbunden.", &id[..8]) }),
        Request::BackupList => crate::backup::list(inner).map(|jobs| Response::Backups { jobs }),
        Request::BackupSources { id, sources } => crate::backup::set_sources(inner, &id, sources)
            .map(|_| Response::Success { message: "Quellordner gespeichert.".into() }),
        Request::BackupRun { id } => crate::backup::run(inner, &id).await.map(Response::Snapshot),
        Request::BackupSnapshots { id } => {
            crate::backup::snapshots(inner, &id).await.map(|items| Response::Snapshots { items })
        }
        Request::BackupBrowse { id, snapshot, path } => {
            crate::backup::browse(inner, &id, &snapshot, &path).await.map(|entries| Response::BackupEntries { entries })
        }
        Request::BackupRestore { id, snapshot, path, dest } => {
            crate::backup::restore(inner, &id, &snapshot, &path, &dest)
                .await
                .map(|(path, files)| Response::Restored { path, files })
        }
        Request::BackupFileVersions { path } => {
            crate::backup::file_versions(inner, &path).await.map(|items| Response::FileVersions { items })
        }
        Request::BackupCheck { id, sample } => crate::backup::check(inner, &id, sample as usize).await.map(|(s, c)| {
            Response::Success { message: format!("Sicherung in Ordnung: {s} Stände, {c} Stücke geprüft.") }
        }),
        Request::BackupRemove { id } => crate::backup::remove(inner, &id).map(|_| Response::Success {
            message: "Sicherung von diesem Gerät entfernt (Daten am Ziel bleiben).".into(),
        }),
        Request::LinkList => crate::links::list(inner).map(|(items, base_url)| Response::Links { items, base_url }),
        Request::Drop(r) => snap_drop::api::handle(&inner.drop, r).await.map(Response::Drop),
        Request::LinkRevoke { id } => crate::links::revoke(inner, &id).await.map(Response::Link),
        Request::RemoteLinkSetup { device, settings } => {
            let op = crate::remote_ops::RemoteOp::LinkSetup { settings };
            crate::remote_ops::send_op(inner, &device, op, crate::remote_ops::REPLY_TIMEOUT)
                .await
                .and_then(|(_, reply)| remote_link_result(reply))
                .map(|_| Response::Success { message: "Freigabe-Link-Ziel auf dem Gerät eingerichtet.".into() })
        }
        Request::RemoteLinkCreate { device, share, path, days, max_downloads, password } => {
            let op = crate::remote_ops::RemoteOp::Link { share, path, days, max_downloads, password };
            crate::remote_ops::send_op(inner, &device, op, crate::remote_ops::REPLY_TIMEOUT)
                .await
                .and_then(|(_, reply)| remote_link_result(reply))
                .and_then(|json| parse_link(&json))
                .map(Response::Link)
        }
        Request::RemoteLinkList { device } => {
            let op = crate::remote_ops::RemoteOp::LinkList {};
            crate::remote_ops::send_op(inner, &device, op, crate::remote_ops::REPLY_TIMEOUT)
                .await
                .and_then(|(_, reply)| remote_link_result(reply))
                .and_then(|json| parse_links(&json))
                .map(|items| Response::Links { items, base_url: None })
        }
        Request::RemoteLinkRevoke { device, id } => {
            let op = crate::remote_ops::RemoteOp::LinkRevoke { id };
            crate::remote_ops::send_op(inner, &device, op, crate::remote_ops::REPLY_TIMEOUT)
                .await
                .and_then(|(_, reply)| remote_link_result(reply))
                .and_then(|json| parse_link(&json))
                .map(Response::Link)
        }
        Request::RemoteOfficeOpen { device, share, path, write } => {
            let op = crate::remote_ops::RemoteOp::OfficeOpen { share, path, write };
            crate::remote_ops::send_op(inner, &device, op, crate::remote_ops::REPLY_TIMEOUT)
                .await
                .and_then(|(_, reply)| remote_link_result(reply))
                .and_then(|json| {
                    serde_json::from_str::<serde_json::Value>(&json).map_err(|e| {
                        crate::api::error::ApiError::new(
                            error::ErrorCode::Internal,
                            format!("Antwort des Geräts unlesbar: {e}"),
                        )
                        .into()
                    })
                })
                .map(Response::Office)
        }
        Request::OfficeLocalPage { onlyoffice_url, config, token, name } => {
            // Eingaben über IPC als feindlich behandeln, auch wenn sie vom eigenen Desktop kommen.
            if !crate::stream::safe_office_url(&onlyoffice_url) {
                Ok(Response::error(error::ErrorCode::InvalidInput, "Ungültige OnlyOffice-Adresse."))
            } else if token.len() > 8192 || name.len() > 1024 {
                Ok(Response::error(error::ErrorCode::InvalidInput, "Ungültige Angabe."))
            } else if serde_json::to_string(&config).map(|s| s.len()).unwrap_or(usize::MAX) > 128 * 1024 {
                Ok(Response::error(error::ErrorCode::InvalidInput, "Editor-Konfiguration zu groß."))
            } else if let Some(stream) = inner.stream.as_ref() {
                let clean: String = name
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or("")
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(200)
                    .collect();
                let url = stream.issue_office(&onlyoffice_url, config, &token, clean.trim());
                Ok(Response::Office(serde_json::json!({ "url": url })))
            } else {
                Ok(Response::error(error::ErrorCode::Unavailable, "Lokaler Server nicht verfügbar."))
            }
        }
        Request::PushRegister { device, url, wake_key } => {
            let op = crate::remote_ops::RemoteOp::PushSet { url, wake_key };
            crate::remote_ops::send_op(inner, &device, op, crate::remote_ops::REPLY_TIMEOUT)
                .await
                .map(|(name, _)| Response::Success { message: format!("Push-Adresse bei '{name}' hinterlegt.") })
        }
        Request::PushUnregister { device } => {
            let op = crate::remote_ops::RemoteOp::PushClear {};
            crate::remote_ops::send_op(inner, &device, op, crate::remote_ops::REPLY_TIMEOUT)
                .await
                .map(|(name, _)| Response::Success { message: format!("Push-Adresse bei '{name}' entfernt.") })
        }
        Request::UploadRuleList => inner.db.upload_rules().map(|rules| Response::UploadRules { rules }),
        Request::UploadRuleRemove { id } => match inner.db.remove_upload_rule(id) {
            Ok(true) => {
                inner.rules_notify.notify_one();
                Ok(Response::Success { message: format!("Regel {id} entfernt.") })
            }
            Ok(false) => Ok(Response::error(error::ErrorCode::NotFound, format!("Keine Regel {id}."))),
            Err(e) => Err(e),
        },
        Request::SettingSet { key, value } => inner.settings.set(&key, value).map(|info| {
            if info.key == "thumb_cache_mb" {
                inner.thumbs.set_max(inner.settings.thumb_cache_bytes());
            }
            if info.key == "pin_max_gb" {
                inner.pin_notify.notify_one();
            }
            if info.key == "drop_expire_days" {
                inner.drop.set_expire_days(inner.settings.drop_expire_days());
            }
            inner.db.events().emit(crate::events::Event::SettingChanged { key: info.key.clone(), value: info.value });
            Response::Settings { items: inner.settings.list() }
        }),
        Request::RemoteThumbnail { device, share, path, size } => {
            crate::remote_thumbs::fetch(inner, &device, &share, &path, size).await.map(Response::Thumbnail)
        }
        // Nie Vorschaubilder aus dem Tresor (sie lägen unverschlüsselt im Cache)
        Request::Thumbnail { path, .. } if path.starts_with(inner.vault.dir()) => {
            Ok(Response::error(error::ErrorCode::InvalidInput, "Keine Vorschaubilder für Tresor-Dateien."))
        }
        Request::Thumbnail { path, size } => inner.thumbs.get(&path, size).await.map(Response::Thumbnail),
        Request::Metadata { path } => tokio::task::spawn_blocking(move || crate::media::metadata(&path))
            .await
            .map_err(anyhow::Error::from)
            .and_then(|r| r)
            .map(Response::Metadata),
        Request::Subscribe => Ok(Response::error(
            error::ErrorCode::InvalidInput,
            "Ereignisse gibt es nur über eine Socket-Verbindung oder Daemon::subscribe()",
        )),
    };
    result.unwrap_or_else(|e| Response::from_error(&e))
}

pub(crate) fn info(inner: &DaemonInner) -> Result<Response> {
    let c = &inner.config;
    Ok(Response::Info(DaemonInfo {
        node_id: inner.network.node_id().to_string(),
        data_dir: c.data_dir.clone(),
        socket_path: c.socket_path.clone(),
        download_dir: c.download_dir.clone(),
        shared_files: inner.db.count_shared()?,
        pending_jobs: inner.db.count_waiting_jobs()?,
        use_relay: c.use_relay,
        device_name: c.device_name.clone(),
        paired_devices: inner.db.list_devices()?.len() as u64,
    }))
}

/// Kurzer Name einer Anfrage für das Audit-Log.
fn request_name(req: &Request) -> Option<&'static str> {
    Some(match req {
        Request::Publish { .. } => "publish",
        Request::Download { .. } => "download",
        Request::Delete { .. } => "delete",
        Request::List => "list",
        Request::Ticket { .. } => "ticket",
        Request::Queue => "queue",
        Request::QueueCancel { .. } => "queue.cancel",
        Request::QueueRetry { .. } => "queue.retry",
        Request::Peers => "peers",
        Request::Info => "info",
        Request::Browse(_) => "browse",
        Request::RemoteDir { .. } => "remote.dir",
        Request::Subscribe => "subscribe",
        Request::Sync => "sync",
        Request::PairInvite => "pair.invite",
        Request::PairInviteWait => "pair.invite.wait",
        Request::PairJoin { .. } => "pair.join",
        Request::PairList => "pair.list",
        Request::PairRemove { .. } => "pair.remove",
        Request::PairGrant { .. } => "pair.grant",
        Request::PairRevoke { .. } => "pair.revoke",
        Request::Audit { .. } => "audit",
        Request::ShareAdd { .. } => "share.add",
        Request::ShareList => "share.list",
        Request::ShareRemove { .. } => "share.remove",
        Request::ShareRescan { .. } => "share.rescan",
        Request::PinAdd { .. } => "pin.add",
        Request::PinList => "pin.list",
        Request::PinRemove { .. } => "pin.remove",
        Request::PinTwoWay { .. } => "pin.two_way",
        Request::PinAllowDeletes { .. } => "pin.allow_deletes",
        Request::Search { .. } => "search",
        Request::ListDir { .. } => "listdir",
        Request::ReadDocx { .. } => "docx.read",
        Request::ReadDocument { .. } => "document.read",
        Request::ArchiveList { .. } => "archive.list",
        Request::SignIdInfo => "sign.id",
        Request::SignIdCreate { .. } => "sign.id.create",
        Request::SignIdExport { .. } => "sign.id.export",
        Request::SignIdImport { .. } => "sign.id.import",
        Request::SignIdDelete => "sign.id.delete",
        Request::SignatureSave { .. } => "sign.signature.save",
        Request::SignatureGet => "sign.signature",
        Request::PdfMark { .. } => "pdf.mark",
        Request::PdfSign { .. } => "pdf.sign",
        Request::PdfVerify { .. } => "pdf.verify",
        Request::IndexRoots => "index.roots",
        Request::IndexAdd { .. } => "index.add",
        Request::IndexRemove { .. } => "index.remove",
        Request::IndexRescan => "index.rescan",
        Request::FileOp { .. } => "file.op",
        Request::FileOpCancel { .. } => "file.cancel",
        Request::Undo => "file.undo",
        Request::TrashList => "trash.list",
        Request::TrashRestore { .. } => "trash.restore",
        Request::TrashPurge { .. } => "trash.purge",
        Request::TrashEmpty => "trash.empty",
        Request::RemoteOp { .. } => "remote.op",
        Request::OpsPending => "ops.pending",
        Request::OpsApprove { .. } => "ops.approve",
        Request::OpsReject { .. } => "ops.reject",
        Request::Thumbnail { .. } => "thumbnail",
        Request::Metadata { .. } => "metadata",
        Request::StreamUrl { .. } => "stream.url",
        Request::Settings => "settings",
        Request::SettingSet { .. } => "settings.set",
        Request::Upload { .. } => "upload",
        Request::UploadList => "upload.list",
        Request::UploadCancel { .. } => "upload.cancel",
        Request::UploadRetry => "upload.retry",
        Request::UploadRuleAdd { .. } => "upload.rule.add",
        Request::UploadRuleList => "upload.rule.list",
        Request::UploadRuleRemove { .. } => "upload.rule.remove",
        Request::LinkSetup(_) => "link.setup",
        Request::LinkCreate { .. } => "link.create",
        Request::LinkList => "link.list",
        Request::Drop(r) => r.label(),
        Request::ClipboardSend { .. } => "clipboard.send",
        Request::Ring { .. } => "device.ring",
        Request::RingStop => "device.ring_stop",
        Request::ContentSearch { .. } => "content.search",
        Request::VaultStatus => "vault.status",
        Request::SecurityOverview => "security.overview",
        Request::VaultCreate { .. } => "vault.create",
        Request::VaultUnlock { .. } => "vault.unlock",
        Request::VaultRecover { .. } => "vault.recover",
        Request::VaultChangePassword { .. } => "vault.password",
        Request::VaultDeviceEnable { .. } => "vault.device.enable",
        Request::VaultDeviceUnlock { .. } => "vault.device.unlock",
        Request::VaultDeviceDisable => "vault.device.disable",
        Request::VaultLock => "vault.lock",
        Request::VaultList => "vault.list",
        Request::VaultAdd { .. } => "vault.add",
        Request::VaultOpen { .. } => "vault.open",
        Request::VaultExport { .. } => "vault.export",
        Request::VaultRemove { .. } => "vault.remove",
        Request::PairConfirm { .. } => "pair.confirm",
        Request::PairFullAccess { .. } => "pair.full_access",
        Request::ShareAll { .. } => "share.all",
        Request::ClipboardPending => "clipboard.pending",
        Request::ClipboardBroadcast { .. } => "clipboard.broadcast",
        Request::LinkRevoke { .. } => "link.revoke",
        Request::SpaceUsage { .. } => "space.usage",
        Request::Duplicates { .. } => "duplicates",
        Request::Timeline { .. } => "timeline",
        Request::TimelineMonths { .. } => "timeline.months",
        Request::BackupCreate { .. } => "backup.create",
        Request::BackupConnect { .. } => "backup.connect",
        Request::BackupList => "backup.list",
        Request::BackupSources { .. } => "backup.sources",
        Request::BackupRun { .. } => "backup.run",
        Request::BackupSnapshots { .. } => "backup.snapshots",
        Request::BackupBrowse { .. } => "backup.browse",
        Request::BackupRestore { .. } => "backup.restore",
        Request::BackupFileVersions { .. } => "backup.versions",
        Request::BackupCheck { .. } => "backup.check",
        Request::BackupRemove { .. } => "backup.remove",
        Request::RemoteThumbnail { .. } => "thumb.remote",
        Request::RemoteLinkSetup { .. } => "remote.link.setup",
        Request::RemoteLinkCreate { .. } => "remote.link.create",
        Request::RemoteLinkList { .. } => "remote.link.list",
        Request::RemoteLinkRevoke { .. } => "remote.link.revoke",
        Request::RemoteOfficeOpen { .. } => "remote.office.open",
        Request::OfficeLocalPage { .. } => "office.local_page",
        Request::PushRegister { .. } => "push.register",
        Request::PushUnregister { .. } => "push.unregister",
    })
}

/// Wertet die Antwort eines Geräts auf eine Link-Operation aus: Fehler durchreichen, sonst das
/// (evtl. leere) Ergebnis-JSON zurückgeben.
fn remote_link_result(reply: crate::remote_ops::OpsReply) -> Result<String> {
    if reply.ok {
        Ok(reply.result.unwrap_or_default())
    } else {
        Err(crate::api::error::ApiError::new(reply.code.unwrap_or(error::ErrorCode::Internal), reply.message).into())
    }
}

/// Einen Link aus der Geräteantwort lesen.
fn parse_link(json: &str) -> Result<crate::links::LinkInfo> {
    serde_json::from_str(json).map_err(|e| {
        crate::api::error::ApiError::new(error::ErrorCode::Internal, format!("Antwort des Geräts unlesbar: {e}")).into()
    })
}

/// Eine Liste von Links aus der Geräteantwort lesen.
fn parse_links(json: &str) -> Result<Vec<crate::links::LinkInfo>> {
    serde_json::from_str(json).map_err(|e| {
        crate::api::error::ApiError::new(error::ErrorCode::Internal, format!("Antwort des Geräts unlesbar: {e}")).into()
    })
}

/// DOCX-Leseansicht (blockierend lesen, außerhalb der Laufzeit-Threads).
/// „Alle Dateien“ ein- oder ausschalten (eine Freigabe der Speicherwurzel für alle Geräte).
async fn share_all(inner: &std::sync::Arc<DaemonInner>, enabled: bool) -> anyhow::Result<Response> {
    let exists = inner.db.list_shares()?.iter().any(|s| s.name == crate::shares::ALL_FILES_SHARE);
    match (enabled, exists) {
        (true, false) => {
            let Some(root) = inner.config.device_root() else {
                crate::api_bail!(Unavailable, "Kein Speicherort bekannt");
            };
            shares::share_add(inner, &root, Some(crate::shares::ALL_FILES_SHARE.into()), None).await
        }
        (false, true) => shares::share_remove(inner, crate::shares::ALL_FILES_SHARE),
        _ => Ok(Response::Success { message: "Unverändert".into() }),
    }
}

async fn read_document(path: std::path::PathBuf, image_dir: Option<std::path::PathBuf>) -> anyhow::Result<Response> {
    let doc = tokio::task::spawn_blocking(move || crate::docs::read_document(&path, image_dir.as_deref()))
        .await
        .map_err(|e| anyhow::anyhow!("Lesen abgebrochen: {e}"))??;
    Ok(Response::Docx(doc))
}

async fn archive_list(path: std::path::PathBuf) -> anyhow::Result<Response> {
    let l = tokio::task::spawn_blocking(move || crate::docs::list_archive(&path))
        .await
        .map_err(|e| anyhow::anyhow!("Lesen abgebrochen: {e}"))??;
    Ok(Response::Archive(l))
}

async fn read_docx(path: std::path::PathBuf, image_dir: Option<std::path::PathBuf>) -> anyhow::Result<Response> {
    let doc = tokio::task::spawn_blocking(move || crate::docx::read_docx(&path, image_dir.as_deref()))
        .await
        .map_err(|e| anyhow::anyhow!("Lesen abgebrochen: {e}"))??;
    Ok(Response::Docx(doc))
}

/// Geräteschlüssel aus Base64 (genau 32 Byte, sonst Fehler ohne den Inhalt zu nennen).
fn device_secret(b64: &str) -> Result<zeroize::Zeroizing<Vec<u8>>> {
    match crate::vault::decode_device_secret(b64) {
        Some(raw) => Ok(raw),
        None => crate::api_bail!(InvalidInput, "Ungültiger Geräteschlüssel."),
    }
}

/// Tresor: alles Rechenintensive (Argon2, Verschlüsseln) außerhalb der Laufzeit-Threads.
async fn vault(inner: &std::sync::Arc<DaemonInner>, req: Request) -> Result<Response> {
    let inner2 = inner.clone();
    let res = tokio::task::spawn_blocking(move || -> Result<Response> {
        let v = &inner2.vault;
        let now = crate::database::now_unix();
        Ok(match req {
            Request::VaultStatus => Response::VaultStatus(v.status()),
            Request::VaultCreate { password } => Response::VaultCreated { recovery_code: v.create(&password.0, now)? },
            Request::VaultUnlock { password } => {
                v.unlock(&password.0)?;
                Response::VaultStatus(v.status())
            }
            Request::VaultRecover { code, new_password } => {
                v.recover(&code.0, &new_password.0)?;
                Response::VaultStatus(v.status())
            }
            Request::VaultChangePassword { old, new } => {
                v.change_password(&old.0, &new.0)?;
                Response::Success { message: "Passwort geändert.".into() }
            }
            Request::VaultDeviceEnable { password, secret } => {
                let raw = device_secret(&secret.0)?;
                v.device_enable(&password.0, &raw)?;
                Response::VaultStatus(v.status())
            }
            Request::VaultDeviceUnlock { secret } => {
                let raw = device_secret(&secret.0)?;
                v.unlock_device(&raw)?;
                Response::VaultStatus(v.status())
            }
            Request::VaultDeviceDisable => {
                v.device_disable()?;
                Response::VaultStatus(v.status())
            }
            Request::VaultLock => {
                v.lock();
                inner2.db.events().emit(crate::events::Event::VaultLocked);
                Response::Success { message: "Tresor gesperrt.".into() }
            }
            Request::VaultList => Response::VaultEntries { entries: v.list()? },
            Request::VaultAdd { paths, remove } => {
                if paths.iter().any(|p| !p.is_absolute() || inner2.protected_paths().iter().any(|x| p.starts_with(x))) {
                    crate::api_bail!(InvalidInput, "Diese Dateien lassen sich nicht aufnehmen.");
                }
                let n = v.add(&paths, remove, now)?;
                Response::Success { message: format!("{n} Datei(en) im Tresor.") }
            }
            Request::VaultOpen { id } => Response::VaultPath { path: v.open(&id)? },
            Request::VaultExport { id, dest_dir } => Response::VaultPath { path: v.export(&id, &dest_dir)? },
            Request::VaultRemove { id } => {
                v.remove(&id)?;
                Response::Success { message: "Aus dem Tresor gelöscht.".into() }
            }
            _ => unreachable!("nur Tresor-Anfragen"),
        })
    })
    .await?;
    res
}

async fn security_overview(inner: &std::sync::Arc<DaemonInner>) -> Result<Response> {
    let inner2 = inner.clone();
    tokio::task::spawn_blocking(move || crate::security::report(&inner2)).await?.map(Response::SecurityOverview)
}
