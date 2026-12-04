// Zwischenablage zwischen eigenen Geräten: senden (Knopf) und automatisch an alle eigenen Geräte
// beim Öffnen der App (Entscheidung 2026-12-04; Android liest die Ablage nur im Vordergrund).
// Der Kern sendet nur Neues (Echo-Schutz) und nur, wenn `clipboard_auto` an ist.
import * as core from './core';
import { request } from './core';

let last: string | null = null;

/** Zuletzt gesendeter oder empfangener Text (gegen Ping-Pong zwischen Geräten). */
export const remember = (text: string) => {
  last = text;
};

/** Aktuelle Zwischenablage an ein Gerät senden. */
export async function sendTo(nodeId: string): Promise<void> {
  const text = await core.readClipboard();
  if (!text?.trim()) {
    throw new Error('Die Zwischenablage ist leer.');
  }
  await request({ ClipboardSend: { device: nodeId, text } });
  last = text;
}

/** Beim Öffnen der App: neue Zwischenablage an alle eigenen Geräte. Ankommen tut sie nur dort,
 *  wo es erlaubt ist (Vollzugriff bzw. „Zwischenablage füllen“). Fehler bleiben still. */
export async function syncOnForeground() {
  const text = await core.readClipboard().catch(() => null);
  if (!text?.trim() || text === last || text.length > 64 * 1024) {
    return;
  }
  last = text;
  await request({ ClipboardBroadcast: { text } }).catch(() => {});
}
