// Rechnungsvorlage für den Desktop – dieselbe Idee wie am Handy, aber als React-Seite (CSP-konform,
// kein iframe, kein Inline-Skript). Stammdaten und Entwurf liegen nur lokal im Browser-Speicher der
// App; nichts verlässt das Gerät. „Als PDF speichern" läuft über den Druckdialog des Systems.
import { useEffect, useRef, useState } from "react";
import { t } from "./i18n";
import type { Toast } from "./App";

interface Item {
  bez: string;
  datum: string;
  betrag: string;
}
interface Data {
  to: string;
  titel: string;
  nummer: string;
  datum: string;
  intro: string;
  items: Item[];
  ust: string;
  bitte: string;
  schluss: string;
  from: string;
  bank: string;
  gruss: string;
}

const TEXTS = {
  intro: "Vielen Dank für Ihren Auftrag. Hiermit stelle ich folgende Leistungen in Rechnung:",
  ust: "Es wird gemäß UStG. §19 Abs.1 keine Umsatzsteuer erhoben.",
  bitte: "Ich bitte um Überweisung des Rechnungsbetrags unter Angabe der Rechnungsnummer auf folgendes Konto:",
  schluss: "Für weitere Fragen stehe ich Ihnen sehr gerne zur Verfügung.",
};
const PROFILE_KEY = "rechnung_stammdaten_v1";
const DRAFT_KEY = "rechnung_entwurf_v1";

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

function parseBetrag(txt: string): number {
  if (!txt) return 0;
  const n = parseFloat(String(txt).replace(/[€\s]/g, "").replace(/\./g, "").replace(",", "."));
  return isNaN(n) ? 0 : n;
}
function fmtEuro(n: number): string {
  return n.toLocaleString("de-DE", { minimumFractionDigits: 2, maximumFractionDigits: 2 }) + " €";
}
function heute(): string {
  const d = new Date();
  const p = (x: number) => String(x).padStart(2, "0");
  return `${p(d.getDate())}.${p(d.getMonth() + 1)}.${d.getFullYear()}`;
}
function naechsteNummer(s: string): string {
  if (!s) return "";
  return String(s).replace(/(\d+)(?!.*\d)/, (m) => String(Number(m) + 1).padStart(m.length, "0"));
}

function loadProfile(): Profile {
  const empty: Profile = { from: "", bank: "", gruss: "", intro: TEXTS.intro, ust: TEXTS.ust, bitte: TEXTS.bitte, schluss: TEXTS.schluss, lastNummer: "" };
  try {
    const raw = localStorage.getItem(PROFILE_KEY);
    return raw ? { ...empty, ...JSON.parse(raw) } : empty;
  } catch {
    return empty;
  }
}
function freshData(p: Profile): Data {
  return {
    to: "",
    titel: "",
    nummer: p.lastNummer ? naechsteNummer(p.lastNummer) : "",
    datum: heute(),
    intro: p.intro || TEXTS.intro,
    items: [{ bez: "", datum: "", betrag: "" }],
    ust: p.ust || TEXTS.ust,
    bitte: p.bitte || TEXTS.bitte,
    schluss: p.schluss || TEXTS.schluss,
    from: p.from,
    bank: p.bank,
    gruss: p.gruss,
  };
}
function initialData(): Data {
  try {
    const raw = localStorage.getItem(DRAFT_KEY);
    if (raw) return { ...freshData(loadProfile()), ...JSON.parse(raw) };
  } catch {
    /* beschädigter Entwurf: frisch beginnen */
  }
  return freshData(loadProfile());
}

/** Textfeld, das mit dem Inhalt mitwächst, damit der Druck nichts abschneidet. */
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
  const [data, setData] = useState<Data>(initialData);

  // Entwurf automatisch lokal sichern.
  useEffect(() => {
    const id = setTimeout(() => {
      try {
        localStorage.setItem(DRAFT_KEY, JSON.stringify(data));
      } catch {
        /* Speicher voll o. Ä.: ignorieren */
      }
    }, 400);
    return () => clearTimeout(id);
  }, [data]);

  const set = (patch: Partial<Data>) => setData((d) => ({ ...d, ...patch }));
  const setItem = (i: number, patch: Partial<Item>) => setData((d) => ({ ...d, items: d.items.map((it, k) => (k === i ? { ...it, ...patch } : it)) }));
  const addItem = () => setData((d) => ({ ...d, items: [...d.items, { bez: "", datum: "", betrag: "" }] }));
  const delItem = (i: number) => setData((d) => ({ ...d, items: d.items.length > 1 ? d.items.filter((_, k) => k !== i) : d.items }));
  const total = fmtEuro(data.items.reduce((s, it) => s + parseBetrag(it.betrag), 0));

  const saveProfile = () => {
    const p: Profile = { from: data.from, bank: data.bank, gruss: data.gruss, intro: data.intro, ust: data.ust, bitte: data.bitte, schluss: data.schluss, lastNummer: loadProfile().lastNummer };
    try {
      localStorage.setItem(PROFILE_KEY, JSON.stringify(p));
      notify({ text: t("Meine Daten gespeichert.") });
    } catch {
      notify({ text: t("Speichern nicht möglich."), error: true });
    }
  };

  const neueRechnung = () => {
    const p = loadProfile();
    // Zuletzt genutzte Nummer merken, damit die nächste hochzählt.
    if (data.nummer.trim()) {
      try {
        localStorage.setItem(PROFILE_KEY, JSON.stringify({ ...p, lastNummer: data.nummer }));
      } catch {
        /* ignorieren */
      }
    }
    setData(freshData(loadProfile()));
  };

  return (
    <div className="r-wrap">
      <div className="r-bar no-print">
        <button className="r-btn primary" onClick={() => window.print()}>{t("Als PDF speichern / Drucken")}</button>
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
                    onBlur={(e) => setItem(i, { betrag: e.target.value.trim() === "" ? "" : fmtEuro(parseBetrag(e.target.value)) })}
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
