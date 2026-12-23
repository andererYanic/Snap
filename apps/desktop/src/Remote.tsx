// Dateien eines gekoppelten Geräts („Geräte“ in der Seitenleiste): Ordner aus dessen Katalog.
// Öffnen lädt die Datei in den eigenen Cache (der Dienst prüft die Prüfsumme) und öffnet sie lokal;
// Office-Dateien öffnet OnlyOffice im Standard-Browser. Anlegen/Umbenennen/Papierkorb laufen als
// Fern-Operationen auf dem anderen Gerät (dort rechtegeprüft).
import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { api, errorText, formatDate, humanSize, isCancelled, onDaemonEvent, type RemoteDirPage, type RemoteFile } from "./api";
import { ContextMenu } from "./Explorer";
import { t } from "./i18n";
import { FileGlyph, Icon } from "./icons";

/** `remote:<Gerät>` bzw. `remote:<Gerät>/<Freigabe>/<Ordner …>` */
export function parseRemote(path: string): { device: string; trail: string[] } {
  const rest = path.slice("remote:".length);
  const [device, ...trail] = rest.split("/").filter((x, i) => i === 0 || x.length > 0);
  return { device: device ?? "", trail };
}

export const remotePath = (device: string, trail: string[]) => ["remote:" + device, ...trail].join("/");

const OFFICE = /\.(docx|doc|odt|rtf|txt|xlsx|xls|ods|csv|pptx|ppt|odp)$/i;

type Row = { kind: "dir"; name: string } | { kind: "file"; item: RemoteFile };

