// Weiterspielen nach dem Schließen der Anzeige: Läuft beim Verlassen Musik oder ein Video, spielt
// dieser App-weite Player an derselben Stelle weiter (bei Videos nur der Ton). Steuerung über die
// Leiste über dem unteren Menü und über die Android-Medienanzeige (Mitteilung, Schnelleinstellungen,
// Sperrbildschirm) – `react-native-video` mit Media3-Sitzung (`VideoPlaybackService`).
import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { Pressable, StyleSheet, View } from 'react-native';
import Video, { type VideoRef } from 'react-native-video';
import { Icon } from './Icon';
import { t } from './i18n';
import { Text } from './text';
import type { Theme } from './theme';
import { themed } from './ui';

export interface Playing {
  /** Datei (lokal) oder Adresse (z. B. Stream eines anderen Geräts). */
  uri: string;
  name: string;
  /** Sekunden, ab denen weitergespielt wird. */
  position: number;
}

let current: Playing | null = null;
const listeners = new Set<() => void>();
const emit = () => listeners.forEach((l) => l());

/** Wiedergabe übernehmen (beim Schließen der Anzeige, während etwas läuft). */
export function handOff(p: Playing) {
  current = p;
  emit();
}

/** App-weite Wiedergabe beenden (z. B. wenn die Anzeige etwas Neues abspielt). */
export function stopPlaying() {
  if (current) {
    current = null;
    emit();
  }
}

export function useNowPlaying(): Playing | null {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => current,
  );
}

/** Leiste mit Titel, Abspielen/Pause und Schließen; spielt im Hintergrund weiter. */
export function NowPlayingBar({ theme }: { theme: Theme }) {
  const np = useNowPlaying();
  const s = styles(theme);
  const player = useRef<VideoRef>(null);
  const [paused, setPaused] = useState(false);
  const started = useRef(false);
  useEffect(() => {
    setPaused(false);
    started.current = false;
  }, [np?.uri]);
  if (!np) {
    return null;
  }
  const title = np.name.replace(/\.[^.]+$/, '');
  return (
    <View style={s.bar}>
      <Video
        ref={player}
        source={{ uri: np.uri, metadata: { title, artist: 'Snap' } }}
        paused={paused}
        playInBackground
        playWhenInactive
        showNotificationControls
        onLoad={() => {
          if (np.position > 0.5) {
            player.current?.seek(np.position);
          }
        }}
        onPlaybackStateChanged={(e: any) => {
          // Pause/Weiter aus der Android-Medienanzeige übernehmen (erst nach dem ersten Abspielen)
          if (e?.isPlaying) started.current = true;
          if (started.current && typeof e?.isPlaying === 'boolean') setPaused(!e.isPlaying);
        }}
        onEnd={stopPlaying}
        onError={stopPlaying}
        style={s.hidden}
      />
      <Icon name="music" size={20} color={theme.accent as string} />
      <Text style={s.title} numberOfLines={1}>{title}</Text>
      <Pressable onPress={() => setPaused((p) => !p)} style={s.btn} accessibilityRole="button" accessibilityLabel={paused ? t('Abspielen') : t('Pause')}>
        <Icon name={paused ? 'play' : 'pause'} size={22} color={theme.text as string} />
      </Pressable>
      <Pressable onPress={stopPlaying} style={s.btn} accessibilityRole="button" accessibilityLabel={t('Wiedergabe beenden')}>
        <Icon name="close" size={20} color={theme.text2 as string} />
      </Pressable>
    </View>
  );
}

const styles = themed((th: Theme) =>
  StyleSheet.create({
    bar: {
      flexDirection: 'row', alignItems: 'center', gap: 10, paddingLeft: 16, paddingRight: 4, minHeight: 52,
      backgroundColor: th.surface, borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: th.line,
    },
    title: { flex: 1, color: th.text, fontSize: 15 },
    btn: { width: 44, height: 44, borderRadius: 22, justifyContent: 'center', alignItems: 'center' },
    hidden: { width: 0, height: 0 },
  }),
);
