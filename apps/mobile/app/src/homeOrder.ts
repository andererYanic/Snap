// Reihenfolge der Bereiche auf der Startseite (Einstellungen › Allgemein › Startseite anordnen).
import * as core from './core';

export type HomeSection = 'storage' | 'favorites' | 'folders' | 'recent';
/** Standard: zuletzt Geöffnetes unter den Standardordnern (Wunsch des Nutzers). */
export const DEFAULT_ORDER: HomeSection[] = ['storage', 'favorites', 'folders', 'recent'];
const KEY = 'homeOrder';
const listeners = new Set<(o: HomeSection[]) => void>();

/** Gespeicherte Reihenfolge, bereinigt: unbekannte raus, fehlende hinten an. */
export function normalize(raw: unknown): HomeSection[] {
  const list = Array.isArray(raw) ? raw.filter((x): x is HomeSection => DEFAULT_ORDER.includes(x as HomeSection)) : [];
  const uniq = Array.from(new Set(list));
  return [...uniq, ...DEFAULT_ORDER.filter((x) => !uniq.includes(x))];
}

export async function getHomeOrder(): Promise<HomeSection[]> {
  try {
    const v = await core.getPref(KEY);
    return normalize(v ? JSON.parse(v) : null);
  } catch {
    return DEFAULT_ORDER;
  }
}

export function setHomeOrder(order: HomeSection[]) {
  const o = normalize(order);
  core.setPref(KEY, JSON.stringify(o));
  listeners.forEach((l) => l(o));
}

/** Änderungen (aus den Einstellungen) sofort auf der Startseite übernehmen. */
export function onHomeOrder(cb: (o: HomeSection[]) => void) {
  listeners.add(cb);
  return () => {
    listeners.delete(cb);
  };
}
