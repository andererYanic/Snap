// Ausgewählte Dateien auf ein gekoppeltes Gerät senden (z. B. den Server). Nutzt die geprüfte
// Upload-/Import-Schnittstelle des Kerns: das Zielgerät zieht den Inhalt per Hash und legt ihn in
// der gewählten Freigabe ab (Recht „Dateien ändern"). Der Dienst wiederholt bei Bedarf selbst,
// das Senden läuft also weiter, wenn das Gerät gerade offline ist.
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { ActivityIndicator, BackHandler, Modal, Pressable, StatusBar, StyleSheet, View } from 'react-native';
import Animated from 'react-native-reanimated';
import * as core from './core';
import { request } from './core';
import { t } from './i18n';
import { m, pageIn } from './motion';
import { Text } from './text';
import type { Theme } from './theme';
import { Glyph, Tap, themed } from './ui';
import { Icon } from './Icon';

interface Device {
  node_id: string;
  name: string;
  online?: boolean;
}
interface UploadRow {
  id: number;
  device: string;
  share: string;
  dest_dir: string;
  local_path: string;
  state: string; // 'pending' | 'done' | 'failed'
  last_error?: string | null;
}

const fileName = (p: string) => p.slice(p.lastIndexOf('/') + 1);

export default function SendToDevice({ paths, theme, notify, onClose }: {
  paths: string[];
  theme: Theme;
  notify: (text: string) => void;
  onClose: () => void;
}) {
  const s = useMemo(() => styles(theme), [theme]);
  const [devices, setDevices] = useState<Device[] | null>(null);
  const [device, setDevice] = useState<Device | null>(null);
  // [] = Freigaben des Geräts; [Freigabe, Unterordner …]
  const [trail, setTrail] = useState<string[]>([]);
  const [dir, setDir] = useState<'forward' | 'back'>('forward');
  const [dirs, setDirs] = useState<string[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [sent, setSent] = useState(false); // nach dem Einreihen: Statusansicht
  const [rows, setRows] = useState<UploadRow[]>([]);
  const gen = useRef(0);

  // Geräte laden (mit Online-Status).
  useEffect(() => {
    let alive = true;
    (async () => {
      try {
        const list = (await request<{ devices: Device[] }>('PairList')).devices ?? [];
        const peers = (await request<{ peers: { node_id: string; status: string }[] }>('Peers').catch(() => ({ peers: [] }))).peers ?? [];
        const online = new Set(peers.filter((p) => p.status === 'online').map((p) => p.node_id));
        if (!alive) {
          return;
        }
        const withState = list.map((d) => ({ ...d, online: d.online ?? online.has(d.node_id) }));
        setDevices(withState);
        if (withState.length === 1) {
          setDevice(withState[0]);
        }
      } catch (e: any) {
        if (alive) {
          notify(e?.message ?? String(e));
          setDevices([]);
        }
      }
    })();
    return () => {
      alive = false;
    };
  }, [notify]);

  // Ordner des gewählten Geräts auflisten (Freigaben auf oberster Ebene).
  useEffect(() => {
    if (!device || sent) {
      return;
    }
    const g = ++gen.current;
    setDirs(null);
    request<{ dirs: string[] }>({
      RemoteDir: { device: device.node_id, share: trail[0] ?? null, dir: trail.slice(1).join('/'), after: null, limit: 300 },
    })
      .then((p) => g === gen.current && setDirs(p.dirs ?? []))
      .catch((e) => {
        if (g === gen.current) {
          notify(e?.message ?? String(e));
          setDirs([]);
        }
      });
  }, [device, trail, sent, notify]);

  // Statusansicht live halten: bei jeder Upload-Änderung die Liste neu laden.
  const refresh = useCallback(() => {
    if (!device) {
      return;
    }
    const mine = new Set(paths);
    request<{ items: UploadRow[] }>('UploadList')
      .then((r) => setRows((r.items ?? []).filter((u) => u.device === device.node_id && mine.has(u.local_path))))
      .catch(() => {});
  }, [device, paths]);
  useEffect(() => {
    if (!sent) {
      return;
    }
    refresh();
    return core.onEvent((ev: any) => ev?.type === 'UploadChanged' && refresh());
  }, [sent, refresh]);

  const back = useCallback(() => {
    if (sent) {
      onClose();
    } else if (trail.length > 0) {
      setDir('back');
      setTrail((x) => x.slice(0, -1));
    } else if (device && (devices?.length ?? 0) > 1) {
      setDevice(null);
    } else {
      onClose();
    }
    return true;
  }, [sent, trail.length, device, devices, onClose]);
  useEffect(() => {
    const sub = BackHandler.addEventListener('hardwareBackPress', back);
    return () => sub.remove();
  }, [back]);

  const enter = (name: string) => {
    setDir('forward');
    setTrail((x) => [...x, name]);
  };

  const sendHere = async () => {
    if (!device || trail.length === 0 || busy) {
      return;
    }
    setBusy(true);
    const shareName = trail[0];
    const dest = trail.slice(1).join('/');
    let ok = 0;
    try {
      for (const path of paths) {
        try {
          await request({ Upload: { device: device.node_id, share: shareName, dest_dir: dest, path } });
          ok++;
        } catch (e: any) {
          notify(t('„{name}" konnte nicht gesendet werden: {err}', { name: fileName(path), err: e?.message ?? String(e) }));
        }
      }
      if (ok > 0) {
        setSent(true);
      }
    } finally {
      setBusy(false);
    }
  };

  const title = sent
    ? t('Senden an {name}', { name: device?.name ?? '' })
    : !device
      ? t('Auf Gerät senden')
      : trail.length
        ? trail[trail.length - 1]
        : device.name;
  const crumb = sent
    ? null
    : !device
      ? t('{n} Dateien', { n: paths.length })
      : trail.length
        ? [device.name, ...trail.slice(0, -1)].join(' › ')
        : t('Freigabe wählen');

  return (
    <Modal visible animationType="slide" onRequestClose={() => { back(); }} statusBarTranslucent>
      <View style={s.root}>
        <StatusBar barStyle={theme.dark ? 'light-content' : 'dark-content'} />
        <View style={s.head}>
          <Pressable onPress={back} style={s.iconBtn} accessibilityLabel={t('Zurück')} accessibilityRole="button">
            <Icon name="back" color={theme.text as string} />
          </Pressable>
          <View style={s.grow}>
            <Text style={s.title} numberOfLines={1}>{title}</Text>
            {crumb ? <Text style={s.crumb} numberOfLines={1}>{crumb}</Text> : null}
          </View>
          {!sent && device && trail.length > 0 ? (
            <Pressable onPress={sendHere} style={[s.sendBtn, busy && s.off]} disabled={busy} accessibilityRole="button">
              {busy ? <ActivityIndicator color={theme.onAccent as string} /> : <Text style={s.sendText}>{t('Hierher senden')}</Text>}
            </Pressable>
          ) : null}
        </View>

        {sent ? (
          <StatusList rows={rows} paths={paths} theme={theme} s={s} onRetry={() => request('UploadRetry').then(refresh).catch(() => {})} onClose={onClose} />
        ) : !device ? (
          devices === null ? (
            <ActivityIndicator style={s.loading} color={theme.accent as string} />
          ) : devices.length === 0 ? (
            <Text style={s.note}>{t('Noch kein Gerät gekoppelt. Unter „Geräte" ein Gerät koppeln – dann kannst du Dateien dorthin senden.')}</Text>
          ) : (
            <Animated.View key="devs" entering={m(pageIn('forward'))} style={s.fill}>
              {devices.map((d) => (
                <Tap key={d.node_id} theme={theme} onPress={() => { setDir('forward'); setTrail([]); setDevice(d); }} style={s.row} label={d.name}>
                  <Icon name="devices" color={theme.text2 as string} />
                  <Text style={[s.name, s.grow]} numberOfLines={1}>{d.name}</Text>
                  <View style={[s.dot, { backgroundColor: d.online ? theme.ok : theme.text3 }]} />
                </Tap>
              ))}
            </Animated.View>
          )
        ) : dirs === null ? (
          <ActivityIndicator style={s.loading} color={theme.accent as string} />
        ) : (
          <Animated.View key={trail.join('/') || 'shares'} entering={m(pageIn(dir))} style={s.fill}>
            {trail.length > 0 ? (
              <Text style={s.hint}>{t('{n} Dateien landen in diesem Ordner. Tippe einen Unterordner an oder „Hierher senden".', { n: paths.length })}</Text>
            ) : null}
            {dirs.length === 0 ? (
              <Text style={s.note}>
                {trail.length
                  ? t('Dieser Ordner ist leer – mit „Hierher senden" lädst du direkt hierher.')
                  : t('„{name}" gibt keinen Ordner frei. Dort einen Ordner freigeben und diesem Gerät „Dateien ändern" erlauben.', { name: device.name })}
              </Text>
            ) : (
              dirs.map((name) => (
                <Tap key={name} theme={theme} onPress={() => enter(name)} style={s.row} label={name}>
                  <Glyph name={name} dir theme={theme} />
                  <Text style={[s.name, s.grow]} numberOfLines={1}>{name}</Text>
                  <Icon name="chevron" size={20} color={theme.text3 as string} />
                </Tap>
              ))
            )}
          </Animated.View>
        )}
      </View>
    </Modal>
  );
}

function StatusList({ rows, paths, theme, s, onRetry, onClose }: {
  rows: UploadRow[];
  paths: string[];
  theme: Theme;
  s: ReturnType<typeof styles>;
  onRetry: () => void;
  onClose: () => void;
}) {
  // Noch nicht in der Liste (gerade eingereiht) gelten als „ausstehend".
  const byPath = new Map(rows.map((r) => [r.local_path, r] as const));
  const states = paths.map((p) => byPath.get(p)?.state ?? 'pending');
  const done = states.filter((x) => x === 'done').length;
  const failed = states.filter((x) => x === 'failed').length;
  const pending = states.length - done - failed;
  return (
    <Animated.View key="status" entering={m(pageIn('forward'))} style={s.fill}>
      <Text style={s.hint}>
        {pending > 0
          ? t('{done} von {total} gesendet, {pending} unterwegs. Das läuft im Hintergrund weiter – du kannst zurückgehen.', { done, total: states.length, pending })
          : failed > 0
            ? t('{done} gesendet, {failed} fehlgeschlagen.', { done, failed })
            : t('Alle {total} Dateien gesendet.', { total: states.length })}
      </Text>
      {paths.map((p) => {
        const st = byPath.get(p)?.state ?? 'pending';
        const err = byPath.get(p)?.last_error;
        return (
          <View key={p} style={s.row}>
            <Glyph name={fileName(p)} dir={false} theme={theme} />
            <View style={s.grow}>
              <Text style={s.name} numberOfLines={1}>{fileName(p)}</Text>
              {st === 'failed' && err ? <Text style={s.err} numberOfLines={2}>{err}</Text> : null}
            </View>
            {st === 'pending' ? (
              <ActivityIndicator color={theme.accent as string} />
            ) : (
              <Icon name={st === 'done' ? 'check' : 'warning'} color={(st === 'done' ? theme.ok : theme.danger) as string} />
            )}
          </View>
        );
      })}
      <View style={s.actions}>
        {failed > 0 ? (
          <Pressable onPress={onRetry} style={s.ghost} accessibilityRole="button">
            <Text style={s.ghostText}>{t('Erneut versuchen')}</Text>
          </Pressable>
        ) : null}
        <Pressable onPress={onClose} style={s.primary} accessibilityRole="button">
          <Text style={s.primaryText}>{t('Fertig')}</Text>
        </Pressable>
      </View>
    </Animated.View>
  );
}

const styles = themed((th: Theme) =>
  StyleSheet.create({
    root: { flex: 1, backgroundColor: th.bg },
    fill: { flex: 1 },
    grow: { flex: 1 },
    head: { flexDirection: 'row', alignItems: 'center', paddingTop: 36, paddingHorizontal: 4, paddingBottom: 4, minHeight: 92 },
    iconBtn: { width: 48, height: 48, borderRadius: 24, justifyContent: 'center', alignItems: 'center' },
    title: { color: th.text, fontSize: 18, lineHeight: 24, fontWeight: '700', marginHorizontal: 4 },
    crumb: { color: th.text3, fontSize: 12, lineHeight: 16, marginHorizontal: 4 },
    sendBtn: { minHeight: 40, paddingHorizontal: 16, marginRight: 6, borderRadius: 20, backgroundColor: th.accent, justifyContent: 'center', alignItems: 'center' },
    off: { opacity: 0.6 },
    sendText: { color: th.onAccent, fontSize: 15, fontWeight: '700' },
    loading: { marginTop: 48 },
    note: { color: th.text2, fontSize: 14, lineHeight: 20, textAlign: 'center', padding: 40 },
    hint: { color: th.text2, fontSize: 13, lineHeight: 19, paddingHorizontal: 20, paddingTop: 10, paddingBottom: 4 },
    row: { flexDirection: 'row', alignItems: 'center', gap: 16, paddingLeft: 16, paddingRight: 12, minHeight: 64 },
    name: { color: th.text, fontSize: 16, lineHeight: 22 },
    err: { color: th.danger, fontSize: 12, lineHeight: 16 },
    dot: { width: 10, height: 10, borderRadius: 5 },
    actions: { flexDirection: 'row', justifyContent: 'flex-end', gap: 10, padding: 18, marginTop: 'auto' },
    ghost: { minHeight: 48, paddingHorizontal: 18, borderRadius: 12, borderWidth: 1, borderColor: th.line, justifyContent: 'center', alignItems: 'center' },
    ghostText: { color: th.accent, fontSize: 15, fontWeight: '600' },
    primary: { minHeight: 48, paddingHorizontal: 22, borderRadius: 12, backgroundColor: th.accent, justifyContent: 'center', alignItems: 'center' },
    primaryText: { color: th.onAccent, fontSize: 15, fontWeight: '700' },
  }),
);
