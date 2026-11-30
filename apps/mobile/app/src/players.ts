// Wahl des Players: Videos und Musik in Snap abspielen (Standard) oder mit einer installierten
// App wie VLC. Gespeichert als Paketname; fehlt die App inzwischen, spielt wieder Snap.
import * as core from './core';
import { isAudio, isVideo } from './thumbs';

export type MediaKind = 'video' | 'audio';
const KEY: Record<MediaKind, string> = { video: 'player.video', audio: 'player.audio' };

export const getPlayer = (kind: MediaKind): Promise<string | null> => core.getPref(KEY[kind]).then((v) => v || null);
export const setPlayer = (kind: MediaKind, pkg: string | null) => core.setPref(KEY[kind], pkg ?? '');

export const kindOf = (name: string): MediaKind | null => (isVideo(name) ? 'video' : isAudio(name) ? 'audio' : null);

/**
 * Datei mit dem gewählten Player öffnen. `true`, wenn eine andere App übernommen hat; `false`,
 * wenn Snap selbst abspielen soll (keine Wahl getroffen oder App nicht mehr da).
 */
export async function openWithChosen(path: string, name: string): Promise<boolean> {
  const kind = kindOf(name);
  if (!kind || !path.startsWith('/')) {
    return false;
  }
  const pkg = await getPlayer(kind).catch(() => null);
  if (!pkg) {
    return false;
  }
  try {
    await core.openFileWith(path, pkg);
    return true;
  } catch {
    // App deinstalliert: Wahl zurücksetzen, Snap spielt
    setPlayer(kind, null);
    return false;
  }
}
