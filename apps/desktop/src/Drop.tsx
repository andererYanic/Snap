// Snap Drop am Desktop: Sichtbarkeit, Kontakte, Senden an Geräte in der Nähe und Annahme
// eingehender Angebote. Senden bestätigt der Nutzer zusätzlich im nativen Dialog (commands.rs).
// Entwurf und Risiken: drop/docs/DROP.md.
import { t } from "./i18n";
import { useCallback, useEffect, useRef, useState } from "react";
import { api, baseName, drop, errorText, formatDate, humanSize, isCancelled, onDaemonEvent, type DropBlocked, type DropContact, type DropMode, type DropHistoryItem, type DropStatus, type IncomingOffer, type NearbyPeer } from "./api";
import type { Toast } from "./App";
import { Icon } from "./icons";

type Notify = (t: Toast) => void;
const fail = (notify: Notify) => (e: unknown) => {
  if (!isCancelled(e)) notify({ text: errorText(e), error: true });
};
const filesLabel = (n: number) => (n === 1 ? t("1 Datei") : t("{n} Dateien", { n }));

export function Avatar({ name, contact, size = 36 }: { name: string; contact?: boolean; size?: number }) {
  return (
    <span className={`avatar${contact ? " contact" : ""}`} style={{ width: size, height: size, fontSize: size * 0.42 }} aria-hidden="true">
      {(name.trim()[0] ?? "?").toUpperCase()}
    </span>
  );
}

// ================================================================ Seite

