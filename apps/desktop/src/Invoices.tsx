// Rechnungsvorlage für den Desktop – dieselbe Idee und derselbe PDF-Erzeuger wie am Handy
// (pdf-lib, kein Webview-Druck – der fehlt unter WebKitGTK oft). Stammdaten und Entwurf liegen
// nur lokal auf diesem Gerät (über den Dienst-unabhängigen Datei-Befehl `invoice_set`), nicht im
// Browser-Speicher der App (der unter WebKitGTK nicht zuverlässig erhalten bleibt).
import { useEffect, useRef, useState } from "react";
import { api, isCancelled } from "./api";
import { DEFAULT_TEXTS, formatEuro, heute, naechsteNummer, parseBetrag, type InvoiceData, type InvoiceItem } from "./invoice";
import { buildInvoicePdfBase64 } from "./invoicePdf";
import { t } from "./i18n";
import type { Toast } from "./App";

const PROFILE_KEY = "stammdaten";
const DRAFT_KEY = "entwurf";

interface Profile {
  from: string;
  bank: string;
  gruss: string;
  intro: string;
  ust: string;
  bitte: string;
  schluss: string;
  lastNummer: string;
}

const EMPTY_PROFILE: Profile = {
  from: "",
  bank: "",
  gruss: "",
  intro: DEFAULT_TEXTS.intro,
  ust: DEFAULT_TEXTS.ust,
  bitte: DEFAULT_TEXTS.bitte,
  schluss: DEFAULT_TEXTS.schluss,
  lastNummer: "",
};

function freshData(p: Profile): InvoiceData {
  return {
    to: "",
    titel: "",
    nummer: p.lastNummer ? naechsteNummer(p.lastNummer) : "",
    datum: heute(),
    intro: p.intro || DEFAULT_TEXTS.intro,
    items: [{ bez: "", datum: "", betrag: "" }],
    ust: p.ust || DEFAULT_TEXTS.ust,
    bitte: p.bitte || DEFAULT_TEXTS.bitte,
    schluss: p.schluss || DEFAULT_TEXTS.schluss,
    from: p.from,
    bank: p.bank,
    gruss: p.gruss,
  };
}

/** Textfeld, das mit dem Inhalt mitwächst, damit nichts abgeschnitten wirkt. */
function AutoText({ value, onChange, placeholder, className }: { value: string; onChange: (v: string) => void; placeholder?: string; className?: string }) {
  const ref = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    const el = ref.current;
    if (el) {
      el.style.height = "auto";
      el.style.height = `${el.scrollHeight}px`;
    }
  }, [value]);
  return (
    <textarea
      ref={ref}
      className={`r-text ${className ?? ""}`}
      value={value}
      placeholder={placeholder}
      rows={1}
      onChange={(e) => onChange(e.target.value)}
    />
  );
}

