import {
  parseBetrag,
  formatEuro,
  computeTotal,
  naechsteNummer,
  winAnsi,
  DEFAULT_TEXTS,
  InvoiceData,
} from '../src/invoice';
import { buildInvoicePdfBase64 } from '../src/invoicePdf';

describe('Betragslogik', () => {
  test('parseBetrag liest deutsches Format', () => {
    expect(parseBetrag('865,52 €')).toBeCloseTo(865.52);
    expect(parseBetrag('1.234,56')).toBeCloseTo(1234.56);
    expect(parseBetrag('')).toBe(0);
    expect(parseBetrag('abc')).toBe(0);
  });
  test('formatEuro gibt deutsches Format ohne Intl', () => {
    expect(formatEuro(865.52)).toBe('865,52 €');
    expect(formatEuro(1234.5)).toBe('1.234,50 €');
    expect(formatEuro(0)).toBe('0,00 €');
    expect(formatEuro(1000000)).toBe('1.000.000,00 €');
  });
  test('computeTotal summiert Positionen', () => {
    expect(
      computeTotal([
        { bez: 'A', datum: '', betrag: '865,52' },
        { bez: 'B', datum: '', betrag: '100,00 €' },
      ]),
    ).toBeCloseTo(965.52);
  });
  test('naechsteNummer zählt die letzte Zahl hoch', () => {
    expect(naechsteNummer('2026-07')).toBe('2026-08');
    expect(naechsteNummer('2026-09')).toBe('2026-10');
    expect(naechsteNummer('R-099')).toBe('R-100');
  });
  test('winAnsi behält Umlaute/€ und ersetzt Unbekanntes', () => {
    expect(winAnsi('Grüße €')).toBe('Grüße €');
    expect(winAnsi('A😀B')).toBe('A?B');
  });
});

describe('PDF-Erzeugung', () => {
  test('erzeugt ein gültiges PDF (Base64 beginnt mit %PDF)', async () => {
    const data: InvoiceData = {
      from: 'Max Muster\nMusterweg 1\n12345 Musterstadt\nSteuernummer: 111/222/333',
      bank: 'Kreditinstitut: Testbank\nKontoinhaber: Max Muster\nIBAN: DE00 0000 0000 0000 0000 00\nBIC: TESTXXX',
      gruss: 'Mit freundlichen Grüßen\nMax Muster',
      to: 'Kleines Theater Nebenan\nDüsseldorfer Str. 19\n40878 Ratingen',
      datum: '14.12.2026',
      nummer: '2026-07',
      titel: 'Rechnung - Freunde im Schrank',
      intro: DEFAULT_TEXTS.intro,
      items: [
        { bez: 'Gewinnbeteiligung', datum: '11.09./12.09./13.09.', betrag: '865,52' },
        { bez: 'Workshop für Ensemble', datum: '05.11.', betrag: '100,00' },
      ],
      ust: DEFAULT_TEXTS.ust,
      bitte: DEFAULT_TEXTS.bitte,
      schluss: DEFAULT_TEXTS.schluss,
    };
    const b64 = await buildInvoicePdfBase64(data);
    expect(typeof b64).toBe('string');
    expect(b64.length).toBeGreaterThan(1000);
    // Base64 von „%PDF-“ beginnt mit „JVBERi0“ – so bleibt der Test ohne Node-Globals (Buffer).
    expect(b64.startsWith('JVBERi0')).toBe(true);
  });
});
