//! Pairing-Operationen.

use crate::api_bail;
use crate::daemon::*;
use crate::ipc::Response;
use anyhow::Result;
use std::sync::Arc;

pub(crate) async fn pair_invite(inner: &DaemonInner) -> Result<Response> {
    // Direkte Adressen nur ohne Relais in den Code aufnehmen (sonst kein IP-Leak nötig).
    let addrs = if inner.config.use_relay { Vec::new() } else { inner.network.direct_addrs() };
    let invite = inner.pairing.state.create_invite(inner.network.node_id(), addrs).await?;
    Ok(Response::PairInvite { code: invite.encode(), expires_at: invite.expires_at })
}

pub(crate) async fn pair_remove(inner: &DaemonInner, query: &str) -> Result<Response> {
    let found = inner.db.find_devices(query)?;
    match found.as_slice() {
        [] => api_bail!(NotFound, "Kein gekoppeltes Gerät '{query}' gefunden. Siehe `space-daemon pair list`."),
        [d] => {
            // Große Kataloge brauchen beim Löschen bis ~1 s – nicht auf den async-Threads.
            let (db, id) = (inner.db.clone(), d.node_id.clone());
            tokio::task::spawn_blocking(move || db.remove_device(&id))
                .await
                .map_err(|e| anyhow::anyhow!("Entkoppeln abgebrochen: {e}"))??;
            Ok(Response::Success {
                message: format!(
                    "'{}' entkoppelt. Beide Geräte sehen die Dateien des anderen nicht mehr \
                     (die Gegenseite erfährt es sofort oder beim nächsten Kontakt).",
                    d.name
                ),
            })
        }
        _ => api_bail!(Ambiguous, "'{query}' ist mehrdeutig – bitte mehr Zeichen der Node-ID angeben."),
    }
}

pub(crate) fn find_one(inner: &DaemonInner, query: &str) -> Result<crate::database::DeviceInfo> {
    let found = inner.db.find_devices(query)?;
    match found.len() {
        0 => api_bail!(NotFound, "Kein gekoppeltes Gerät '{query}' gefunden. Siehe `space-daemon pair list`."),
        1 => Ok(found.into_iter().next().unwrap()),
        _ => api_bail!(Ambiguous, "'{query}' ist mehrdeutig – bitte mehr Zeichen der Node-ID angeben."),
    }
}

/// Gekoppelte Geräte mit ihren Rechten.
pub(crate) fn pair_list(inner: &DaemonInner) -> Result<Response> {
    let mut devices = inner.db.list_devices()?;
    for d in &mut devices {
        d.grants = inner.db.grants_of(&d.node_id)?;
        d.online = inner.live.is_connected(&d.node_id);
        d.storage = inner.live.storage_of(&d.node_id);
    }
    Ok(Response::Devices { devices })
}

pub(crate) fn pair_grant(
    inner: &DaemonInner,
    device: &str,
    capability: &str,
    folder: Option<std::path::PathBuf>,
) -> Result<Response> {
    use super::auth::{validate_grant_folder, Capability};
    let cap = Capability::parse(capability)?;
    if cap == Capability::Admin {
        api_bail!(PermissionDenied, "Fernverwaltung (admin) ist noch nicht verfügbar – sie wird später nur mit Bestätigung am Gerät möglich sein.");
    }
    let d = find_one(inner, device)?;
    let folder = match (cap.needs_folder(), folder) {
        (true, Some(f)) => Some(validate_grant_folder(&f, &inner.protected_paths())?),
        (true, None) => api_bail!(InvalidInput, "Recht '{}' braucht einen Ordner (--folder)", cap.as_str()),
        (false, Some(_)) => api_bail!(InvalidInput, "Recht '{}' gilt ohne Ordner", cap.as_str()),
        (false, None) => None,
    };
    let folder_str = folder.as_ref().map(|f| f.to_string_lossy().into_owned());
    let added = inner.db.add_grant(&d.node_id, cap.as_str(), folder_str.as_deref())?;
    let wo = folder_str.map(|f| format!(" für {f}")).unwrap_or_default();
    Ok(Response::Success {
        message: if added {
            format!("'{}' hat jetzt das Recht '{}'{wo}.", d.name, cap.as_str())
        } else {
            format!("'{}' hatte das Recht '{}'{wo} bereits.", d.name, cap.as_str())
        },
    })
}

