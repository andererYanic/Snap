// Typisierte Aufrufe der Rust-Befehle (siehe src-tauri/src/commands.rs).
// Es gibt bewusst keinen allgemeinen Aufruf – jede Funktion entspricht genau einem Befehl.
import { invoke } from "@tauri-apps/api/core";
import { locale } from "./i18n";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type NodeKind = "File" | "Dir" | "Symlink";

export interface DirEntry {
  name: string;
  kind: NodeKind;
  size: number;
  mtime: number;
  hidden: boolean;
}

export interface DirListing {
  path: string;
  entries: DirEntry[];
  total: number;
}

export interface SearchHit {
  path: string;
  name: string;
  kind: NodeKind;
  size: number;
  mtime: number;
}

export interface Place {
  kind: string;
  name: string;
  path: string;
}

export interface TrashEntry {
  id: string;
  name: string;
  original_path: string;
  deleted_at: string;
  is_dir: boolean;
  size: number;
}

export interface TimelineItem {
  path: string;
  taken: number;
  exif: boolean;
  video: boolean;
  size: number;
  width: number | null;
  height: number | null;
  camera: string | null;
}

export interface TimelinePage {
  items: TimelineItem[];
  next: string | null;
}

export interface MonthCount {
  year: number;
  month: number;
  count: number;
}

export interface UiError {
  code: string;
  message: string;
}

export type DaemonEvent =
  | { type: "FileOpProgress"; job: number; done_files: number; total_files: number; done_bytes: number; total_bytes: number }
  | { type: "FileOpFinished"; job: number; ok: boolean; message: string }
  | { type: string; [k: string]: unknown };

export function errorText(e: unknown): string {
  if (e && typeof e === "object" && "message" in e) return String((e as UiError).message);
  return String(e);
}

export function isCancelled(e: unknown): boolean {
  return !!e && typeof e === "object" && (e as UiError).code === "Cancelled";
}

export interface MediaInfo {
  kind?: string;
  mime?: string;
  size: number;
  width?: number;
  height?: number;
  taken_at?: string;
  camera?: string;
  orientation?: number;
  gps?: { lat: number; lon: number };
  duration_secs?: number;
  title?: string;
  artist?: string;
  album?: string;
}

export interface AuditEntry {
  ts: number;
  node_id: string;
  operation: string;
  target: string | null;
  allowed: boolean;
  detail: string | null;
}

export interface UploadRow {
  id: number;
  device: string;
  share: string;
  dest_dir: string;
  local_path: string;
  state: string;
  last_error: string | null;
}