export function DropPage({ notify }: { notify: Notify }) {
  const [st, setSt] = useState<DropStatus | null>(null);
  const [people, setPeople] = useState<DropContact[]>([]);
  const [blocked, setBlocked] = useState<DropBlocked[]>([]);
  const [recent, setRecent] = useState<DropHistoryItem[]>([]);
  const [now, setNow] = useState(Date.now() / 1000);
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState("");

  const load = useCallback(() => {
    drop.status().then(setSt).catch(fail(notify));
    drop.contacts().then(setPeople).catch(() => {});
    drop.blocked().then(setBlocked).catch(() => {});
    drop.history().then(setRecent).catch(() => {});
  }, [notify]);

  useEffect(() => {
    load();
    const sub = onDaemonEvent((ev) => {
      if (ev.type === "DropVisibilityChanged" || (ev.type === "DropFinished" && ev.ok)) load();
    });
    const tick = window.setInterval(() => setNow(Date.now() / 1000), 15000);
    return () => {
      sub.then((f) => f());
      window.clearInterval(tick);
    };
  }, [load]);

  const saveName = (value: string | null) => {
    const p = editing === "me" ? drop.setName(value).then(setSt) : editing ? drop.renameContact(editing, value).then(load) : Promise.resolve();
    p.then(() => setEditing(null)).catch(fail(notify));
  };
  const editor = (placeholder: string, reset: string | null) => (
    <div className="line">
      <input
        className="field grow"
        autoFocus
        maxLength={40}
        placeholder={placeholder}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") saveName(draft.trim() || null);
          if (e.key === "Escape") setEditing(null);
        }}
      />
      <button className="btn primary" onClick={() => saveName(draft.trim() || null)}>{t("Speichern")}</button>
      {reset && <button className="btn" onClick={() => saveName(null)}>{reset}</button>}
      <button className="btn" onClick={() => setEditing(null)}>{t("Abbrechen")}</button>
    </div>
  );

  const choose = (mode: DropMode) => drop.setVisibility(mode).then(setSt).catch(fail(notify));
  const minutes = st?.until ? Math.max(1, Math.ceil((st.until - now) / 60)) : 0;
  const explain = !st
    ? ""
    : st.mode === "off"
      ? t("Niemand sieht dieses Gerät. Senden geht trotzdem.")
      : st.mode === "contacts"
        ? t("Nur Kontakte sehen dich – wenn sie dich ebenfalls gespeichert haben.")
        : t("Alle in der Nähe sehen „{name}“ – noch {min} Min.", { name: st.name, min: minutes });

  return (
    <div className="page">
      <h1>{t("Snap Drop")}</h1>
      <p className="muted">{t("Dateien direkt an Menschen in der Nähe senden – ohne Cloud, Ende-zu-Ende-verschlüsselt. Rechtsklick auf Dateien → „In der Nähe senden …“.")}</p>

      <section className="panel">
        <h2>{t("Sichtbarkeit")}</h2>
        <div className="seg" role="radiogroup">
          {(["off", "contacts", "everyone"] as DropMode[]).map((m) => (
            <button key={m} role="radio" aria-checked={st?.mode === m} className={st?.mode === m ? "on" : ""} onClick={() => choose(m)}>
              {m === "off" ? t("Aus") : m === "contacts" ? t("Kontakte") : t("Alle")}
            </button>
          ))}
        </div>
        <p className="muted small explain">{explain}</p>
        {st?.code && (
          <div className="line">
            <span className="muted small grow">{t("Für Geräte, die nicht in der Nähe sind")}</span>
            <button
              className="btn"
              onClick={() => navigator.clipboard.writeText(st.code!).then(() => notify({ text: t("Code kopiert.") }), fail(notify))}
            >
              <Icon.copy /> {t("Code kopieren")}
            </button>
          </div>
        )}
      </section>

      <section className="panel">
        <h2>{t("Dieses Gerät")}</h2>
        {editing === "me" ? (
          editor(st?.default_name ?? "", st?.custom_name ? t("Gerätename verwenden") : null)
        ) : (
          <div className="line">
            <div className="grow">
              <div className="strong">{st?.name}</div>
              <div className="muted small">{t("Name für andere · Fingerabdruck {fp}", { fp: st?.fingerprint ?? "" })}</div>
            </div>
            <button className="btn" onClick={() => { setDraft(st?.custom_name ? st.name : ""); setEditing("me"); }}>
              <Icon.rename /> {t("Ändern")}
            </button>
          </div>
        )}
        <div className="muted small ablage">{t("Ablage")}: {st?.dir}</div>
      </section>

      {recent.length > 0 && (
        <section className="panel">
          <h2>{t("Zuletzt empfangen")}</h2>
          {recent.slice(0, 8).map((h) => (
            <div key={h.id} className="line person">
              <div className="grow">
                <div className={h.kind === "files" && !h.exists ? "strong muted" : "strong"}>
                  {h.kind === "text" ? t("Text") : h.kind === "link" ? t("Link") : h.count === 1 ? baseName(h.files[0]) : t("{n} Dateien", { n: h.count })}
                </div>
                <div className="muted small">{`${h.peer} · ${formatDate(h.at)}`}</div>
              </div>
              {h.kind === "files" && h.exists && (
                <button className="btn" onClick={() => api.open(h.count === 1 ? h.files[0] : h.files[0].slice(0, h.files[0].lastIndexOf("/"))).catch(fail(notify))}>
                  {h.count === 1 ? t("Öffnen") : t("Ordner öffnen")}
                </button>
              )}
            </div>
          ))}
          <button className="btn" onClick={() => drop.clearHistory().then(load).catch(fail(notify))}>{t("Verlauf löschen")}</button>
        </section>
      )}

      <section className="panel">
        <h2>{t("Kontakte")}</h2>
        <label className="line toggle">
          <input type="checkbox" checked={!!st?.remote} onChange={(e) => drop.setRemote(e.target.checked).then(setSt).catch(fail(notify))} />
          <span className="grow">
            <span className="strong">{t("Von überall empfangen")}</span>
            <span className="muted small">{t("Kontakte können dir auch senden, wenn ihr nicht in der Nähe seid – Ende-zu-Ende-verschlüsselt, Annehmen bleibt Pflicht. Je Kontakt abschaltbar.")}</span>
          </span>
        </label>
        {people.length === 0 && (
          <p className="muted small">{t("Nach einem Tausch kannst du das Gegenüber als Kontakt speichern. Kontakte erkennt Snap am Schlüssel, nicht am Namen.")}</p>
        )}
        {people.map((c) =>
          editing === c.key ? (
            <div key={c.key}>{editor(c.device_name, c.renamed ? t("Namen des Geräts verwenden") : null)}</div>
          ) : (
            <div key={c.key} className="line person">
              <Avatar name={c.name} contact />
              <div className="grow">
                <div className="strong">{c.name}</div>
                <div className="muted small mono">{c.renamed ? `${c.device_name} · ${c.fingerprint}` : c.fingerprint}</div>
              </div>
              {st?.remote && (
                <label className="small" title={t("{name} darf von überall senden", { name: c.name })}>
                  <input
                    type="checkbox"
                    checked={c.remote_ok !== false}
                    onChange={(e) => drop.setContactRemote(c.key, e.target.checked).then(load).catch(fail(notify))}
                    aria-label={t("{name} darf von überall senden", { name: c.name })}
                  />{" "}
                  {t("von überall")}
                </label>
              )}
              <button className="btn" onClick={() => { setDraft(c.renamed ? c.name : ""); setEditing(c.key); }}>{t("Umbenennen")}</button>
              <button className="btn" onClick={() => drop.removeContact(c.key).then(() => { notify({ text: t("Kontakt entfernt.") }); load(); }).catch(fail(notify))}>
                {t("Entfernen")}
              </button>
            </div>
          ),
        )}
      </section>

      {blocked.length > 0 && (
        <section className="panel">
          <h2>{t("Blockiert")}</h2>
          {blocked.map((b) => (
            <div key={b.key} className="line person">
              <div className="grow">
                <div className="strong">{b.name}</div>
                <div className="muted small">{t("seit {date}", { date: formatDate(b.blocked_at) })}</div>
              </div>
              <button className="btn" onClick={() => drop.unblock(b.key).then(load).catch(fail(notify))}>{t("Freigeben")}</button>
            </div>
          ))}
        </section>
      )}

      <p className="muted small">
        {t("Übertragungen sind Ende-zu-Ende-verschlüsselt. Über Bluetooth gehen nur Verbindungsdaten, nie Dateien. Nichts wird ohne deine Zustimmung gespeichert.")}
      </p>
    </div>
  );
}

