// Rechnungen: Datenmodell, deutsche Betragsformatierung und Standardtexte.
// Reine Funktionen (ohne React/Native), damit sie sich testen lassen. Die PDF-Erzeugung
// steht in invoicePdf.ts, die Oberfläche in Invoices.tsx.

/** Eine Position der Leistungstabelle. */
export interface InvoiceItem {
  bez: string;
  datum: string;
  betrag: string;
}

/** Wiederverwendbare Stammdaten (einmal eintragen, bei jeder Rechnung übernehmen). */
export interface InvoiceProfile {
  from: string; // Absender: Name, Anschrift, Kontakt, Steuernummer
  bank: string; // Kontodaten
  gruss: string; // Grußzeile mit Name
}

/** Alle Felder einer Rechnung (Stammdaten eingeschlossen). */
export interface InvoiceData extends InvoiceProfile {
  to: string;
  datum: string;
  nummer: string;
  titel: string;
  intro: string;
  items: InvoiceItem[];
  ust: string;
  bitte: string;
  schluss: string;
}

/** Vorbelegte, nicht-persönliche Texte (editierbar). */
export const DEFAULT_TEXTS = {
  intro: 'Vielen Dank für Ihren Auftrag. Hiermit stelle ich folgende Leistungen in Rechnung:',
  ust: 'Es wird gemäß UStG. §19 Abs.1 keine Umsatzsteuer erhoben.',
  bitte:
    'Ich bitte um Überweisung des Rechnungsbetrags unter Angabe der Rechnungsnummer auf folgendes Konto:',
  schluss: 'Für weitere Fragen stehe ich Ihnen sehr gerne zur Verfügung.',
};

/** Betrag aus Nutzertext lesen: „1.234,56 €“ → 1234.56. Robust gegen Leerzeichen und €. */
export function parseBetrag(txt: string): number {
  if (!txt) {
    return 0;
  }
  const s = String(txt)
    .replace(/[€\s ]/g, '')
    .replace(/\./g, '')
    .replace(',', '.');
  const n = parseFloat(s);
  return isNaN(n) ? 0 : n;
}

/** Zahl als deutschen Eurobetrag ausgeben: 1234.5 → „1.234,50 €“. Ohne Intl (Hermes-sicher). */
export function formatEuro(n: number): string {
  const neg = n < 0;
  const cents = Math.round(Math.abs(n) * 100);
  const euros = Math.floor(cents / 100);
  const rest = cents % 100;
  const grouped = String(euros).replace(/\B(?=(\d{3})+(?!\d))/g, '.');
  return (neg ? '-' : '') + grouped + ',' + String(rest).padStart(2, '0') + ' €';
}

/** Summe aller Positionen. */
export function computeTotal(items: InvoiceItem[]): number {
  return items.reduce((sum, it) => sum + parseBetrag(it.betrag), 0);
}

/** Rechnungsnummer hochzählen: letzte Ziffernfolge +1, führende Nullen behalten („2026-07“→„2026-08“). */
export function naechsteNummer(s: string): string {
  if (!s) {
    return '';
  }
  return String(s).replace(/(\d+)(?!.*\d)/, (m) => String(Number(m) + 1).padStart(m.length, '0'));
}

/** Heutiges Datum als TT.MM.JJJJ. */
export function heute(d: Date = new Date()): string {
  const p = (x: number) => String(x).padStart(2, '0');
  return `${p(d.getDate())}.${p(d.getMonth() + 1)}.${d.getFullYear()}`;
}

// WinAnsi-Sonderzeichen (Unicode-Codepunkte), die die Standardschrift von pdf-lib darstellt.
const WINANSI_EXTRA = new Set([
  0x20ac, 0x201a, 0x0192, 0x201e, 0x2026, 0x2020, 0x2021, 0x02c6, 0x2030, 0x0160, 0x2039, 0x0152,
  0x017d, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022, 0x2013, 0x2014, 0x02dc, 0x2122, 0x0161, 0x203a,
  0x0153, 0x017e, 0x0178,
]);

/**
 * Text auf das von der Standardschrift darstellbare WinAnsi beschränken, damit die PDF-Erzeugung
 * nie an einem Sonderzeichen (z. B. Emoji) scheitert. Unbekannte Zeichen werden ersetzt.
 */
export function winAnsi(s: string): string {
  let out = '';
  for (const ch of String(s)) {
    const c = ch.codePointAt(0)!;
    if (c === 0x0a || (c >= 0x20 && c <= 0x7e) || (c >= 0xa0 && c <= 0xff) || WINANSI_EXTRA.has(c)) {
      out += ch;
    } else if (c === 0x2212) {
      out += '-'; // Minuszeichen → Bindestrich
    } else if (c === 0x00a0 || c === 0x2007 || c === 0x202f) {
      out += ' '; // geschützte Leerzeichen → normales Leerzeichen
    } else {
      out += '?';
    }
  }
  return out;
}