export const api = {
  places: () => invoke<Place[]>("places"),
  listDir: (path: string, showHidden: boolean, offset = 0) =>
    invoke<DirListing>("list_dir", { path, showHidden, offset }),
  search: (query: string, includeHidden: boolean) =>
    invoke<{ hits: SearchHit[] }>("search", { query, includeHidden }),
  contentSearch: (query: string) =>
    invoke<{ hits: { path: string; name: string; size: number; mtime: number; snippet: string }[] }>("content_search", { query }),
  metadata: (path: string) => invoke<MediaInfo>("metadata", { path }),
  copy: (sources: string[], dest: string) => invoke<{ job: number }>("copy_items", { sources, dest }),
  move: (sources: string[], dest: string) => invoke<{ job: number }>("move_items", { sources, dest }),
  rename: (path: string, newName: string) => invoke<{ job: number }>("rename", { path, newName }),
  mkdir: (parent: string, name: string) => invoke<{ job: number }>("mkdir", { parent, name }),
  createFile: (parent: string, name: string) => invoke<{ job: number }>("create_file", { parent, name }),
  newOffice: (parent: string, name: string, kind: "docx" | "xlsx" | "pptx") => invoke<{ job: number }>("new_office", { parent, name, kind }),
  createSymlink: (parent: string, name: string, target: string) => invoke<{ job: number }>("create_symlink", { parent, name, target }),
  trash: (items: string[]) => invoke<{ job: number }>("trash", { items }),
  deletePermanently: (items: string[]) => invoke<{ job: number }>("delete_permanently", { items }),
  undo: () => invoke<{ message: string }>("undo"),
  trashList: () => invoke<{ entries: TrashEntry[] }>("trash_list"),
  trashRestore: (id: string) => invoke<unknown>("trash_restore", { id }),
  trashEmpty: () => invoke<unknown>("trash_empty"),
  open: (path: string) => invoke<void>("open_path", { path }),
  clipboardSend: (device: string, text: string) => invoke<unknown>("clipboard_send", { device, text }),
  pairConfirmPrompt: (name: string, code: string) => invoke<unknown>("pair_confirm_prompt", { name, code }),
  shareList: () => invoke<{ shares: { name: string; root: string; file_count: number }[] }>("share_list").then((r) => r.shares ?? []),
  shareAll: (enabled: boolean) => invoke<unknown>("share_all", { enabled }),
  pinList: () => invoke<{ pins: PinInfo[] }>("pin_list").then((r) => r.pins ?? []),
  pinTwoWay: (id: number, enabled: boolean) => invoke<unknown>("pin_two_way", { id, enabled }),
  pinRemove: (id: number) => invoke<unknown>("pin_remove", { id }),
  pinDeletesPrompt: (id: number, share: string, count: number) => invoke<unknown>("pin_deletes_prompt", { id, share, count }),
  ring: (device: string, stop: boolean) => invoke<{ message: string }>("ring", { device, stop }),
  ringStop: () => invoke<unknown>("ring_stop"),
  clipboardPending: () => invoke<{ name: string | null; text: string | null }>("clipboard_pending"),
  startDaemon: () => invoke<void>("start_daemon"),
  /** Startet der Dienst bei der Anmeldung? */
  autostartState: () => invoke<{ enabled: boolean }>("autostart_state"),
  /** Autostart des Dienstes bei der Anmeldung ein-/ausschalten. */
  setAutostart: (enabled: boolean) => invoke<{ enabled: boolean }>("set_autostart", { enabled }),
  /** Lokale Oberflächen-Daten lesen (Favoriten, zuletzt verwendet); fehlt: null. */
  uiGet: <T>(key: string) => invoke<T | null>("ui_get", { key }),
  /** Lokale Oberflächen-Daten speichern (nur auf diesem Gerät). */
  uiSet: (key: string, value: unknown) => invoke<void>("ui_set", { key, value }),
  /** Lokal gespeicherte Rechnungsdaten lesen (Stammdaten/Entwurf); fehlt: null. */
  invoiceGet: <T>(key: string) => invoke<T | null>("invoice_get", { key }),
  /** Rechnungsdaten lokal speichern (nur auf diesem Gerät). */
  invoiceSet: (key: string, value: unknown) => invoke<void>("invoice_set", { key, value }),
  /** Fertiges PDF über einen Speichern-Dialog ablegen. */
  savePdf: (bytes: number[], name: string) => invoke<{ saved: boolean }>("save_pdf", { bytes, name }),
  /** Ordner im Katalog eines gekoppelten Geräts (`share = null`: Wurzel). */
  remoteDir: (device: string, share: string | null, dir: string, after: string | null) =>
    invoke<RemoteDirPage>("remote_dir", { device, share, dir, after }),
  /** Datei eines gekoppelten Geräts laden und öffnen; `job_id`, wenn das Gerät gerade fehlt. */
  remoteOpen: (hash: string, name: string) => invoke<{ path?: string; job_id?: number }>("remote_open", { hash, name }),

  /** Office-Datei eines Geräts mit OnlyOffice im Standard-Browser öffnen (Editor läuft außerhalb der App). */
  remoteOffice: (device: string, share: string, path: string, write: boolean) =>
    invoke<{ opened: boolean }>("remote_office_open", { device, share, path, write }),
  /** Ordner auf einem Gerät anlegen. */
  remoteMkdir: (device: string, share: string, parent: string, name: string) =>
    invoke<unknown>("remote_mkdir", { device, share, parent, name }),
  /** Lokale Dateien (nativer Dialog) auf die Freigabe eines Geräts hochladen; gibt die gewählten Pfade zurück. */
  uploadToDevice: (device: string, share: string, destDir: string) =>
    invoke<{ queued: number; paths: string[] }>("upload_to_device", { device, share, destDir }),
  /** Laufende/abgeschlossene Uploads (für „Verschieben“: lokal erst nach „done“ löschen). */
  uploadList: () => invoke<{ items: UploadRow[] }>("upload_list"),
  /** Datei/Ordner auf einem Gerät umbenennen. */
  remoteRename: (device: string, share: string, path: string, newName: string) =>
    invoke<unknown>("remote_rename", { device, share, path, newName }),
  /** Dateien/Ordner auf einem Gerät innerhalb der Freigabe kopieren (Ziel leer = Wurzel). */
  remoteCopy: (device: string, share: string, paths: string[], destDir: string) =>
    invoke<unknown>("remote_copy", { device, share, paths, destDir }),
  /** Dateien/Ordner auf einem Gerät innerhalb der Freigabe verschieben. */
  remoteMove: (device: string, share: string, paths: string[], destDir: string) =>
    invoke<unknown>("remote_move", { device, share, paths, destDir }),
  /** Dateien/Ordner auf einem Gerät endgültig löschen (fragt nativ nach). */
  remotePurge: (device: string, share: string, paths: string[]) =>
    invoke<unknown>("remote_purge", { device, share, paths }),
  /** Öffentlichen Freigabe-Link für eine Serverdatei erstellen. */
  remoteLinkCreate: (device: string, share: string, path: string, days: number | null, maxDownloads: number | null, password: string | null) =>
    invoke<LinkInfo>("remote_link_create", { device, share, path, days, maxDownloads, password }),
  /** Leere Datei/Office-Datei direkt auf einem Gerät anlegen (kind: txt|docx|xlsx|pptx). */
  createOnDevice: (device: string, share: string, destDir: string, name: string, kind: "txt" | "docx" | "xlsx" | "pptx") =>
    invoke<unknown>("create_on_device", { device, share, destDir, name, kind }),
  /** Datei/Ordner auf einem Gerät in den Papierkorb legen. */
  remoteTrash: (device: string, share: string, path: string) =>
    invoke<unknown>("remote_trash", { device, share, path }),
  streamUrl: (path: string) => invoke<{ url: string }>("stream_url", { path }),
  timeline: (path: string | null, before: string | null) =>
    invoke<TimelinePage>("timeline", { path, before }),
  timelineMonths: (path: string | null) => invoke<{ months: MonthCount[] }>("timeline_months", { path }),
};

