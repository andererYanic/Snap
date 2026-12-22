// Rechnung als PDF erzeugen – rein in JavaScript mit pdf-lib (kein Server, kein natives PDF).
// Ergebnis ist Base64; die Oberfläche schreibt es über core.writeCacheFile in eine Datei und teilt sie.
import { PDFDocument, PDFFont, PDFPage, StandardFonts, rgb } from 'pdf-lib';
import {
  InvoiceData,
  InvoiceItem,
  computeTotal,
  formatEuro,
  parseBetrag,
  winAnsi,
} from './invoice';

// A4 in Punkten.
const PAGE_W = 595.28;
const PAGE_H = 841.89;
const MARGIN = 56; // ~20 mm
const CONTENT_W = PAGE_W - 2 * MARGIN;

const INK = rgb(0.1, 0.1, 0.1);
const MUTED = rgb(0.27, 0.27, 0.27);
const BAND = rgb(0.925, 0.925, 0.925);
const LINE = rgb(0.85, 0.85, 0.85);

interface Ctx {
  doc: PDFDocument;
  page: PDFPage;
  reg: PDFFont;
  bold: PDFFont;
  y: number; // aktuelle Höhe von unten
}

/** In mehrere Zeilen umbrechen, sodass keine Zeile breiter als maxW ist. */
function wrap(text: string, font: PDFFont, size: number, maxW: number): string[] {
  const out: string[] = [];
  for (const para of winAnsi(text).split('\n')) {
    const words = para.split(/ +/);
    let line = '';
    for (const w of words) {
      const probe = line ? line + ' ' + w : w;
      if (font.widthOfTextAtSize(probe, size) > maxW && line) {
        out.push(line);
        line = w;
      } else {
        line = probe;
      }
    }
    out.push(line);
  }
  return out;
}

function needPage(c: Ctx, space: number) {
  if (c.y - space < MARGIN) {
    c.page = c.doc.addPage([PAGE_W, PAGE_H]);
    c.y = PAGE_H - MARGIN;
  }
}

/** Absatz linksbündig zeichnen, Cursor nach unten bewegen. */
function paragraph(c: Ctx, text: string, size = 10, font?: PDFFont, lh = 1.4) {
  const f = font || c.reg;
  for (const ln of wrap(text, f, size, CONTENT_W)) {
    needPage(c, size * lh);
    c.page.drawText(ln, { x: MARGIN, y: c.y - size, size, font: f, color: INK });
    c.y -= size * lh;
  }
}

function rightText(c: Ctx, text: string, size: number, font: PDFFont, color = INK) {
  const t = winAnsi(text);
  const w = font.widthOfTextAtSize(t, size);
  c.page.drawText(t, { x: PAGE_W - MARGIN - w, y: c.y - size, size, font, color });
}

