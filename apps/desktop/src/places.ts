// Favoriten und zuletzt geöffnete Dateien – wie in der Handy-App nur lokal auf diesem Gerät
// gespeichert (nie abgeglichen). Höchstens 50 Favoriten und 30 zuletzt geöffnete Dateien.
// Gespeichert über den Datei-Befehl `ui_set`, nicht im Browser-Speicher (unter WebKitGTK unzuverlässig).
import { api } from "./api";

export interface Place {
  path: string;
  name: string;
  dir: boolean;
}

const FAV = "favoriten";
const RECENT = "zuletzt";
const MAX_FAV = 50;
const MAX_RECENT = 30;

const cache: Record<string, Place[] | undefined> = {};
const listeners = new Set<() => void>();

/** Bei Änderungen benachrichtigt werden (z. B. Seitenleiste). Gibt die Abmeldung zurück. */
export function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

function valid(x: unknown): x is Place {
  const p = x as Place;
  return !!p && typeof p.path === "string" && p.path.startsWith("/") && typeof p.name === "string" && typeof p.dir === "boolean";
}

async function read(key: string): Promise<Place[]> {
  if (cache[key]) return cache[key]!;
  try {
    const raw = await api.uiGet<unknown[]>(key);
    cache[key] = Array.isArray(raw) ? raw.filter(valid) : [];
  } catch {
    cache[key] = [];
  }
  return cache[key]!;
}

async function write(key: string, list: Place[]) {
  cache[key] = list;
  listeners.forEach((fn) => fn());
  await api.uiSet(key, list).catch(() => {});
}

export const favorites = () => read(FAV);
export const recent = () => read(RECENT);

export async function isFavorite(path: string): Promise<boolean> {
  return (await favorites()).some((x) => x.path === path);
}

/** Favorit hinzufügen bzw. entfernen. Ergebnis: jetzt Favorit? */
export async function toggleFavorite(p: Place): Promise<boolean> {
  const list = await favorites();
  if (list.some((x) => x.path === p.path)) {
    await write(FAV, list.filter((x) => x.path !== p.path));
    return false;
  }
  await write(FAV, [...list, p].slice(-MAX_FAV));
  return true;
}

/** Eine geöffnete Datei vorn in „Zuletzt verwendet“ einreihen. */
export async function noteOpened(p: Place): Promise<void> {
  const list = (await recent()).filter((x) => x.path !== p.path);
  await write(RECENT, [p, ...list].slice(0, MAX_RECENT));
}

export const clearRecent = () => write(RECENT, []);

/** Einträge entfernen, deren Pfad nicht mehr existiert (z. B. nach dem Löschen). */
export async function forget(paths: string[]): Promise<void> {
  const gone = new Set(paths);
  const fav = await favorites();
  const rec = await recent();
  if (fav.some((x) => gone.has(x.path))) await write(FAV, fav.filter((x) => !gone.has(x.path)));
  if (rec.some((x) => gone.has(x.path))) await write(RECENT, rec.filter((x) => !gone.has(x.path)));
}
