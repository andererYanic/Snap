// Gescannte Seiten (JPEGs) zu einem PDF zusammenfügen – rein in JavaScript mit pdf-lib
// (kein Server, keine Google-Dienste). Jede Seite wird als ganzseitiges Bild auf A4 eingebettet,
// unter Beibehaltung des Seitenverhältnisses zentriert. Ergebnis ist Base64; die Oberfläche
// schreibt es über core.writeCacheFile und teilt es.
import { PDFDocument } from 'pdf-lib';
import * as core from './core';

// A4 in Punkten.
const PAGE_W = 595.28;
const PAGE_H = 841.89;
const MARGIN = 28; // ~10 mm

export async function buildScanPdfBase64(paths: string[]): Promise<string> {
  if (paths.length === 0) {
    throw new Error('Keine Seiten.');
  }
  const doc = await PDFDocument.create();
  for (const path of paths) {
    const b64 = await core.readBase64(path);
    // Gescannte Seiten sind JPEGs (System-Kamera). Fällt das Einbetten aus, mit PNG versuchen.
    let img;
    try {
      img = await doc.embedJpg(b64);
    } catch {
      img = await doc.embedPng(b64);
    }
    const page = doc.addPage([PAGE_W, PAGE_H]);
    const maxW = PAGE_W - 2 * MARGIN;
    const maxH = PAGE_H - 2 * MARGIN;
    const scale = Math.min(maxW / img.width, maxH / img.height);
    const w = img.width * scale;
    const h = img.height * scale;
    page.drawImage(img, { x: (PAGE_W - w) / 2, y: (PAGE_H - h) / 2, width: w, height: h });
  }
  return doc.saveAsBase64();
}