export function onDaemonEvent(cb: (e: DaemonEvent) => void): Promise<UnlistenFn> {
  return listen<DaemonEvent>("daemon-event", (ev) => cb(ev.payload));
}

export function onDaemonStatus(cb: (up: boolean) => void): Promise<UnlistenFn> {
  return listen<boolean>("daemon-status", (ev) => cb(ev.payload));
}

/** URL eines Vorschaubilds (über das eigene `thumb:`-Protokoll der App). */
export function thumbUrl(path: string, large = false): string {
  const enc = path.split("/").map(encodeURIComponent).join("/");
  // Linux/macOS: thumb://localhost/…; Windows: http://thumb.localhost/…
  const base = navigator.userAgent.includes("Windows") ? "http://thumb.localhost" : "thumb://localhost";
  return `${base}${enc}${large ? "?large" : ""}`;
}

// ---------------------------------------------------------------- Hilfen für die Anzeige

export function humanSize(n: number): string {
  if (n < 1024) return `${n} B`;
  const u = ["KB", "MB", "GB", "TB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < u.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toLocaleString(locale, { maximumFractionDigits: v < 10 ? 1 : 0 })} ${u[i]}`;
}

export function formatDate(unix: number): string {
  if (!unix) return "";
  return new Date(unix * 1000).toLocaleString(locale, {
    day: "2-digit",
    month: "2-digit",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function joinPath(dir: string, name: string): string {
  return dir.endsWith("/") ? dir + name : `${dir}/${name}`;
}

export function parentOf(path: string): string | null {
  if (path === "/") return null;
  const i = path.replace(/\/+$/, "").lastIndexOf("/");
  return i <= 0 ? "/" : path.slice(0, i);
}

export function baseName(path: string): string {
  const p = path.replace(/\/+$/, "");
  return p.slice(p.lastIndexOf("/") + 1) || "/";
}

const IMAGE = ["jpg", "jpeg", "png", "gif", "webp", "heic", "heif", "bmp", "tif", "tiff", "avif",
  // Kamera-Rohdaten: der Kern zeigt die eingebettete JPEG-Vorschau
  "cr2", "nef", "nrw", "arw", "sr2", "srf", "dng", "orf", "rw2", "pef", "srw", "raf", "3fr", "erf", "kdc", "mos"];
const VIDEO = ["mp4", "mkv", "mov", "webm", "avi", "m4v", "3gp"];
export function extOf(name: string): string {
  const i = name.lastIndexOf(".");
  return i > 0 ? name.slice(i + 1).toLowerCase() : "";
}
export const isImage = (name: string) => IMAGE.includes(extOf(name));
export const isVideo = (name: string) => VIDEO.includes(extOf(name));

// ---------------------------------------------------------------- 3b: Geräte, Sicherungen, Einstellungen

export interface Grant { capability: string; folder: string | null; granted_at: number }
/** Gemeldeter Speicher eines Geräts (Summen über die Laufwerke seiner Freigaben). */
export interface RemoteFile { hash: string; name: string; size: number; created_at: number; share?: string | null; rel_path?: string | null }
export interface RemoteDirPage { dirs: string[]; files: RemoteFile[]; next: string | null }
export interface DeviceStorage { total: number; free: number; updated_at: number }
export interface Device { node_id: string; name: string; paired_at: number; last_sync_at: number | null; grants: Grant[]; online?: boolean; storage?: DeviceStorage }
export interface Peer { node_id: string; status: string; last_seen: number | null }
export interface Approval { id: number; node_id: string; summary?: string; [k: string]: unknown }
export interface BackupJob {
  id: string;
  target: { kind: "Dir"; path: string } | { kind: "S3" };
  sources: string[];
  last_run: number | null;
  last_ok: number | null;
  last_error: string | null;
  last_snapshot: string | null;
  running: boolean;
}
export interface Snapshot { id: string; time: number; host: string; files: number; bytes: number; new_bytes: number; sources: { path: string; tree: string }[] }

export interface FileVersion {
  job: string;
  snapshot: string;
  time: number;
  size: number;
  mtime: number;
}
export interface Setting { key: string; value: number; default: number; overridden: boolean; unit: string; min: number; max: number; help: string }

export const api3 = {
  devices: () => invoke<{ devices: Device[] }>("devices"),
  audit: (limit: number) => invoke<{ entries: AuditEntry[] }>("audit", { limit }),
  peers: () => invoke<{ peers: Peer[] }>("peers"),
  pairInvite: () => invoke<{ code: string; expires_at: number }>("pair_invite"),
  pairInviteWait: () => invoke<{ device: Device }>("pair_invite_wait"),
  pairJoin: (code: string) => invoke<{ device: Device }>("pair_join", { code }),
  /** Vollzugriff ein/aus (Einschalten fragt im nativen Dialog nach). */
  pairFullAccess: (device: string, name: string, enable: boolean) => invoke<unknown>("pair_full_access", { device, name, enable }),
  pairRemove: (device: string, name: string) => invoke<unknown>("pair_remove", { device, name }),
  pairGrant: (device: string, name: string, capability: string, folder: string | null) =>
    invoke<unknown>("pair_grant", { device, name, capability, folder }),
  pairRevoke: (device: string, capability: string, folder: string | null) =>
    invoke<unknown>("pair_revoke", { device, capability, folder }),
  opsPending: () => invoke<{ items: Approval[] }>("ops_pending"),
  opsApprove: (id: number, summary: string) => invoke<unknown>("ops_approve", { id, summary }),
  opsReject: (id: number) => invoke<unknown>("ops_reject", { id }),
  backups: () => invoke<{ jobs: BackupJob[] }>("backups"),
  backupCreate: (target: string | null, sources: string[], password: string) =>
    invoke<{ id: string; recovery_key: string }>("backup_create", { target, sources, password }),
  backupRun: (id: string) => invoke<Snapshot>("backup_run", { id }),
  backupSnapshots: (id: string) => invoke<{ items: Snapshot[] }>("backup_snapshots", { id }),
  backupRestore: (id: string, snapshot: string, path: string, dest: string) =>
    invoke<{ path: string; files: number }>("backup_restore", { id, snapshot, path, dest }),
  backupFileVersions: (path: string) => invoke<{ items: FileVersion[] }>("backup_file_versions", { path }),
  backupRemove: (id: string) => invoke<unknown>("backup_remove", { id }),
  settings: () => invoke<{ items: Setting[] }>("settings"),
  settingSet: (key: string, value: number | null) => invoke<unknown>("setting_set", { key, value }),
};

// ---------------------------------------------------------------- 5: Links, Speicheranalyse, Schrift

export interface LinkInfo {
  id: string;
  url: string;
  name: string;
  size: number;
  created_at: number;
  expires_at: number;
  max_downloads: number | null;
  password: boolean;
  state: "active" | "revoked" | "expired" | string;
}
export interface UsageEntry { name: string; is_dir: boolean; size: number; files: number }
export interface TypeUsage { category: string; size: number; files: number }
export interface SpaceUsage { path: string; total: number; files: number; children: UsageEntry[]; by_type: TypeUsage[]; largest: { path: string; size: number }[] }
export interface DuplicateGroup { hash: string; size: number; paths: string[]; wasted: number; other_devices: string[] }
export interface DuplicateReport { groups: DuplicateGroup[]; wasted: number }

export const api5 = {
  links: () => invoke<{ items: LinkInfo[]; base_url: string | null }>("links"),
  linkSetup: (baseUrl: string, endpoint: string, bucket: string, accessKeyId: string, secretAccessKey: string) =>
    invoke<unknown>("link_setup", { baseUrl, endpoint, bucket, accessKeyId, secretAccessKey }),
  linkCreate: (path: string, days: number | null, maxDownloads: number | null, password: string | null) =>
    invoke<LinkInfo>("link_create", { path, days, maxDownloads, password }),
  linkRevoke: (id: string) => invoke<LinkInfo>("link_revoke", { id }),
  spaceUsage: (path: string) => invoke<SpaceUsage>("space_usage", { path }),
  duplicates: (path: string | null) => invoke<DuplicateReport>("duplicates", { path }),
  fontGet: () => invoke<ArrayBuffer>("font_get"),
  fontPick: () => invoke<string>("font_pick"),
  fontName: () => invoke<string>("font_name"),
  fontReset: () => invoke<void>("font_reset"),
};

/** Eigene Schrift (falls gespeichert) laden und als „SnapCustom“ vor Inconsolata setzen. */
export async function applyFont(): Promise<void> {
  const root = document.documentElement;
  try {
    const buf = await api5.fontGet();
    if (buf && buf.byteLength > 0) {
      const face = new FontFace(`SnapCustom${Date.now()}`, buf);
      await face.load();
      document.fonts.add(face);
      root.style.setProperty("--font", `"${face.family}", "Inconsolata", monospace`);
      return;
    }
  } catch {
    // Kaputte Schrift: zurück zum Standard
  }
  root.style.removeProperty("--font");
}

// ---------------------------------------------------------------- Snap Drop

export type DropMode = "off" | "contacts" | "everyone";
export interface DropStatus { mode: DropMode; until: number | null; name: string; default_name: string; custom_name: boolean; fingerprint: string; dir: string; code: string | null; remote?: boolean }
export interface NearbyPeer { id: string; name: string | null; kind: "phone" | "tablet" | "laptop" | "desktop" | null; contact: string | null; contact_key?: string | null; via: string; offline: boolean }
export interface IncomingOffer { id: number; name: string; contact: string | null; code: string; files: { name: string; size: number; mime: string }[]; total: number; preview: boolean; expires_at: number; text?: string | null; link?: string | null }
export interface DropContact { key: string; name: string; device_name: string; renamed: boolean; fingerprint: string; added_at: number; last_seen: number; remote?: boolean; remote_ok?: boolean }
export interface DropBlocked { key: string; name: string; blocked_at: number }
export interface DropHistoryItem { id: number; at: number; peer: string; kind: "files" | "text" | "link"; count: number; files: string[]; exists: boolean }
export interface DropSent { id: number; ok: boolean; error: string | null; code: string | null }

export const drop = {
  status: () => invoke<DropStatus>("drop_status"),
  setVisibility: (mode: DropMode) => invoke<DropStatus>("drop_set_visibility", { mode }),
  browse: (on: boolean) => invoke<{ peers: NearbyPeer[] }>("drop_browse", { on }),
  nearby: () => invoke<{ peers: NearbyPeer[] }>("drop_nearby").then((r) => r.peers),
  addCode: (code: string) => invoke<NearbyPeer>("drop_add_code", { code }),
  send: (peer: string, paths: string[], expire: number | null = null) => invoke<DropSent>("drop_send", { peer, paths, expire }),
  sendToContact: (contact: string, paths: string[], expire: number | null = null) =>
    invoke<DropSent>("drop_send_contact", { contact, paths, expire }),
  cancel: (id: number) => invoke<unknown>("drop_cancel", { id }),
  history: () => invoke<{ items: DropHistoryItem[] }>("drop_history").then((r) => r.items),
  clearHistory: () => invoke<unknown>("drop_history_clear"),
  setRemote: (enabled: boolean) => invoke<DropStatus>("drop_set_remote", { enabled }),
  setContactRemote: (key: string, ok: boolean) => invoke<DropContact>("drop_contact_remote", { key, ok }),
  offers: () => invoke<{ offers: IncomingOffer[] }>("drop_offers").then((r) => r.offers),
  respond: (id: number, accept: boolean, block = false) => invoke<unknown>("drop_respond", { id, accept, block }),
  preview: (id: number) => invoke<{ png: string | null }>("drop_preview", { id }).then((r) => r.png),
  contacts: () => invoke<{ contacts: DropContact[] }>("drop_contacts").then((r) => r.contacts),
  saveContact: (id: number) => invoke<DropContact>("drop_save_contact", { id }),
  removeContact: (key: string) => invoke<unknown>("drop_remove_contact", { key }),
  blocked: () => invoke<{ blocked: DropBlocked[] }>("drop_blocked").then((r) => r.blocked),
  unblock: (key: string) => invoke<unknown>("drop_unblock", { key }),
  setName: (name: string | null) => invoke<DropStatus>("drop_set_name", { name }),
  renameContact: (key: string, alias: string | null) => invoke<DropContact>("drop_rename_contact", { key, alias }),
  openLink: (url: string) => invoke<void>("open_link", { url }),
};

/** Gespiegelter Ordner eines anderen Geräts (Pin), auf Wunsch in beide Richtungen. */
export interface PinInfo {
  id: number;
  origin_name: string | null;
  share: string;
  prefix: string;
  path: string;
  files_ok: number;
  files_pending: number;
  conflicts: number;
  two_way: boolean;
  held_deletes: number;
}

// ---------------------------------------------------------------- Tresor
export interface VaultStatus { exists: boolean; unlocked: boolean; entries: number | null; auto_lock_secs: number; retry_after_secs: number }
export interface VaultEntry { id: string; name: string; size: number; added: number }
export const vault = {
  status: () => invoke<VaultStatus>("vault_status"),
  create: (password: string) => invoke<{ recovery_code: string }>("vault_create", { password }),
  unlock: (password: string) => invoke<VaultStatus>("vault_unlock", { password }),
  recover: (code: string, password: string) => invoke<VaultStatus>("vault_recover", { code, password }),
  lock: () => invoke<unknown>("vault_lock"),
  list: () => invoke<{ entries: VaultEntry[] }>("vault_list").then((r) => r.entries ?? []),
  add: () => invoke<{ message: string }>("vault_add"),
  open: (id: string, name: string) => invoke<unknown>("vault_open", { id, name }),
  export: (id: string) => invoke<{ path: string }>("vault_export", { id }),
  remove: (id: string, name: string) => invoke<unknown>("vault_remove", { id, name }),
};

// ---------------------------------------------------------------- Sicherheit
export interface SecurityReport {
  devices: { node_id: string; name: string; rights: string[]; strong: boolean; online: boolean }[];
  shares: { name: string; root: string; all_devices: boolean }[];
  all_files: boolean;
  links_active: number;
  drop_mode: string;
  vault_exists: boolean;
  vault_unlocked: boolean;
  denied_7d: number;
  relay_public: boolean;
  hints: { level: string; code: string; text: string; name?: string; count?: number }[];
}
export const securityOverview = () => invoke<SecurityReport>("security_overview");
