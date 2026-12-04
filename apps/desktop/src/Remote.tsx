// Dateien eines gekoppelten Geräts (Seitenleiste „Geräte“): Ordner aus dessen Katalog, Öffnen lädt
// die Datei in den eigenen Cache (der Dienst prüft die Prüfsumme) und öffnet sie lokal.
import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorText, formatDate, humanSize, isCancelled, type RemoteDirPage, type RemoteFile } from "./api";
import { t } from "./i18n";
import { FileGlyph, Icon } from "./icons";

/** `remote:<Gerät>` bzw. `remote:<Gerät>/<Freigabe>/<Ordner …>` */
export function parseRemote(path: string): { device: string; trail: string[] } {
  const rest = path.slice("remote:".length);
  const [device, ...trail] = rest.split("/").filter((x, i) => i === 0 || x.length > 0);
  return { device: device ?? "", trail };
}

export const remotePath = (device: string, trail: string[]) => ["remote:" + device, ...trail].join("/");

type Row = { kind: "dir"; name: string } | { kind: "file"; item: RemoteFile };

export function RemoteExplorer({ path, deviceName, navigate, notify }: {
  path: string;
  deviceName: string;
  navigate: (path: string) => void;
  notify: (text: string, error?: boolean) => void;
}) {
  const { device, trail } = parseRemote(path);
  const [rows, setRows] = useState<Row[] | null>(null);
  const [next, setNext] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [sel, setSel] = useState<string | null>(null);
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
  }, [path]);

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

  const open = async (row: Row) => {
    if (row.kind === "dir") {
      navigate(remotePath(device, [...trail, row.name]));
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

  const crumbs = [deviceName, ...trail];
  return (
    <>
      <div className="toolbar">
        <button className="iconbtn" disabled={trail.length === 0} onClick={() => navigate(remotePath(device, trail.slice(0, -1)))} title={t("Nach oben")}>
          <Icon.up />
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
      <div className="view" tabIndex={0}>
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
    </>
  );
}