export default function Invoices({ notify }: { notify: (t: Toast) => void }) {
  const [data, setData] = useState<InvoiceData>(() => freshData(EMPTY_PROFILE));
  const profile = useRef<Profile>(EMPTY_PROFILE);
  const loaded = useRef(false);

  // Beim Öffnen: gespeicherte Stammdaten und den letzten Entwurf laden.
  useEffect(() => {
    (async () => {
      try {
        const p = (await api.invoiceGet<Profile>(PROFILE_KEY)) ?? null;
        profile.current = { ...EMPTY_PROFILE, ...(p ?? {}) };
        const draft = (await api.invoiceGet<InvoiceData>(DRAFT_KEY)) ?? null;
        setData(draft ? { ...freshData(profile.current), ...draft } : freshData(profile.current));
      } catch {
        /* nichts gespeichert oder nicht lesbar: frisch beginnen */
      } finally {
        loaded.current = true;
      }
    })();
  }, []);

  // Entwurf automatisch lokal sichern (erst nachdem der gespeicherte Stand geladen wurde).
  useEffect(() => {
    if (!loaded.current) return;
    const id = setTimeout(() => {
      api.invoiceSet(DRAFT_KEY, data).catch(() => {});
    }, 500);
    return () => clearTimeout(id);
  }, [data]);

  const set = (patch: Partial<InvoiceData>) => setData((d) => ({ ...d, ...patch }));
  const setItem = (i: number, patch: Partial<InvoiceItem>) => setData((d) => ({ ...d, items: d.items.map((it, k) => (k === i ? { ...it, ...patch } : it)) }));
  const addItem = () => setData((d) => ({ ...d, items: [...d.items, { bez: "", datum: "", betrag: "" }] }));
  const delItem = (i: number) => setData((d) => ({ ...d, items: d.items.length > 1 ? d.items.filter((_, k) => k !== i) : d.items }));
  const total = formatEuro(data.items.reduce((s, it) => s + parseBetrag(it.betrag), 0));

  const saveProfile = async () => {
    const p: Profile = {
      from: data.from,
      bank: data.bank,
      gruss: data.gruss,
      intro: data.intro,
      ust: data.ust,
      bitte: data.bitte,
      schluss: data.schluss,
      lastNummer: profile.current.lastNummer,
    };
    try {
      await api.invoiceSet(PROFILE_KEY, p);
      profile.current = p;
      notify({ text: t("Meine Daten gespeichert.") });
    } catch {
      notify({ text: t("Speichern nicht möglich."), error: true });
    }
  };

  const neueRechnung = async () => {
    if (data.nummer.trim()) {
      const p = { ...profile.current, lastNummer: data.nummer };
      profile.current = p;
      await api.invoiceSet(PROFILE_KEY, p).catch(() => {});
    }
    setData(freshData(profile.current));
  };

  const exportPdf = async () => {
    try {
      const b64 = await buildInvoicePdfBase64(data);
      const bytes = Array.from(Uint8Array.from(atob(b64), (c) => c.charCodeAt(0)));
      const title = data.titel.trim() || data.nummer.trim() || "Rechnung";
      const r = await api.savePdf(bytes, title);
      if (r.saved) notify({ text: t("PDF gespeichert.") });
    } catch (e) {
      if (!isCancelled(e)) notify({ text: t("PDF konnte nicht erstellt werden."), error: true });
    }
  };

  return (
    <div className="r-wrap">
      <div className="r-bar no-print">
        <button className="r-btn primary" onClick={exportPdf}>{t("Als PDF speichern")}</button>
        <button className="r-btn" onClick={addItem}>{t("+ Position")}</button>
        <button className="r-btn" onClick={saveProfile}>{t("Meine Daten speichern")}</button>
        <button className="r-btn" onClick={neueRechnung}>{t("Neue Rechnung")}</button>
        <span className="r-hint">{t("Alles direkt ausfüllen. Die Daten bleiben nur auf diesem Gerät.")}</span>
      </div>

      <div className="r-sheet">
        <div className="r-head">
          <AutoText className="r-to" value={data.to} onChange={(v) => set({ to: v })} placeholder={"Empfänger: Name / Firma\nStraße Hausnr.\nPLZ Ort"} />
          <AutoText className="r-from r-profil" value={data.from} onChange={(v) => set({ from: v })} placeholder={"Dein Name\nStraße Hausnr.\nPLZ Ort\nTelefon: …\nE-Mail: …\nSteuernummer: …"} />
        </div>

        <div className="r-meta">
          <div>
            Rechnungsdatum: <input className="r-in" value={data.datum} onChange={(e) => set({ datum: e.target.value })} />
          </div>
          <div className="r-rn">
            Rechnungsnummer: <input className="r-in" value={data.nummer} placeholder="z. B. 2026-07" onChange={(e) => set({ nummer: e.target.value })} />
          </div>
        </div>

        <input className="r-title" value={data.titel} placeholder="Rechnung - Projekt / Leistung" onChange={(e) => set({ titel: e.target.value })} />

        <AutoText className="r-block" value={data.intro} onChange={(v) => set({ intro: v })} />

        <table className="r-items">
          <thead>
            <tr>
              <th className="r-pos">Pos</th>
              <th>Bezeichnung</th>
              <th>Datum</th>
              <th className="r-amt">Betrag in €</th>
              <th className="r-del no-print"></th>
            </tr>
          </thead>
          <tbody>
            {data.items.map((it, i) => (
              <tr key={i}>
                <td className="r-pos">{i + 1}</td>
                <td>
                  <input className="r-in" value={it.bez} placeholder="Leistung / Beschreibung" onChange={(e) => setItem(i, { bez: e.target.value })} />
                </td>
                <td>
                  <input className="r-in" value={it.datum} placeholder="Datum" onChange={(e) => setItem(i, { datum: e.target.value })} />
                </td>
                <td className="r-amt">
                  <input
                    className="r-in r-amt-in"
                    value={it.betrag}
                    placeholder="0,00 €"
                    onChange={(e) => setItem(i, { betrag: e.target.value })}
                    onBlur={(e) => setItem(i, { betrag: e.target.value.trim() === "" ? "" : formatEuro(parseBetrag(e.target.value)) })}
                  />
                </td>
                <td className="r-del no-print">
                  {data.items.length > 1 && (
                    <button className="r-x" title={t("Zeile löschen")} onClick={() => delItem(i)}>
                      ×
                    </button>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
          <tfoot>
            <tr className="r-total">
              <td colSpan={3}>Rechnungsbetrag</td>
              <td className="r-amt">{total}</td>
              <td className="r-del no-print"></td>
            </tr>
          </tfoot>
        </table>
        <div className="r-addrow no-print">
          <button className="r-btn ghost" onClick={addItem}>{t("+ Position hinzufügen")}</button>
        </div>

        <AutoText className="r-block" value={data.ust} onChange={(v) => set({ ust: v })} />
        <AutoText className="r-block" value={data.bitte} onChange={(v) => set({ bitte: v })} />
        <AutoText className="r-bank r-profil" value={data.bank} onChange={(v) => set({ bank: v })} placeholder={"Kreditinstitut: …\nKontoinhaber: …\nIBAN: …\nBIC: …"} />
        <AutoText className="r-block" value={data.schluss} onChange={(v) => set({ schluss: v })} />
        <AutoText className="r-sign r-profil" value={data.gruss} onChange={(v) => set({ gruss: v })} placeholder={"Mit freundlichen Grüßen\nDein Name"} />
      </div>
    </div>
  );
}