export function RemoteExplorer({ path, deviceName, navigate, notify }: {
  path: string;
  deviceName: string;
  navigate: (path: string) => void;
  notify: (text: string, error?: boolean) => void;
}) {
  const { device, trail } = parseRemote(path);
  const share = trail[0]; // undefined an der Geräte-Wurzel (Liste der Freigaben)
  const curDir = trail.slice(1).join("/");
  const [rows, setRows] = useState<Row[] | null>(null);
  const [next, setNext] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [sel, setSel] = useState<string | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; on: Row | null } | null>(null);
  const [naming, setNaming] = useState<{ mode: "mkdir" | "rename"; path: string; initial: string } | null>(null);
  const [reloadKey, setReloadKey] = useState(0);
  const [clip, setClip] = useState<{ mode: "copy" | "cut"; share: string; paths: string[] } | null>(null);
  const [details, setDetails] = useState<Row | null>(null);
  const [linkOf, setLinkOf] = useState<Row | null>(null);
  const gen = useRef(0);
  const coll = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

  const toRows = useCallback(
    (p: RemoteDirPage): Row[] => [
      ...[...p.dirs].sort(coll.compare).map((name): Row => ({ kind: "dir", name })),
      ...[...p.files].sort((a, b) => coll.compare(a.name, b.name)).map((item): Row => ({ kind: "file", item })),
    ],
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [],
  );

  useEffect(() => {
    const g = ++gen.current;
    setRows(null);
    setError(null);
    setSel(null);
    api
      .remoteDir(device, trail[0] ?? null, trail.slice(1).join("/"), null)
      .then((p) => {
        if (g !== gen.current) return;
        setRows(toRows(p));
        setNext(p.next);
      })
      .catch((e) => g === gen.current && setError(errorText(e)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path, reloadKey]);

  const reload = () => setReloadKey((k) => k + 1);

  const more = () => {
    if (!next) return;
    const g = gen.current;
    const after = next;
    setNext(null);
    api
      .remoteDir(device, trail[0] ?? null, trail.slice(1).join("/"), after)
      .then((p) => {
        if (g !== gen.current) return;
        setRows((r) => [...(r ?? []), ...toRows(p)]);
        setNext(p.next);
      })
      .catch((e) => notify(errorText(e), true));
  };

  // Pfad einer Zeile innerhalb der Freigabe (ohne führenden Freigabe-Namen).
  const relOf = (row: Row) => [curDir, row.kind === "dir" ? row.name : row.item.name].filter(Boolean).join("/");

  // „Verschieben“: nach dem Hochladen das lokale Original NUR löschen, wenn der Upload wirklich
  // fertig ist. Bis dahin gemerkte Pfade stehen hier; der Upload-Status kommt per Ereignis.
  // Sicheres Ausfallverhalten: ohne bestätigtes „done“ wird nie gelöscht (dann wie Kopieren).
  const movePending = useRef<Set<string>>(new Set());
  useEffect(() => {
    const subP = onDaemonEvent((ev) => {
      if ((ev as { type: string }).type !== "UploadChanged" || movePending.current.size === 0) return;
      api
        .uploadList()
        .then((r) => {
          for (const row of r.items) {
            if (!movePending.current.has(row.local_path)) continue;
            if (row.state === "done") {
              movePending.current.delete(row.local_path);
              api.trash([row.local_path]).then(() => notify(t("Hochgeladen – das lokale Original ist in den Papierkorb gewandert."))).catch(() => {});
            } else if (row.state === "failed") {
              movePending.current.delete(row.local_path);
              notify(t("Upload fehlgeschlagen – das lokale Original bleibt erhalten."), true);
            }
          }
        })
        .catch(() => {});
    });
    return () => void subP.then((un) => un());
  }, [notify]);

  const sendFiles = async (move: boolean) => {
    if (!share) return;
    try {
      const r = await api.uploadToDevice(device, share, curDir);
      if (r.queued === 0) return;
      if (move) r.paths.forEach((p) => movePending.current.add(p));
      notify(
        move
          ? t("{n} Datei(en) werden verschoben – das Original wird erst nach fertigem Upload lokal gelöscht.", { n: r.queued })
          : t("{n} Datei(en) werden gesendet.", { n: r.queued }),
      );
    } catch (e) {
      if (!isCancelled(e)) notify(errorText(e), true);
    }
  };

  const opError = (e: unknown) => {
    const code = (e as { code?: string })?.code;
    if (code === "PermissionDenied") {
      notify(
        t("Dazu fehlt diesem Gerät das Recht. Auf „{name}“ unter „Geräte“ „Dateien ändern“ bzw. „Löschen“ erlauben.", { name: deviceName }),
        true,
      );
    } else if (!isCancelled(e)) {
      notify(errorText(e), true);
    }
  };

  const openOffice = async (item: RemoteFile) => {
    if (!share) return;
    setBusy(item.hash);
    try {
      await api.remoteOffice(device, share, relOf({ kind: "file", item }), true);
      notify(t("„{name}“ wird in OnlyOffice im Browser geöffnet.", { name: item.name }));
    } catch (e) {
      if (!isCancelled(e)) notify(errorText(e), true);
    } finally {
      setBusy(null);
    }
  };

  const open = async (row: Row) => {
    if (row.kind === "dir") {
      navigate(remotePath(device, [...trail, row.name]));
      return;
    }
    if (share && OFFICE.test(row.item.name)) {
      void openOffice(row.item);
      return;
    }
    setBusy(row.item.hash);
    try {
      const r = await api.remoteOpen(row.item.hash, row.item.name);
      if (r.job_id !== undefined && !r.path) {
        notify(t("{device} ist gerade nicht erreichbar – die Datei wird geladen, sobald es wieder da ist.", { device: deviceName }));
      }
    } catch (e) {
      if (!isCancelled(e)) notify(errorText(e), true);
    } finally {
      setBusy(null);
    }
  };

  const submitName = async (value: string) => {
    const name = value.trim();
    const n = naming;
    setNaming(null);
    if (!n || !name || !share) return;
    try {
      if (n.mode === "mkdir") {
        await api.remoteMkdir(device, share, n.path, name);
        notify(t("Ordner „{name}“ wird auf {device} angelegt.", { name, device: deviceName }));
      } else {
        await api.remoteRename(device, share, n.path, name);
        notify(t("Wird auf {device} umbenannt.", { device: deviceName }));
      }
      setTimeout(reload, 700);
    } catch (e) {
      opError(e);
    }
  };

  const trashRow = async (row: Row) => {
    if (!share) return;
    try {
      await api.remoteTrash(device, share, relOf(row));
      notify(t("In den Papierkorb auf {device} verschoben.", { device: deviceName }));
      setTimeout(reload, 700);
    } catch (e) {
      opError(e);
    }
  };

  const runRemote = async (job: Promise<unknown>, done: string) => {
    try {
      await job;
      notify(done);
      setTimeout(reload, 700);
    } catch (e) {
      opError(e);
    }
  };

  // Kopieren/Verschieben innerhalb derselben Freigabe über die geprüften Fern-Operationen.
  const toClip = (mode: "copy" | "cut", row: Row) => share && setClip({ mode, share, paths: [relOf(row)] });
  const paste = () => {
    if (!clip || !share || clip.share !== share) return;
    if (clip.mode === "copy") {
      void runRemote(api.remoteCopy(device, share, clip.paths, curDir), t("Wird auf {device} kopiert.", { device: deviceName }));
    } else {
      void runRemote(api.remoteMove(device, share, clip.paths, curDir), t("Wird auf {device} verschoben.", { device: deviceName }));
      setClip(null);
    }
  };
  const duplicate = (row: Row) =>
    share && void runRemote(api.remoteCopy(device, share, [relOf(row)], curDir), t("Kopie wird auf {device} erstellt.", { device: deviceName }));
  const purgeRow = (row: Row) =>
    share && void runRemote(api.remotePurge(device, share, [relOf(row)]), t("Auf {device} endgültig gelöscht.", { device: deviceName }));
  // Neue Datei direkt auf dem Server: lokal leer erzeugen und hochladen (Kern vergibt „(2)“ bei Namensgleichheit).
  const createNew = (kind: "txt" | "docx" | "xlsx" | "pptx", name: string) =>
    share && void runRemote(api.createOnDevice(device, share, curDir, name, kind), t("„{name}“ wird auf {device} angelegt.", { name, device: deviceName }));

  const crumbs = [deviceName, ...trail];
  return (
    <>
      <div className="toolbar">
        <button className="iconbtn" disabled={trail.length === 0} onClick={() => navigate(remotePath(device, trail.slice(0, -1)))} title={t("Nach oben")}>
          <Icon.up />
        </button>
        <button
          className="iconbtn"
          disabled={!share}
          onClick={() => setNaming({ mode: "mkdir", path: curDir, initial: t("Neuer Ordner") })}
          title={share ? t("Neuer Ordner") : t("Zum Anlegen zuerst eine Freigabe öffnen")}
        >
          <Icon.newfolder />
        </button>
        <button
          className="iconbtn"
          disabled={!share}
          onClick={() => void sendFiles(false)}
          title={share ? t("Auf Gerät senden (kopieren) …") : t("Zum Senden zuerst eine Freigabe öffnen")}
        >
          <Icon.devices />
        </button>
        <button
          className="iconbtn"
          disabled={!share}
          onClick={() => void sendFiles(true)}
          title={share ? t("Auf Gerät verschieben (Original nach Upload in den Papierkorb) …") : t("Zum Senden zuerst eine Freigabe öffnen")}
        >
          <Icon.cut />
        </button>
        <button className="iconbtn" onClick={reload} title={t("Aktualisieren")}>
          <Icon.refresh />
        </button>
        <div className="crumbs">
          {crumbs.map((c, i) => (
            <span key={i}>
              {i > 0 && <span className="crumbsep">›</span>}
              <button className="crumb" onClick={() => navigate(remotePath(device, trail.slice(0, i)))}>{c}</button>
            </span>
          ))}
        </div>
      </div>
      <div
        className="view"
        tabIndex={0}
        onContextMenu={(e) => {
          // Rechtsklick auf leere Fläche: Menü ohne Zeile (nur wenn in einer Freigabe).
          if (e.target === e.currentTarget && share) {
            e.preventDefault();
            setMenu({ x: e.clientX, y: e.clientY, on: null });
          }
        }}
      >
        {error ? (
          <div className="empty"><div><div className="big">{t("Ordner nicht lesbar")}</div>{error}</div></div>
        ) : rows === null ? (
          <div className="empty"><div>{t("Lädt …")}</div></div>
        ) : rows.length === 0 ? (
          <div className="empty">
            <div>
              <div className="big">{trail.length === 0 ? t("{device} teilt noch nichts mit diesem Gerät", { device: deviceName }) : t("Dieser Ordner ist leer")}</div>
              {trail.length === 0 && t("Auf dem anderen Gerät unter „Geräte“ Ordner freigeben oder Vollzugriff erlauben.")}
            </div>
          </div>
        ) : (
          <table className="details">
            <colgroup><col style={{ width: "60%" }} /><col style={{ width: "25%" }} /><col style={{ width: "15%" }} /></colgroup>
            <thead>
              <tr><th>{t("Name")}</th><th>{t("Geändert")}</th><th>{t("Größe")}</th></tr>
            </thead>
            <tbody>
              {rows.map((r) => {
                const key = r.kind === "dir" ? "d:" + r.name : r.item.hash + r.item.name;
                return (
                  <tr
                    key={key}
                    className={`row${sel === key ? " sel" : ""}${r.kind === "file" && busy === r.item.hash ? " busy" : ""}`}
                    onClick={() => setSel(key)}
                    onDoubleClick={() => open(r)}
                    onKeyDown={(e) => e.key === "Enter" && open(r)}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      setSel(key);
                      setMenu({ x: e.clientX, y: e.clientY, on: r });
                    }}
                    tabIndex={0}
                  >
                    <td className="name">
                      <div className="namecell">
                        <FileGlyph name={r.kind === "dir" ? r.name : r.item.name} dir={r.kind === "dir"} />
                        <span className="fname">{r.kind === "dir" ? r.name : r.item.name}</span>
                      </div>
                    </td>
                    <td>{r.kind === "file" ? formatDate(r.item.created_at) : ""}</td>
                    <td>{r.kind === "file" ? humanSize(r.item.size) : ""}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        )}
        {next && (
          <div className="more"><button className="btn" onClick={more}>{t("Mehr laden")}</button></div>
        )}
      </div>
      <div className="statusbar">
        <span>{rows ? (rows.length === 1 ? t("1 Element") : t("{n} Elemente", { n: rows.length })) : ""}</span>
        <span className="spacer" />
        {busy && <span>{t("Wird geladen …")}</span>}
      </div>

      {menu && (
        <ContextMenu x={menu.x} y={menu.y} onClose={() => setMenu(null)}>
          {menu.on ? (
            <>
              {menu.on.kind === "file" && share && OFFICE.test(menu.on.item.name) && (
                <button onClick={() => void openOffice((menu.on as { item: RemoteFile }).item)}>
                  <Icon.documents /> {t("Mit OnlyOffice öffnen")}
                </button>
              )}
              <button onClick={() => void open(menu.on!)}>
                <Icon.open /> {menu.on.kind === "dir" ? t("Öffnen") : t("Herunterladen und öffnen")}
              </button>
              {share && (
                <>
                  <hr />
                  <button
                    onClick={() =>
                      setNaming({
                        mode: "rename",
                        path: relOf(menu.on!),
                        initial: menu.on!.kind === "dir" ? menu.on!.name : menu.on!.item.name,
                      })
                    }
                  >
                    <Icon.rename /> {t("Umbenennen")}
                  </button>
                  <button onClick={() => toClip("copy", menu.on!)}><Icon.copy /> {t("Kopieren")}</button>
                  <button onClick={() => toClip("cut", menu.on!)}><Icon.cut /> {t("Ausschneiden")}</button>
                  <button onClick={() => duplicate(menu.on!)}><Icon.copy /> {t("Kopie erstellen")}</button>
                  {clip && clip.share === share && <button onClick={paste}><Icon.paste /> {t("Einfügen")}</button>}
                  {menu.on.kind === "file" && <button onClick={() => setLinkOf(menu.on)}><Icon.link /> {t("Link erstellen …")}</button>}
                  <button onClick={() => setDetails(menu.on)}><Icon.eye /> {t("Details …")}</button>
                  <hr />
                  <button onClick={() => void trashRow(menu.on!)}><Icon.trash /> {t("In den Papierkorb")}</button>
                  <button className="danger" onClick={() => purgeRow(menu.on!)}><Icon.trash /> {t("Endgültig löschen")}</button>
                </>
              )}
            </>
          ) : (
            <>
              <button onClick={() => setNaming({ mode: "mkdir", path: curDir, initial: t("Neuer Ordner") })}>
                <Icon.newfolder /> {t("Neuer Ordner")}
              </button>
              <button onClick={() => createNew("txt", `${t("Neue Textdatei")}.txt`)}><Icon.documents /> {t("Neue Textdatei")}</button>
              <button onClick={() => createNew("docx", `${t("Neues Dokument")}.docx`)}><Icon.documents /> {t("Neues Dokument (Word)")}</button>
              <button onClick={() => createNew("xlsx", `${t("Neue Tabelle")}.xlsx`)}><Icon.documents /> {t("Neue Tabelle (Excel)")}</button>
              <button onClick={() => createNew("pptx", `${t("Neue Präsentation")}.pptx`)}><Icon.documents /> {t("Neue Präsentation (PowerPoint)")}</button>
              {clip && share && clip.share === share && <button onClick={paste}><Icon.paste /> {t("Einfügen")}</button>}
            </>
          )}
        </ContextMenu>
      )}

      {details && createPortal(
        <div className="overlay dim" onClick={() => setDetails(null)} onKeyDown={(e) => e.key === "Escape" && setDetails(null)} tabIndex={-1}>
          <div className="dialog" onClick={(e) => e.stopPropagation()}>
            <h2>{t("Details")}</h2>
            <p className="strong">{details.kind === "dir" ? details.name : details.item.name}</p>
            <div className="list">
              <div className="line setting"><span className="muted small" style={{ minWidth: 120 }}>{t("Typ")}</span><span className="grow">{details.kind === "dir" ? t("Ordner") : t("Datei")}</span></div>
              {details.kind === "file" && (
                <>
                  <div className="line setting"><span className="muted small" style={{ minWidth: 120 }}>{t("Größe")}</span><span className="grow">{humanSize(details.item.size)}</span></div>
                  <div className="line setting"><span className="muted small" style={{ minWidth: 120 }}>{t("Erstellt")}</span><span className="grow">{formatDate(details.item.created_at)}</span></div>
                </>
              )}
              <div className="line setting"><span className="muted small" style={{ minWidth: 120 }}>{t("Gerät")}</span><span className="grow">{deviceName}</span></div>
              <div className="line setting"><span className="muted small" style={{ minWidth: 120 }}>{t("Pfad")}</span><span className="grow" style={{ userSelect: "text", wordBreak: "break-all" }}>{[share, relOf(details)].filter(Boolean).join("/")}</span></div>
            </div>
            <div className="line"><span className="grow" /><button className="btn primary" onClick={() => setDetails(null)}>{t("Schließen")}</button></div>
          </div>
        </div>,
        document.body,
      )}

      {linkOf && share && createPortal(
        <RemoteLinkDialog
          device={device}
          share={share}
          path={relOf(linkOf)}
          name={linkOf.kind === "dir" ? linkOf.name : linkOf.item.name}
          notify={notify}
          onClose={() => setLinkOf(null)}
        />,
        document.body,
      )}

      {naming && createPortal(
        <NameDialog
          title={naming.mode === "mkdir" ? t("Neuer Ordner") : t("Umbenennen")}
          initial={naming.initial}
          submitLabel={naming.mode === "mkdir" ? t("Anlegen") : t("Umbenennen")}
          onSubmit={submitName}
          onClose={() => setNaming(null)}
        />,
        document.body,
      )}
    </>
  );
}

function NameDialog({ title, initial, submitLabel, onSubmit, onClose }: {
  title: string;
  initial: string;
  submitLabel: string;
  onSubmit: (value: string) => void;
  onClose: () => void;
}) {
  const [value, setValue] = useState(initial);
  return (
    <div className="overlay dim" onKeyDown={(e) => e.key === "Escape" && onClose()} tabIndex={-1}>
      <div className="dialog" role="dialog" aria-label={title}>
        <div className="strong">{title}</div>
        <input
          className="field"
          autoFocus
          value={value}
          onChange={(e) => setValue(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && value.trim()) onSubmit(value);
          }}
          onFocus={(e) => e.currentTarget.select()}
        />
        <div className="line">
          <span className="grow" />
          <button className="btn" onClick={onClose}>{t("Abbrechen")}</button>
          <button className="btn primary" disabled={!value.trim()} onClick={() => onSubmit(value)}>{submitLabel}</button>
        </div>
      </div>
    </div>
  );
}

// Öffentlichen Freigabe-Link für eine Serverdatei erstellen (Dialog wie lokal; das Zielgerät
// erzeugt den Link mit seinen eigenen Zugangsdaten).
function RemoteLinkDialog({ device, share, path, name, notify, onClose }: {
  device: string;
  share: string;
  path: string;
  name: string;
  notify: (text: string, error?: boolean) => void;
  onClose: () => void;
}) {
  const [days, setDays] = useState("7");
  const [max, setMax] = useState("");
  const [pw, setPw] = useState("");
  const [busy, setBusy] = useState(false);
  const [url, setUrl] = useState<string | null>(null);
  const d = Number(days);
  const m = max.trim() === "" ? null : Number(max);
  const valid = Number.isInteger(d) && d >= 1 && d <= 365 && (m === null || (Number.isInteger(m) && m >= 1 && m <= 10000)) && (pw === "" || pw.length >= 8);
  const create = () => {
    setBusy(true);
    api
      .remoteLinkCreate(device, share, path, d, m, pw || null)
      .then((l) => {
        setUrl(l.url);
        navigator.clipboard?.writeText(l.url).catch(() => {});
        notify(t("Link erstellt und kopiert."));
      })
      .catch((e) => { if (!isCancelled(e)) notify(errorText(e), true); })
      .finally(() => setBusy(false));
  };
  return (
    <div className="overlay dim" onClick={onClose} onKeyDown={(e) => e.key === "Escape" && onClose()} tabIndex={-1}>
      <div className="dialog" onClick={(e) => e.stopPropagation()}>
        <h2>{t("Link erstellen")}</h2>
        <p className="strong">{name}</p>
        {url ? (
          <>
            <input className="field" readOnly value={url} onFocus={(e) => e.target.select()} />
            <div className="line">
              <span className="muted small grow">{t("Der Link wurde kopiert. Wer ihn hat, kann die Datei herunterladen.")}</span>
              <button className="btn primary" onClick={onClose}>{t("Fertig")}</button>
            </div>
          </>
        ) : (
          <>
            <div className="form">
              <label>{t("Gültig (Tage)")}<input className="field num" value={days} onChange={(e) => setDays(e.target.value)} /></label>
              <label>{t("Höchstens Downloads (leer = unbegrenzt)")}<input className="field num" value={max} onChange={(e) => setMax(e.target.value)} /></label>
              <label>{t("Passwort (optional, mindestens 8 Zeichen)")}<input className="field" type="password" value={pw} onChange={(e) => setPw(e.target.value)} autoComplete="new-password" /></label>
            </div>
            <div className="line">
              <span className="grow" />
              <button className="btn" onClick={onClose}>{t("Abbrechen")}</button>
              <button className="btn primary" disabled={!valid || busy} onClick={create}>{busy ? t("Erstellt …") : t("Erstellen")}</button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