// ================================================================ Senden

export function DropSendDialog({ paths, notify, onClose }: { paths: string[]; notify: Notify; onClose: () => void }) {
  const [peers, setPeers] = useState<NearbyPeer[]>([]);
  const [busy, setBusy] = useState<string | null>(null);
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const [sendId, setSendId] = useState<number | null>(null);
  const [checkCode, setCheckCode] = useState<string | null>(null);
  const [pushed, setPushed] = useState(false);
  const [code, setCode] = useState("");
  const [people, setPeople] = useState<DropContact[]>([]);
  // Frist: beim Empfänger nach so vielen Sekunden in den Papierkorb (0 = behalten)
  const [expire, setExpire] = useState(0);

  useEffect(() => {
    drop.contacts().then(setPeople).catch(() => {});
  }, []);

  useEffect(() => {
    let alive = true;
    const refresh = () => drop.nearby().then((p) => alive && setPeers(p.filter((x) => !x.offline))).catch(() => {});
    drop.browse(true).catch(() => {});
    refresh();
    const timer = window.setInterval(refresh, 1500);
    const sub = onDaemonEvent((ev) => {
      if (ev.type === "DropNearbyChanged") refresh();
      if (ev.type === "DropSending") setCheckCode(String(ev.code));
      if (ev.type === "DropWaking") setPushed(true);
      if (ev.type === "DropProgress" && !ev.incoming) {
        setSendId(Number(ev.id));
        setProgress({ done: Number(ev.done_bytes), total: Number(ev.total_bytes) });
      }
    });
    return () => {
      alive = false;
      window.clearInterval(timer);
      sub.then((f) => f());
      drop.browse(false).catch(() => {});
    };
  }, []);

  const send = (p: NearbyPeer) => {
    setBusy(p.id);
    setProgress(null);
    drop
      .send(p.id, paths, expire || null)
      .then((r) => {
        if (r.ok) onClose();
        else notify({ text: r.error ?? t("Fehlgeschlagen"), error: true });
      })
      .catch(fail(notify))
      .finally(() => setBusy(null));
  };

  const sendRemote = (c: DropContact) => {
    const id = `contact:${c.key}`;
    setBusy(id);
    setProgress(null);
    setPushed(false);
    drop
      .sendToContact(c.key, paths, expire || null)
      .then((r) => {
        if (r.ok) onClose();
        else notify({ text: r.error ?? t("Fehlgeschlagen"), error: true });
      })
      .catch(fail(notify))
      .finally(() => setBusy(null));
  };
  const nearbyKeys = new Set(peers.map((p) => p.contact_key).filter(Boolean));
  const far = people.filter((c) => c.remote && !nearbyKeys.has(c.key));

  const connect = () =>
    drop
      .addCode(code.trim())
      .then((p) => { setCode(""); setPeers((old) => [p, ...old.filter((x) => x.id !== p.id)]); })
      .catch(fail(notify));

  return (
    <div className="overlay dim" onClick={() => !busy && onClose()} onKeyDown={(e) => e.key === "Escape" && !busy && onClose()} tabIndex={-1}>
      <div className="dialog drop" onClick={(e) => e.stopPropagation()}>
        <h2>{t("In der Nähe senden")}</h2>
        <p className="muted small">{paths.length === 1 ? baseName(paths[0]) : filesLabel(paths.length)}</p>
        <label className="line small">
          <span className="muted">{t("Beim Empfänger löschen nach")}</span>
          <select className="field" value={expire} onChange={(e) => setExpire(Number(e.target.value))} disabled={!!busy}>
            <option value={0}>{t("nie")}</option>
            <option value={3600}>{t("1 Std.")}</option>
            <option value={86400}>{t("1 Tag")}</option>
            <option value={604800}>{t("7 Tagen")}</option>
          </select>
        </label>
        <div className="peers">
          {peers.length === 0 ? (
            <div className="empty">
              <Icon.nearby size={28} />
              <div className="strong">{t("Suche nach Geräten …")}</div>
              <div className="muted small">{t("Auf dem anderen Gerät Snap öffnen und unter Einstellungen › Snap Drop „Alle“ wählen.")}</div>
            </div>
          ) : (
            peers.map((p) => {
              const name = p.contact ?? p.name ?? t("Snap-Gerät");
              const mine = busy === p.id;
              return (
                <button key={p.id} className="peer" disabled={!!busy} onClick={() => send(p)} aria-label={t("An {name} senden", { name })}>
                  <Avatar name={name} contact={!!p.contact} size={40} />
                  <span className="grow">
                    <span className="strong">{name}</span>
                    <span className="muted small">
                      {mine
                        ? progress && progress.total > 0
                          ? `${humanSize(progress.done)} / ${humanSize(progress.total)}`
                          : checkCode
                          ? t("Wartet auf Annahme … Prüfcode {code} – beim Empfänger muss derselbe stehen.", { code: checkCode })
                          : t("Wartet auf Annahme …")
                        : p.contact
                          ? t("Kontakt")
                          : t("In der Nähe")}
                    </span>
                    {mine && progress && progress.total > 0 && (
                      <span className="progress"><span style={{ width: `${Math.round((progress.done / progress.total) * 100)}%` }} /></span>
                    )}
                  </span>
                </button>
              );
            })
          )}
          {far.length > 0 && <div className="muted small group">{t("Kontakte, nicht in der Nähe")}</div>}
          {far.map((c) => {
            const mine = busy === `contact:${c.key}`;
            return (
              <button key={c.key} className="peer" disabled={!!busy} onClick={() => sendRemote(c)} aria-label={t("An {name} senden", { name: c.name })}>
                <Avatar name={c.name} contact size={40} />
                <span className="grow">
                  <span className="strong">{c.name}</span>
                  <span className="muted small">
                    {mine
                      ? progress && progress.total > 0
                        ? `${humanSize(progress.done)} / ${humanSize(progress.total)}`
                        : pushed && !checkCode
                          ? t("Wird über den Push-Dienst geweckt …")
                          : t("Wartet auf Annahme …")
                      : t("Von überall senden – verschlüsselt, auch übers Internet")}
                  </span>
                </span>
              </button>
            );
          })}
        </div>
        <div className="line">
          <input className="field grow" placeholder={t("Code (snapdrop1-…)")} value={code} onChange={(e) => setCode(e.target.value)} onKeyDown={(e) => e.key === "Enter" && code.trim() && connect()} />
          <button className="btn" disabled={!code.trim()} onClick={connect}>{t("Verbinden")}</button>
          {busy && sendId !== null ? (
            <button className="btn" onClick={() => drop.cancel(sendId).catch(fail(notify))}>{t("Abbrechen")}</button>
          ) : (
            <button className="btn" disabled={!!busy} onClick={onClose}>{t("Schließen")}</button>
          )}
        </div>
      </div>
    </div>
  );
}