/// Rechte des Vollzugriffs auf den Speicherort (nie `files.purge`: endgültig löschen bleibt lokal).
const FULL_ACCESS_FOLDER: [&str; 3] = ["files.read", "files.write", "files.delete"];

/// Vollzugriff für ein gekoppeltes Gerät ein- oder ausschalten (Entscheidung des Nutzers vom
/// 2026-12-04, Entwurf: docs/SECURITY_MODEL.md): Freigabe „Alle Dateien“ auf den Speicherort,
/// Lesen, Bearbeiten und Löschen in den Papierkorb dort sowie die Zwischenablage. Snaps eigene
/// Ordner bleiben geschützt (gleiche Prüfstelle wie alle Rechte).
pub(crate) async fn set_full_access(inner: &Arc<DaemonInner>, node_id: &str, enable: bool) -> Result<Response> {
    use super::auth::validate_grant_folder;
    let Some(root) = inner.config.device_root() else {
        api_bail!(Unavailable, "Kein Speicherort bekannt");
    };
    let folder = validate_grant_folder(&root, &inner.protected_paths())?;
    let folder = folder.to_string_lossy().into_owned();
    let name = inner.db.list_devices()?.into_iter().find(|d| d.node_id == node_id).map(|d| d.name);
    let Some(name) = name else { api_bail!(NotFound, "Kein gekoppeltes Gerät '{node_id}'") };
    if enable {
        let exists = inner.db.list_shares()?.iter().any(|s| s.name == crate::shares::ALL_FILES_SHARE);
        if !exists {
            // Nur für dieses Gerät, nicht automatisch für alle (andere entscheiden selbst)
            super::shares::share_add(
                inner,
                &root,
                Some(crate::shares::ALL_FILES_SHARE.into()),
                Some(vec![node_id.into()]),
            )
            .await?;
        }
        for cap in FULL_ACCESS_FOLDER {
            inner.db.add_grant(node_id, cap, Some(&folder))?;
        }
        inner.db.add_grant(node_id, "clipboard.write", None)?;
        let _ = inner.db.audit(node_id, "pair.full_access", Some(&folder), true, None);
        Ok(Response::Success { message: format!("'{name}' hat jetzt Vollzugriff auf dieses Gerät.") })
    } else {
        for cap in FULL_ACCESS_FOLDER {
            inner.db.remove_grant(node_id, cap, Some(&folder))?;
        }
        inner.db.remove_grant(node_id, "clipboard.write", None)?;
        let _ = inner.db.audit(node_id, "pair.full_access.off", Some(&folder), true, None);
        Ok(Response::Success { message: format!("Vollzugriff für '{name}' entzogen.") })
    }
}

pub(crate) fn pair_revoke(
    inner: &DaemonInner,
    device: &str,
    capability: &str,
    folder: Option<std::path::PathBuf>,
) -> Result<Response> {
    let cap = super::auth::Capability::parse(capability)?;
    let d = find_one(inner, device)?;
    let folder = folder.map(|f| std::fs::canonicalize(&f).unwrap_or(f).to_string_lossy().into_owned());
    let n = inner.db.remove_grant(&d.node_id, cap.as_str(), folder.as_deref())?;
    if n == 0 {
        api_bail!(NotFound, "'{}' hat dieses Recht nicht.", d.name);
    }
    Ok(Response::Success { message: format!("Recht '{}' von '{}' entzogen.", cap.as_str(), d.name) })
}
