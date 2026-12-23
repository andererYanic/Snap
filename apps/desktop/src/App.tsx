import { t } from "./i18n";
import { useCallback, useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api, baseName, errorText, onDaemonEvent, onDaemonStatus, type DaemonEvent, type Place } from "./api";
import { Icon } from "./icons";
import Explorer from "./Explorer";
import Photos from "./Photos";
import { Backups, Devices, SettingsPage } from "./Pages";
import { LinksPage, StoragePage } from "./Tools";
import Invoices from "./Invoices";
import Recent from "./Recent";
import Activity from "./Activity";
import * as favStore from "./places";
import { DropPage, OfferDialog } from "./Drop";
import { drop, type IncomingOffer, api3, type Device } from "./api";
import { startAlarm } from "./ring";
import { VaultPage } from "./Vault";
import { SecurityPage } from "./Security";
import { parseRemote, RemoteExplorer, remotePath } from "./Remote";

/** Ein Tab: Ordner (mit Verlauf), Suche, Fotos oder Papierkorb. */
export interface Tab {
  id: number;
  kind: "folder" | "photos" | "trash" | "devices" | "backups" | "settings" | "links" | "storage" | "drop" | "vault" | "security" | "remote" | "invoice" | "recent" | "activity";
  path: string;
  history: string[];
  index: number;
}

export interface Clipboard {
  mode: "copy" | "cut";
  paths: string[];
}

export interface Toast {
  text: string;
  error?: boolean;
  /** Eine Aktion im Hinweis, z. B. „Als Kontakt speichern“. */
  action?: { label: string; run: () => void };
}

let nextId = 1;
export const newTab = (kind: Tab["kind"], path: string): Tab => ({ id: nextId++, kind, path, history: [path], index: 0 });

/** Namen der gekoppelten Geräte (für Tab-Titel der Geräte-Ansicht). */
const deviceNames = new Map<string, string>();

function remoteTitle(path: string): string {
  const { device, trail } = parseRemote(path);
  return trail.length > 0 ? trail[trail.length - 1] : deviceNames.get(device) ?? t("Gerät");
}

function tabTitle(tb: Tab, home: string): string {
  if (tb.kind === "photos") return t("Fotos");
  if (tb.kind === "trash") return t("Papierkorb");
  if (tb.kind === "devices") return t("Geräte");
  if (tb.kind === "backups") return t("Sicherungen");
  if (tb.kind === "settings") return t("Einstellungen");
  if (tb.kind === "links") return t("Freigabelinks");
  if (tb.kind === "invoice") return t("Rechnungen");
  if (tb.kind === "recent") return t("Zuletzt verwendet");
  if (tb.kind === "activity") return t("Aktivität");
  if (tb.kind === "vault") return t("Tresor");
  if (tb.kind === "security") return t("Sicherheit");
  if (tb.kind === "drop") return t("Snap Drop");
  if (tb.kind === "remote") return remoteTitle(tb.path);
  if (tb.kind === "storage") return `${t("Speicher")}: ${baseName(tb.path)}`;
  if (tb.path === home) return t("Persönlicher Ordner");
  return baseName(tb.path);
}