/** Rechnung erzeugen und als Base64 zurückgeben. */
export async function buildInvoicePdfBase64(data: InvoiceData): Promise<string> {
  const doc = await PDFDocument.create();
  const reg = await doc.embedFont(StandardFonts.Helvetica);
  const bold = await doc.embedFont(StandardFonts.HelveticaBold);
  const page = doc.addPage([PAGE_W, PAGE_H]);
  const c: Ctx = { doc, page, reg, bold, y: PAGE_H - MARGIN };

  // Kopf: Empfänger links, Absender rechts (rechtsbündig).
  const toLines = wrap(data.to, reg, 10, CONTENT_W * 0.5);
  const fromLines = wrap(data.from, reg, 10, CONTENT_W * 0.5);
  const headTop = c.y;
  let yL = headTop;
  for (const ln of toLines) {
    page.drawText(ln, { x: MARGIN, y: yL - 10, size: 10, font: reg, color: INK });
    yL -= 14;
  }
  let yR = headTop;
  for (const ln of fromLines) {
    const w = reg.widthOfTextAtSize(ln, 10);
    page.drawText(ln, { x: PAGE_W - MARGIN - w, y: yR - 10, size: 10, font: reg, color: INK });
    yR -= 14;
  }
  c.y = Math.min(yL, yR) - 10;

  // Rechnungsdatum und -nummer (rechtsbündig).
  rightText(c, `Rechnungsdatum: ${data.datum}`, 10, reg);
  c.y -= 14;
  rightText(c, `Rechnungsnummer: ${data.nummer}`, 10, bold);
  c.y -= 30;

  // Titel.
  needPage(c, 26);
  c.page.drawText(winAnsi(data.titel), { x: MARGIN, y: c.y - 19, size: 19, font: bold, color: INK });
  c.y -= 19 * 1.3 + 8;

  // Einleitung.
  paragraph(c, data.intro, 10);
  c.y -= 8;

  // Tabelle.
  const colPos = MARGIN + 4;
  const colBez = MARGIN + 36;
  const colDat = MARGIN + 170;
  const amtRight = PAGE_W - MARGIN - 6;
  const headH = 20;
  needPage(c, headH + 24);
  // Kopfzeile mit Band.
  c.page.drawRectangle({ x: MARGIN, y: c.y - headH + 4, width: CONTENT_W, height: headH, color: BAND });
  const thY = c.y - 13;
  c.page.drawText('Pos', { x: colPos, y: thY, size: 10, font: bold, color: INK });
  c.page.drawText('Bezeichnung', { x: colBez, y: thY, size: 10, font: bold, color: INK });
  c.page.drawText('Datum', { x: colDat, y: thY, size: 10, font: bold, color: INK });
  const bh = 'Betrag in €';
  c.page.drawText(bh, { x: amtRight - bold.widthOfTextAtSize(bh, 10), y: thY, size: 10, font: bold, color: INK });
  c.y -= headH + 2;

  // Positionen.
  data.items.forEach((it: InvoiceItem, i: number) => {
    const bezLines = wrap(it.bez || '', reg, 10, colDat - colBez - 8);
    const datLines = wrap(it.datum || '', reg, 10, amtRight - 70 - colDat);
    const rows = Math.max(1, bezLines.length, datLines.length);
    const rowH = rows * 14 + 6;
    needPage(c, rowH);
    const top = c.y;
    c.page.drawText(String(i + 1), { x: colPos, y: top - 11, size: 10, font: reg, color: MUTED });
    bezLines.forEach((ln, k) => c.page.drawText(ln, { x: colBez, y: top - 11 - k * 14, size: 10, font: reg, color: INK }));
    datLines.forEach((ln, k) => c.page.drawText(ln, { x: colDat, y: top - 11 - k * 14, size: 10, font: reg, color: INK }));
    const amt = formatEuro(parseBetrag(it.betrag));
    c.page.drawText(amt, { x: amtRight - reg.widthOfTextAtSize(amt, 10), y: top - 11, size: 10, font: reg, color: INK });
    c.y = top - rowH;
    c.page.drawLine({ start: { x: MARGIN, y: c.y + 3 }, end: { x: PAGE_W - MARGIN, y: c.y + 3 }, thickness: 0.5, color: LINE });
  });

  // Summenzeile mit Band.
  const sumH = 22;
  needPage(c, sumH + 10);
  c.page.drawRectangle({ x: MARGIN, y: c.y - sumH + 4, width: CONTENT_W, height: sumH, color: BAND });
  const sumY = c.y - 13;
  c.page.drawText('Rechnungsbetrag', { x: colBez, y: sumY, size: 10, font: bold, color: INK });
  const total = formatEuro(computeTotal(data.items));
  c.page.drawText(total, { x: amtRight - bold.widthOfTextAtSize(total, 10), y: sumY, size: 10, font: bold, color: INK });
  c.y -= sumH + 18;

  // Hinweise und Kontodaten.
  paragraph(c, data.ust, 10);
  c.y -= 6;
  paragraph(c, data.bitte, 10);
  c.y -= 4;
  paragraph(c, data.bank, 10);
  c.y -= 8;
  paragraph(c, data.schluss, 10);
  c.y -= 12;
  paragraph(c, data.gruss, 10);

  return doc.saveAsBase64();
}