// ================================================================ Empfangen

export function OfferDialog({ offer, onDone }: { offer: IncomingOffer; onDone: () => void }) {
  const [png, setPng] = useState<string | null>(null);
  const [reveal, setReveal] = useState(false);
  const answered = useRef(false);
  useEffect(() => {
    if (offer.preview) drop.preview(offer.id).then(setPng).catch(() => {});
  }, [offer.id, offer.preview]);
  const answer = (accept: boolean, block = false) => {
    if (answered.current) return;
    answered.current = true;
    drop.respond(offer.id, accept, block).catch(() => {});
    onDone();
  };
  const name = offer.contact ?? offer.name;
  const shown = offer.files.slice(0, 4);
  return (
    <div className="overlay dim" onKeyDown={(e) => e.key === "Escape" && answer(false)} tabIndex={-1}>
      <div className="dialog drop" role="alertdialog" aria-label={t("Snap Drop")}>
        <div className="line offerhead">
          <Avatar name={name} contact={!!offer.contact} size={48} />
          <div className="grow">
            <div className="offername">{name}</div>
            <div className={`small ${offer.contact ? "accent" : "muted"}`}>
              {offer.contact ? t("Kontakt") : t("Unbekannt – nur annehmen, wenn du die Person kennst.")}
            </div>
          </div>
          {png && (
            <button className="previewbtn" onClick={() => setReveal(true)} aria-label={t("Vorschau anzeigen")}>
              <img src={`data:image/png;base64,${png}`} alt="" className={reveal ? "" : "blur"} />
            </button>
          )}
        </div>
        <p>
          {offer.files.length === 0
            ? offer.link
              ? t("{name} möchte dir einen Link senden.", { name })
              : t("{name} möchte dir einen Text senden.", { name })
            : t("{name} möchte dir {files} senden ({size}).", { name, files: filesLabel(offer.files.length), size: humanSize(offer.total) })}
        </p>
        {offer.text && (
          <div className="offerfiles">
            {offer.link ? (
              <>
                <div className="strong">{(/^https?:\/\/([^/?#]+)/i.exec(offer.link)?.[1] ?? offer.link).toLowerCase()}</div>
                <div className="muted small ellipsis">{offer.link}</div>
              </>
            ) : (
              <div className="offertext">{offer.text.slice(0, 600)}</div>
            )}
          </div>
        )}
        {offer.text && <div className="muted small">{t("Wird nach dem Annehmen in die Zwischenablage kopiert.")}</div>}
        {offer.files.length > 0 && (
        <div className="offerfiles">
          {shown.map((f, i) => (
            <div key={i} className="line">
              <span className="grow ellipsis">{f.mime === "application/x-snap-folder+zip" ? t("{name} (Ordner)", { name: f.name.replace(/\.zip$/i, "") }) : f.name}</span>
              <span className="muted small num">{humanSize(f.size)}</span>
            </div>
          ))}
          {offer.files.length > shown.length && <div className="muted small">{t("und {n} weitere", { n: offer.files.length - shown.length })}</div>}
        </div>
        )}
        <div className="muted small">{t("Prüfcode")} <span className="checkcode">{offer.code}</span></div>
        <div className="line">
          {!offer.contact && <button className="btn link danger" onClick={() => answer(false, true)}>{t("Ablehnen und blockieren")}</button>}
          <span className="grow" />
          <button className="btn" onClick={() => answer(false)}>{t("Ablehnen")}</button>
          <button className="btn primary" autoFocus onClick={() => answer(true)}>{t("Annehmen")}</button>
        </div>
      </div>
    </div>
  );
}