export default function App() {
  const [up, setUp] = useState<boolean | null>(null);
  const [places, setPlaces] = useState<Place[]>([]);
  const [tabs, setTabs] = useState<Tab[]>([]);
  const [active, setActive] = useState(0);
  const [clip, setClip] = useState<Clipboard | null>(null);
  const [toast, setToast] = useState<Toast | null>(null);
  const [events, setEvents] = useState<DaemonEvent | null>(null);
  const [starting, setStarting] = useState(false);
  const [incoming, setIncoming] = useState<IncomingOffer | null>(null);
  // Gekoppelte Geräte für die Seitenleiste (mit Erreichbarkeit)
  const [devices, setDevices] = useState<Device[]>([]);
  // Gerät finden: wer gerade klingeln lässt, und wie der Ton zu stoppen ist
  const [ringing, setRinging] = useState<string | null>(null);
  const stopAlarm = useRef<(() => void) | null>(null);
  const toastTimer = useRef<number>(0);
  const home = places.find((p) => p.kind === "home")?.path ?? "/";

  const notify = useCallback((t: Toast) => {
    setToast(t);
    window.clearTimeout(toastTimer.current);
    toastTimer.current = window.setTimeout(() => setToast(null), t.error ? 7000 : t.action ? 9000 : 3500);
  }, []);

  // Snap Drop: eingehende Angebote und Ergebnisse
  useEffect(() => {
    if (!events) return;
    const ev = events as Record<string, any>;
    if (ev.type === "DropOffer") {
      drop.offers().then((list) => setIncoming((cur) => cur ?? list.find((o) => o.id === ev.id) ?? null)).catch(() => {});
    } else if (ev.type === "DropOfferClosed") {
      setIncoming((cur) => {
        if (cur?.id === ev.id) {
          notify({ text: t("Das Angebot wurde zurückgezogen.") });
          return null;
        }
        return cur;
      });
    } else if (ev.type === "DropFinished") {
      const n: number = (ev.files ?? []).length;
      const save = ev.can_save_contact
        ? { label: t("Als Kontakt speichern"), run: () => drop.saveContact(ev.id).then((c) => notify({ text: t("{name} ist jetzt ein Kontakt.", { name: c.name }) })).catch((e) => notify({ text: errorText(e), error: true })) }
        : undefined;
      if (ev.incoming && ev.ok && ev.text) {
        // Text in die Zwischenablage; Links lassen sich direkt öffnen
        navigator.clipboard.writeText(ev.text).catch(() => {});
        const link: string | null = ev.link ?? null;
        notify(
          link
            ? { text: t("Link von {name} – in die Zwischenablage kopiert.", { name: ev.peer }), action: { label: t("Öffnen"), run: () => { drop.openLink(link).catch((e) => notify({ text: errorText(e), error: true })); } } }
            : { text: t("Text von {name} in die Zwischenablage kopiert.", { name: ev.peer }), action: save },
        );
        return;
      }
      if (ev.incoming && !ev.ok) notify({ text: t("Empfang fehlgeschlagen: {error}", { error: ev.error ?? "" }), error: true });
      else if (ev.incoming) notify({ text: t("{files} von {name} gespeichert.", { files: n === 1 ? t("1 Datei") : t("{n} Dateien", { n }), name: ev.peer }), action: save });
      else if (ev.ok) notify({ text: t("An {name} gesendet.", { name: ev.peer }), action: save });
    } else if (ev.type === "PairConfirm") {
      api.pairConfirmPrompt(String(ev.name), String(ev.code)).catch(() => {});
    } else if (ev.type === "SyncHeld") {
      // Zwei-Wege-Sync: viele Löschungen auf einmal nie ungefragt (Rückfrage im nativen Dialog)
      api.pinDeletesPrompt(Number(ev.pin_id), String(ev.share), Number(ev.deletes)).catch(() => {});
    } else if (ev.type === "Ring") {
      stopAlarm.current?.();
      stopAlarm.current = null;
      const secs = Number(ev.secs) || 0;
      if (secs > 0) {
        stopAlarm.current = startAlarm(Math.min(secs, 60));
        setRinging(String(ev.name));
        const name = String(ev.name);
        window.setTimeout(() => setRinging((cur) => (cur === name ? null : cur)), Math.min(secs, 60) * 1000);
        getCurrentWindow().setFocus().catch(() => {});
      } else {
        setRinging(null);
      }
    } else if (ev.type === "ClipboardReceived") {
      navigator.clipboard.writeText(String(ev.text)).catch(() => {});
      notify({ text: t("Zwischenablage von „{name}“ übernommen.", { name: ev.name }) });
    } else if (ev.type === "DeviceUnpairedByPeer") {
      notify({ text: t("„{name}“ hat die Kopplung aufgehoben. Seine Dateien sind hier nicht mehr verfügbar.", { name: ev.name }) });
    }
  }, [events, notify]);

  // Zwischenablage: beim Start bereitgehaltene übernehmen (den automatischen Abgleich mit allen
  // Geräten übernimmt der Dienst, auch bei geschlossenem Fenster)
  useEffect(() => {
    if (!up) return;
    api
      .clipboardPending()
      .then((p) => {
        if (p.text) {
          navigator.clipboard.writeText(p.text).catch(() => {});
          notify({ text: t("Zwischenablage von „{name}“ übernommen.", { name: p.name ?? "" }) });
        }
      })
      .catch(() => {});
  }, [up, notify]);

  // Dienststatus und Ereignisse
  useEffect(() => {
    const subs = [onDaemonStatus(setUp), onDaemonEvent(setEvents)];
    api.places().then(setPlaces).catch(() => {});
    api.places()
      .then(() => api.listDir("/", false))
      .then(() => setUp(true))
      .catch((e) => setUp(e?.code === "DaemonDown" ? false : true));
    return () => subs.forEach((p) => p.then((f) => f()));
  }, []);

  useEffect(() => {
    if (tabs.length === 0 && places.length > 0) setTabs([newTab("folder", home)]);
  }, [places, home, tabs.length]);

  // Geräte laden: beim Start, bei Kopplungs-Ereignissen und alle 30 s (Erreichbarkeit)
  const loadDevices = useCallback(() => {
    api3
      .devices()
      .then((r) => {
        const list = r.devices ?? [];
        list.forEach((d) => deviceNames.set(d.node_id, d.name));
        setDevices(list);
      })
      .catch(() => {});
  }, []);
  useEffect(() => {
    if (!up) return;
    loadDevices();
    const id = window.setInterval(loadDevices, 30_000);
    return () => window.clearInterval(id);
  }, [up, loadDevices]);
  useEffect(() => {
    const ty = (events as { type?: string } | null)?.type ?? "";
    if (/^(Pair|Device|Peer)/.test(ty)) loadDevices();
  }, [events, loadDevices]);

  const tab = tabs[Math.min(active, tabs.length - 1)];

  const updateTab = useCallback((id: number, f: (t: Tab) => Tab) => {
    setTabs((ts) => ts.map((t) => (t.id === id ? f(t) : t)));
  }, []);

  /** Navigation im aktuellen Tab (mit Verlauf). */
  const navigate = useCallback(
    (kind: Tab["kind"], path: string) => {
      if (!tab) return;
      updateTab(tab.id, (t) => {
        if (t.kind === kind && t.path === path) return t;
        const history = [...t.history.slice(0, t.index + 1), path];
        return { ...t, kind, path, history, index: history.length - 1 };
      });
    },
    [tab, updateTab],
  );

  const openTab = useCallback((kind: Tab["kind"], path: string) => {
    setTabs((ts) => {
      setActive(ts.length);
      return [...ts, newTab(kind, path)];
    });
  }, []);

  const closeTab = useCallback(
    (i: number) => {
      setTabs((ts) => {
        if (ts.length === 1) {
          getCurrentWindow().close();
          return ts;
        }
        const n = ts.filter((_, j) => j !== i);
        setActive((a) => Math.max(0, a > i || a === n.length ? a - 1 : a));
        return n;
      });
    },
    [],
  );

  // Tastenkürzel für Tabs
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey && e.key.toLowerCase() === "t") {
        e.preventDefault();
        openTab("folder", tab?.kind === "folder" ? tab.path : home);
      } else if (e.ctrlKey && e.key.toLowerCase() === "w") {
        e.preventDefault();
        closeTab(active);
      } else if (e.ctrlKey && e.key === "Tab") {
        e.preventDefault();
        setActive((a) => (a + (e.shiftKey ? tabs.length - 1 : 1)) % tabs.length);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [openTab, closeTab, active, tab, home, tabs.length]);

  const win = getCurrentWindow();

  if (up === false) {
    return (
      <div className="app">
        <TitleBar win={win}>{null}</TitleBar>
        <div className="body center">
          <div className="card">
            <Icon.drive size={36} />
            <h2>{t("Der Snap-Dienst läuft nicht")}</h2>
            <p>
              Der Dienst hält Index, Sicherungen und Verbindungen zu deinen Geräten im Hintergrund aktuell –
              auch wenn dieses Fenster geschlossen ist.
            </p>
            <button
              className="btn primary"
              disabled={starting}
              onClick={() => {
                setStarting(true);
                api.startDaemon()
                  .then(() => setUp(true))
                  .catch((e) => notify({ text: errorText(e), error: true }))
                  .finally(() => setStarting(false));
              }}
            >
              {starting ? t("Startet …") : t("Dienst starten")}
            </button>
          </div>
        </div>
        {toast && <div className={`toast${toast.error ? " err" : ""}`}>{toast.text}</div>}
      </div>
    );
  }

  return (
    <div className="app">
      <TitleBar win={win}>
        <div className="tabs">
          {tabs.map((tb, i) => (
            <div
              key={tb.id}
              className={`tab${i === active ? " active" : ""}`}
              onMouseDown={(e) => {
                if (e.button === 1) closeTab(i);
                else setActive(i);
              }}
              title={tb.kind === "folder" ? tb.path : undefined}
            >
              {(() => {
                const I = { photos: Icon.photos, trash: Icon.bin, devices: Icon.devices, backups: Icon.backup, settings: Icon.settings, links: Icon.link, invoice: Icon.documents, recent: Icon.clock, activity: Icon.clock, storage: Icon.chart, drop: Icon.nearby, vault: Icon.vault, security: Icon.shield, remote: Icon.devices, folder: Icon.home }[tb.kind];
                return <I />;
              })()}
              <span className="label">{tabTitle(tb, home)}</span>
              <button
                className="close"
                onMouseDown={(e) => e.stopPropagation()}
                onClick={() => closeTab(i)}
                aria-label={t("Tab schließen")}
              >
                <Icon.close size={12} />
              </button>
            </div>
          ))}
        </div>
        <button className="newtab" onClick={() => openTab("folder", home)} title={t("Neuer Tab (Strg+T)")}>
          <Icon.plus />
        </button>
      </TitleBar>
      <div className="body">
        <Sidebar places={places} devices={devices} tab={tab} onGo={navigate} />
        <div className="main">
          {tab?.kind === "photos" ? (
            <Photos notify={notify} />
          ) : tab?.kind === "devices" ? (
            <Devices notify={notify} />
          ) : tab?.kind === "backups" ? (
            <Backups notify={notify} />
          ) : tab?.kind === "settings" ? (
            <SettingsPage notify={notify} />
          ) : tab?.kind === "links" ? (
            <LinksPage notify={notify} />
          ) : tab?.kind === "invoice" ? (
            <Invoices notify={notify} />
          ) : tab?.kind === "recent" ? (
            <Recent onFolder={(p) => navigate("folder", p)} notify={notify} />
          ) : tab?.kind === "activity" ? (
            <Activity />
          ) : tab?.kind === "security" ? (
            <SecurityPage notify={notify} />
          ) : tab?.kind === "vault" ? (
            <VaultPage notify={notify} />
          ) : tab?.kind === "drop" ? (
            <DropPage notify={notify} />
          ) : tab?.kind === "remote" ? (
            <RemoteExplorer
              key={tab.id}
              path={tab.path}
              deviceName={deviceNames.get(parseRemote(tab.path).device) ?? t("Gerät")}
              navigate={(p) => navigate("remote", p)}
              notify={(text, error) => notify({ text, error })}
            />
          ) : tab?.kind === "storage" ? (
            <StoragePage key={tab.path} path={tab.path} notify={notify} onOpen={(dir) => updateTab(tab.id, (x) => ({ ...x, path: dir }))} />
          ) : tab ? (
            <Explorer
              key={tab.id}
              tab={tab}
              home={home}
              event={events}
              clip={clip}
              setClip={setClip}
              notify={notify}
              navigate={navigate}
              openTab={openTab}
              go={(delta) =>
                updateTab(tab.id, (t) => {
                  const index = Math.max(0, Math.min(t.history.length - 1, t.index + delta));
                  const path = t.history[index];
                  const special = path.startsWith("remote:") ? "remote" : path.endsWith(":") ? (path.slice(0, -1) as Tab["kind"]) : "folder";
                  return { ...t, index, path, kind: special };
                })
              }
            />
          ) : null}
        </div>
      </div>
      {toast && (
        <div className={`toast${toast.error ? " err" : ""}`}>
          <span>{toast.text}</span>
          {toast.action && (
            <button className="toastbtn" onClick={() => { toast.action?.run(); setToast(null); }}>{toast.action.label}</button>
          )}
        </div>
      )}
      {incoming && <OfferDialog offer={incoming} onDone={() => setIncoming(null)} />}
      {ringing && (
        <div className="overlay dim">
          <div className="dialog" role="alertdialog" aria-label={t("Gerät finden")}>
            <div className="strong">{t("Gerät finden")}</div>
            <p>{t("„{name}“ lässt dieses Gerät klingeln.", { name: ringing })}</p>
            <div className="line">
              <span className="grow" />
              <button
                className="btn primary"
                autoFocus
                onClick={() => {
                  stopAlarm.current?.();
                  stopAlarm.current = null;
                  setRinging(null);
                  api.ringStop().catch(() => {});
                }}
              >
                {t("Stopp")}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

function TitleBar({ win, children }: { win: ReturnType<typeof getCurrentWindow>; children: React.ReactNode }) {
  return (
    <div className="titlebar" onDoubleClick={(e) => e.target === e.currentTarget && win.toggleMaximize()}>
      {children}
      <div className="drag" data-tauri-drag-region onDoubleClick={() => win.toggleMaximize()} />
      <div className="winbtns">
        <button onClick={() => win.minimize()} aria-label={t("Minimieren")}><Icon.min /></button>
        <button onClick={() => win.toggleMaximize()} aria-label={t("Maximieren")}><Icon.max size={14} /></button>
        <button className="closewin" onClick={() => win.close()} aria-label={t("Schließen")}><Icon.close /></button>
      </div>
    </div>
  );
}

function Sidebar({ places, devices, tab, onGo }: { places: Place[]; devices: Device[]; tab?: Tab; onGo: (k: Tab["kind"], p: string) => void }) {
  const is = (kind: Tab["kind"], path: string) => tab?.kind === kind && (kind !== "folder" || tab.path === path);
  const onDevice = (id: string) => tab?.kind === "remote" && parseRemote(tab.path).device === id;
  const [favs, setFavs] = useState<favStore.Place[]>([]);
  useEffect(() => {
    const load = () => favStore.favorites().then(setFavs);
    load();
    return favStore.subscribe(load);
  }, []);
  const openFav = (p: favStore.Place) => {
    if (p.dir) {
      onGo("folder", p.path);
    } else {
      favStore.noteOpened(p);
      api.open(p.path).catch(() => {});
    }
  };
  return (
    <nav className="sidebar">
      {places.map((p) => {
        const I = Icon[p.kind] ?? Icon.home;
        return (
          <button key={p.path} className={`navitem${is("folder", p.path) ? " active" : ""}`} onClick={() => onGo("folder", p.path)}>
            <I size={16} />
            <span>{t(p.name)}</span>
          </button>
        );
      })}
      <button className={`navitem${is("recent", "") ? " active" : ""}`} onClick={() => onGo("recent", "recent:")}>
        <Icon.clock size={16} />
        <span>{t("Zuletzt verwendet")}</span>
      </button>
      {favs.length > 0 && <h4>{t("Favoriten")}</h4>}
      {favs.map((p) => (
        <button
          key={"fav:" + p.path}
          className={`navitem${p.dir && is("folder", p.path) ? " active" : ""}`}
          onClick={() => openFav(p)}
          title={p.path}
        >
          <Icon.star size={16} />
          <span>{p.name}</span>
        </button>
      ))}
      {devices.length > 0 && <h4>{t("Geräte")}</h4>}
      {devices.map((d) => (
        <button
          key={d.node_id}
          className={`navitem${onDevice(d.node_id) ? " active" : ""}`}
          onClick={() => onGo("remote", remotePath(d.node_id, []))}
          title={d.online ? t("{name} – erreichbar", { name: d.name }) : t("{name} – gerade nicht erreichbar", { name: d.name })}
        >
          <Icon.devices size={16} />
          <span>{d.name}</span>
          <span className={`dot${d.online ? " on" : ""}`} />
        </button>
      ))}
      <h4>{t("Snap")}</h4>
      <button className={`navitem${is("photos", "") ? " active" : ""}`} onClick={() => onGo("photos", "photos:")}>
        <Icon.photos size={16} />
        <span>{t("Fotos")}</span>
      </button>
      <button className={`navitem${is("trash", "") ? " active" : ""}`} onClick={() => onGo("trash", "trash:")}>
        <Icon.bin size={16} />
        <span>{t("Papierkorb")}</span>
      </button>
      <button className={`navitem${is("devices", "") ? " active" : ""}`} onClick={() => onGo("devices", "devices:")}>
        <Icon.devices size={16} />
        <span>{t("Geräte")}</span>
      </button>
      <button className={`navitem${is("backups", "") ? " active" : ""}`} onClick={() => onGo("backups", "backups:")}>
        <Icon.backup size={16} />
        <span>{t("Sicherungen")}</span>
      </button>
      <button className={`navitem${is("vault", "") ? " active" : ""}`} onClick={() => onGo("vault", "vault:")}>
        <Icon.vault size={16} />
        <span>{t("Tresor")}</span>
      </button>
      <button className={`navitem${is("security", "") ? " active" : ""}`} onClick={() => onGo("security", "security:")}>
        <Icon.shield size={16} />
        <span>{t("Sicherheit")}</span>
      </button>
      <button className={`navitem${is("activity", "") ? " active" : ""}`} onClick={() => onGo("activity", "activity:")}>
        <Icon.clock size={16} />
        <span>{t("Aktivität")}</span>
      </button>
      <button className={`navitem${is("links", "") ? " active" : ""}`} onClick={() => onGo("links", "links:")}>
        <Icon.link size={16} />
        <span>{t("Freigabelinks")}</span>
      </button>
      <button className={`navitem${is("invoice", "") ? " active" : ""}`} onClick={() => onGo("invoice", "invoice:")}>
        <Icon.documents size={16} />
        <span>{t("Rechnungen")}</span>
      </button>
      <button className={`navitem${is("drop", "") ? " active" : ""}`} onClick={() => onGo("drop", "drop:")}>
        <Icon.nearby size={16} />
        <span>{t("Snap Drop")}</span>
      </button>
      <h4>{t("Dieser Computer")}</h4>
      <button className={`navitem${is("folder", "/") ? " active" : ""}`} onClick={() => onGo("folder", "/")}>
        <Icon.drive size={16} />
        <span>{t("Dateisystem")}</span>
      </button>
      <div className="sidespacer" />
      <button className={`navitem${is("settings", "") ? " active" : ""}`} onClick={() => onGo("settings", "settings:")}>
        <Icon.settings size={16} />
        <span>{t("Einstellungen")}</span>
      </button>
    </nav>
  );
}
