// Dateien eines anderen Geräts durchsuchen (von der Startseite aus): Freigaben als Ordner, darin
// Unterordner und Dateien aus dem lokal abgeglichenen Katalog – das Blättern braucht kein Netz.
// Öffnen lädt die Datei in den Cache und zeigt sie mit den eingebauten Anzeigen; Videos werden
// gestreamt. „Herunterladen“ legt eine Kopie in den Download-Ordner.
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { ActivityIndicator, Alert, BackHandler, FlatList, Modal, Pressable, StyleSheet, View } from 'react-native';
import Animated from 'react-native-reanimated';
import * as core from './core';
import { humanSize, request } from './core';
import { locale, t } from './i18n';
import { m, pageIn } from './motion';
import { Text, TextInput } from './text';
import type { Theme } from './theme';
import { isVideo } from './thumbs';
import { Glyph, Tap, themed } from './ui';
import { Icon } from './Icon';
import ServerLinks from './ServerLinks';
import OfficeEditor, { type OfficeSession } from './OfficeEditor';

export interface RemoteDevice {
  node_id: string;
  name: string;
  online?: boolean;
}
interface CatalogItem {
  hash: string;
  name: string;
  size: number;
  share?: string | null;
  rel_path?: string | null;
}
interface Page {
  dirs: string[];
  files: CatalogItem[];
  next: string | null;
}
type Row = { kind: 'dir'; name: string } | { kind: 'file'; item: CatalogItem };

const ARCHIVE = /\.(zip|tar|tar\.gz|tgz)$/i;
const OFFICE = /\.(docx?|odt|rtf|txt|xlsx?|ods|csv|pptx?|odp)$/i;
const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

/** Dateiname aus einem fremden Katalog als sicherer, einzelner Pfadteil. */
export function safeName(name: string): string {
  const n = name.replace(/[/\\\u0000-\u001f]/g, '_').trim();
  return !n || n === '.' || n === '..' ? 'Datei' : n.slice(0, 200);
}

/** Zielpfad im Cache für eine Datei eines anderen Geräts (`null` bei ungültigem Hash). */
export function cachePath(cache: string, item: { hash: string; name: string }): string | null {
  if (!/^[0-9a-f]{64}$/.test(item.hash)) {
    return null;
  }
  return `${cache}/remote/${item.hash.slice(0, 32)}/${safeName(item.name)}`;
}

export default function RemoteBrowser({ device, theme, notify, onClose, onOpen, onStream }: {
  device: RemoteDevice;
  theme: Theme;
  notify: (text: string) => void;
  onClose: () => void;
  /** Heruntergeladene Datei mit den eingebauten Anzeigen öffnen. */
  onOpen: (path: string, name: string) => void;
  /** Video über die lokale Streaming-Adresse abspielen. */
  onStream: (uri: string, name: string) => void;
}) {
  const s = styles(theme);
  // [] = Wurzel des Geräts; [Freigabe, Ordner, Unterordner …]
  const [trail, setTrail] = useState<string[]>([]);
  const [dir, setDir] = useState<'forward' | 'back'>('forward');
  const [rows, setRows] = useState<Row[] | null>(null);
  const [next, setNext] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [pw, setPw] = useState<{ item: CatalogItem; wrong: boolean; value: string } | null>(null);
  // Öffentliche Freigabe-Links: Ziel-Datei zum Teilen bzw. Verwaltungsansicht.
  const [linkTarget, setLinkTarget] = useState<{ share: string; path: string; name: string } | null>(null);
  const [manageLinks, setManageLinks] = useState(false);
  // Anlegen/Umbenennen auf dem anderen Gerät (Fern-Operationen Mkdir/Rename).
  const [naming, setNaming] = useState<{ mode: 'mkdir' | 'rename'; path: string; value: string } | null>(null);
  // Offene OnlyOffice-Sitzung (Editor-WebView).
  const [office, setOffice] = useState<{ session: OfficeSession; name: string } | null>(null);
  const gen = useRef(0);

  const query = useCallback(
    (after: string | null) =>
      request<Page>({
        RemoteDir: {
          device: device.node_id,
          share: trail[0] ?? null,
          dir: trail.slice(1).join('/'),
          after,
          limit: 300,
        },
      }),
    [device.node_id, trail],
  );
  const toRows = (p: Page): Row[] => [
    ...[...p.dirs].sort(collator.compare).map((name): Row => ({ kind: 'dir', name })),
    ...[...p.files].sort((a, b) => collator.compare(a.name, b.name)).map((item): Row => ({ kind: 'file', item })),
  ];

  useEffect(() => {
    const g = ++gen.current;
    setRows(null);
    setError(null);
    query(null)
      .then((p) => {
        if (g === gen.current) {
          setRows(toRows(p));
          setNext(p.next);
        }
      })
      .catch((e) => g === gen.current && setError(String(e?.message ?? e)));
  }, [query]);

  const more = () => {
    if (!next || !rows) {
      return;
    }
    const g = gen.current;
    const after = next;
    setNext(null);
    query(after)
      .then((p) => {
        if (g === gen.current) {
          setRows((r) => [...(r ?? []), ...toRows(p)]);
          setNext(p.next);
        }
      })
      .catch(() => {});
  };

  /** Liste neu laden (nach einer Änderung auf dem anderen Gerät). */
  const reload = () => {
    const g = ++gen.current;
    setRows(null);
    setError(null);
    query(null)
      .then((p) => {
        if (g === gen.current) {
          setRows(toRows(p));
          setNext(p.next);
        }
      })
      .catch((e) => g === gen.current && setError(String(e?.message ?? e)));
  };

  /** Rel-Pfad eines Eintrags im aktuellen Ordner (innerhalb der Freigabe trail[0]). */
  const relOf = (name: string) => [...trail.slice(1), name].filter(Boolean).join('/');

  /** Fern-Operation auf dem Gerät ausführen und danach neu laden. */
  const runOp = async (op: object, done: string) => {
    try {
      await request({ RemoteOp: { device: device.node_id, op } });
      notify(done);
      // Die Änderung erscheint nach dem nächsten Abgleich; kurz warten, dann neu laden.
      setTimeout(reload, 700);
    } catch (e: any) {
      if (e?.code === 'PermissionDenied') {
        notify(
          t('Dazu fehlt diesem Gerät das Recht. Auf „{name}" unter Einstellungen › Geräte „Dateien ändern" bzw. „Löschen" erlauben.', {
            name: device.name,
          }),
        );
      } else {
        notify(String(e?.message ?? e));
      }
    }
  };

  const startMkdir = () => setNaming({ mode: 'mkdir', path: trail.slice(1).join('/'), value: '' });

  const commitName = () => {
    if (!naming) {
      return;
    }
    const name = naming.value.trim();
    const share = trail[0];
    if (!name || !share) {
      return;
    }
    const op =
      naming.mode === 'mkdir'
        ? { op: 'Mkdir', share, parent: naming.path, name }
        : { op: 'Rename', share, path: naming.path, new_name: name };
    const msg =
      naming.mode === 'mkdir'
        ? t('Ordner „{name}" wird auf {device} angelegt.', { name, device: device.name })
        : t('Wird auf {device} umbenannt.', { device: device.name });
    setNaming(null);
    runOp(op, msg);
  };

  /** Lange drücken auf einen Ordner (nur innerhalb einer Freigabe): umbenennen, in den Papierkorb. */
  const dirActions = (name: string) => {
    const path = relOf(name);
    const share = trail[0];
    Alert.alert(name, undefined, [
      { text: t('Umbenennen'), onPress: () => setNaming({ mode: 'rename', path, value: name }) },
      {
        text: t('In den Papierkorb'),
        style: 'destructive',
        onPress: () =>
          runOp({ op: 'Trash', share, paths: [path] }, t('In den Papierkorb auf {device} verschoben.', { device: device.name })),
      },
      { text: t('Abbrechen'), style: 'cancel' },
    ]);
  };

  const back = useCallback(() => {
    if (trail.length === 0) {
      onClose();
    } else {
      setDir('back');
      setTrail((x) => x.slice(0, -1));
    }
    return true;
  }, [trail.length, onClose]);
  useEffect(() => {
    const sub = BackHandler.addEventListener('hardwareBackPress', back);
    return () => sub.remove();
  }, [back]);

  const enter = (name: string) => {
    setDir('forward');
    setTrail((x) => [...x, name]);
  };

  const fetchTo = async (item: CatalogItem, keep: boolean): Promise<string> => {
    if (keep) {
      const r = await request<{ path?: string; job_id?: number }>({ Download: { target: item.hash, output: null, force: false } });
      if (!r?.path) {
        throw new Error(t('Gerät nicht erreichbar – die Datei wird geladen, sobald es wieder da ist.'));
      }
      return r.path;
    }
    const out = cachePath(await core.cacheDir(), item);
    if (!out) {
      throw new Error(t('Ungültiger Katalogeintrag.'));
    }
    const r = await request<{ path?: string }>({ Download: { target: item.hash, output: out, force: true } });
    if (!r?.path) {
      throw new Error(t('Gerät nicht erreichbar.'));
    }
    return r.path;
  };

  /** Archiv direkt auf dem anderen Gerät entpacken (Fernoperation, braucht dort files.write). */
  const extractThere = async (item: CatalogItem, password?: string) => {
    if (!item.share || !item.rel_path) {
      notify(t('Nur Dateien in Freigaben lassen sich dort entpacken.'));
      return;
    }
    setBusy(item.hash);
    try {
      await request({
        RemoteOp: { device: device.node_id, op: { op: 'Extract', share: item.share, archive: item.rel_path, ...(password ? { password } : {}) } },
      });
      notify(t('Auf {device} entpackt. Der Ordner erscheint nach dem nächsten Abgleich.', { device: device.name }));
    } catch (e: any) {
      if (e?.code === 'PasswordRequired') {
        setPw({ item, wrong: !!password, value: '' });
      } else {
        notify(String(e?.message ?? e));
      }
    } finally {
      setBusy(null);
    }
  };

  const tapFile = (item: CatalogItem) => {
    if (!ARCHIVE.test(item.name)) {
      openFile(item);
      return;
    }
    Alert.alert(item.name, undefined, [
      { text: t('Abbrechen'), style: 'cancel' },
      { text: t('Herunterladen'), onPress: () => download(item) },
      { text: t('Auf {device} entpacken', { device: device.name }), onPress: () => extractThere(item) },
    ]);
  };

  const openFile = async (item: CatalogItem) => {
    setBusy(item.hash);
    try {
      if (isVideo(item.name)) {
        const r = await request<{ url: string }>({ StreamUrl: { target: item.hash } });
        onStream(r.url, item.name);
      } else {
        onOpen(await fetchTo(item, false), item.name);
      }
    } catch (e: any) {
      notify(String(e?.message ?? e));
    } finally {
      setBusy(null);
    }
  };
  const download = async (item: CatalogItem) => {
    setBusy(item.hash);
    try {
      const path = await fetchTo(item, true);
      notify(t('Heruntergeladen: {name}', { name: path.slice(path.lastIndexOf('/') + 1) }));
    } catch (e: any) {
      notify(String(e?.message ?? e));
    } finally {
      setBusy(null);
    }
  };

  /** Office-Datei in OnlyOffice öffnen: erst zum Bearbeiten, sonst (ohne Schreibrecht) nur ansehen. */
  const openOffice = async (item: CatalogItem) => {
    if (!item.share || !item.rel_path) {
      return;
    }
    const share = item.share;
    const path = item.rel_path;
    const ask = (write: boolean) =>
      request<OfficeSession>({ RemoteOfficeOpen: { device: device.node_id, share, path, write } });
    setBusy(item.hash);
    try {
      let session: OfficeSession;
      try {
        session = await ask(true);
      } catch (e: any) {
        // Kein Schreibrecht? Dann nur ansehen.
        if (e?.code === 'PermissionDenied') {
          session = await ask(false);
          notify(t('Nur Ansehen – dir fehlt das Recht zum Bearbeiten auf diesem Gerät.'));
        } else {
          throw e;
        }
      }
      setOffice({ session, name: item.name });
    } catch (e: any) {
      if (e?.code === 'Unavailable') {
        notify(t('OnlyOffice ist auf „{name}" nicht eingerichtet.', { name: device.name }));
      } else {
        notify(String(e?.message ?? e));
      }
    } finally {
      setBusy(null);
    }
  };

  /** Lange drücken: öffnen/herunterladen oder (für Dateien in einer Freigabe) als Link teilen. */
  const fileActions = (item: CatalogItem) => {
    const opts: { text: string; style?: 'cancel' | 'destructive'; onPress?: () => void }[] = [
      { text: t('Herunterladen'), onPress: () => download(item) },
    ];
    if (OFFICE.test(item.name) && item.share && item.rel_path) {
      opts.push({ text: t('Mit OnlyOffice öffnen'), onPress: () => openOffice(item) });
    }
    if (item.share && item.rel_path) {
      opts.push({
        text: t('Als Link teilen'),
        onPress: () => setLinkTarget({ share: item.share!, path: item.rel_path!, name: item.name }),
      });
      opts.push({ text: t('Umbenennen'), onPress: () => setNaming({ mode: 'rename', path: item.rel_path!, value: item.name }) });
      opts.push({
        text: t('In den Papierkorb'),
        style: 'destructive',
        onPress: () =>
          runOp(
            { op: 'Trash', share: item.share!, paths: [item.rel_path!] },
            t('In den Papierkorb auf {device} verschoben.', { device: device.name }),
          ),
      });
    }
    opts.push({ text: t('Abbrechen'), style: 'cancel' });
    Alert.alert(item.name, undefined, opts);
  };

  /** Ordner dieses Geräts hier offline halten – auf Wunsch in beide Richtungen (Zwei-Wege-Sync). */
  const keepInSync = () => {
    const target = `${device.node_id}:${trail.join('/')}`;
    const add = (twoWay: boolean) =>
      request({ PinAdd: { target, two_way: twoWay } })
        .then(() => notify(twoWay ? t('„{name}“ wird synchron gehalten.', { name: trail[trail.length - 1] }) : t('„{name}“ ist jetzt offline verfügbar.', { name: trail[trail.length - 1] })))
        .catch((e) => notify(String(e?.message ?? e)));
    Alert.alert(
      t('Ordner synchron halten'),
      t('„{name}“ wird in Snap/{device} auf diesem Gerät gespiegelt.\n\nIn beide Richtungen: Änderungen hier gehen zurück zu {device} (dort „Dateien ändern“ und „In den Papierkorb“ erlauben). Gelöschtes landet im Papierkorb, bei vielen Löschungen fragt Snap nach.', { name: trail[trail.length - 1], device: device.name }),
      [
        { text: t('Abbrechen'), style: 'cancel' },
        { text: t('Nur herunterladen'), onPress: () => add(false) },
        { text: t('Beide Richtungen'), onPress: () => add(true) },
      ],
    );
  };

  const title = trail.length ? trail[trail.length - 1] : device.name;
  const crumb = trail.length ? [device.name, ...trail.slice(0, -1)].join(' › ') : device.online ? t('Verbunden') : t('Nicht verbunden');
  const empty = useMemo(() => rows !== null && rows.length === 0, [rows]);

  return (
    <Animated.View key={trail.join('/')} entering={m(pageIn(dir))} style={s.fill}>
      <View style={s.head}>
        <Pressable onPress={back} style={s.backBtn} accessibilityLabel={t('Zurück')} android_ripple={{ color: theme.accentSoft as string, borderless: true }}>
          <Icon name="back" color={theme.text as string} />
        </Pressable>
        <View style={s.grow}>
          <Text style={s.title} numberOfLines={1}>{title}</Text>
          <Text style={s.crumb} numberOfLines={1}>{crumb}</Text>
        </View>
        {trail.length > 0 && (
          <Pressable onPress={startMkdir} style={s.backBtn} accessibilityLabel={t('Neuer Ordner')} android_ripple={{ color: theme.accentSoft as string, borderless: true }}>
            <Icon name="plus" color={theme.text2 as string} />
          </Pressable>
        )}
        <Pressable onPress={() => setManageLinks(true)} style={s.backBtn} accessibilityLabel={t('Geteilte Links')} android_ripple={{ color: theme.accentSoft as string, borderless: true }}>
          <Icon name="link" color={theme.text2 as string} />
        </Pressable>
        {trail.length > 0 && (
          <Pressable onPress={keepInSync} style={s.backBtn} accessibilityLabel={t('Ordner synchron halten')} android_ripple={{ color: theme.accentSoft as string, borderless: true }}>
            <Icon name="restore" color={theme.text2 as string} />
          </Pressable>
        )}
      </View>
      {error ? (
        <Text style={s.note}>{error}</Text>
      ) : rows === null ? (
        <ActivityIndicator style={s.loading} color={theme.accent as string} />
      ) : empty ? (
        <Text style={s.note}>{trail.length ? t('Dieser Ordner ist leer.') : t('Dieses Gerät gibt noch keine Ordner frei. Auf dem anderen Gerät: in „Dateien“ einen Ordner lange drücken › „Für Geräte freigeben“ – oder dort unter Einstellungen › Geräte auswählen.')}</Text>
      ) : (
        <FlatList
          data={rows}
          keyExtractor={(r) => (r.kind === 'dir' ? `d:${r.name}` : `f:${r.item.hash}:${r.item.rel_path ?? r.item.name}`)}
          onEndReached={more}
          onEndReachedThreshold={0.5}
          renderItem={({ item: r }) =>
            r.kind === 'dir' ? (
              <Tap
                theme={theme}
                onPress={() => enter(r.name)}
                onLongPress={trail.length > 0 ? () => dirActions(r.name) : undefined}
                style={s.row}
                label={r.name}
              >
                <Glyph name={r.name} dir theme={theme} />
                <Text style={[s.name, s.grow]} numberOfLines={1}>{r.name}</Text>
                <Icon name="chevron" size={20} color={theme.text3 as string} />
              </Tap>
            ) : (
              <Tap theme={theme} onPress={() => tapFile(r.item)} onLongPress={() => fileActions(r.item)} style={s.row} label={r.item.name}>
                <Glyph name={r.item.name} dir={false} theme={theme} />
                <View style={s.grow}>
                  <Text style={s.name} numberOfLines={1}>{r.item.name}</Text>
                  <Text style={s.meta}>{humanSize(r.item.size, locale())}</Text>
                </View>
                {busy === r.item.hash ? (
                  <ActivityIndicator color={theme.accent as string} />
                ) : (
                  <Pressable onPress={() => download(r.item)} style={s.dl} accessibilityLabel={t('Herunterladen')} hitSlop={8}>
                    <Icon name="download" size={22} color={theme.accent as string} />
                  </Pressable>
                )}
              </Tap>
            )
          }
        />
      )}
      <Modal visible={!!pw} transparent animationType="fade" statusBarTranslucent onRequestClose={() => setPw(null)}>
        <View style={s.modalBg}>
          <View style={s.modal}>
            <Text style={s.title}>{t('Passwort')}</Text>
            <Text style={s.meta}>{pw?.wrong ? t('Falsches Passwort.') : t('„{name}“ ist mit einem Passwort geschützt.', { name: pw?.item.name ?? '' })}</Text>
            <TextInput
              autoFocus
              secureTextEntry
              autoCorrect={false}
              autoCapitalize="none"
              value={pw?.value}
              onChangeText={(v) => setPw((x) => (x ? { ...x, value: v } : x))}
              style={s.input}
              accessibilityLabel={t('Passwort')}
            />
            <View style={s.modalBtns}>
              <Pressable onPress={() => setPw(null)} style={s.modalBtn} accessibilityRole="button">
                <Text style={s.modalBtnText}>{t('Abbrechen')}</Text>
              </Pressable>
              <Pressable
                onPress={() => pw && pw.value && (setPw(null), extractThere(pw.item, pw.value))}
                disabled={!pw?.value}
                style={s.modalBtn}
                accessibilityRole="button"
              >
                <Text style={[s.modalBtnText, s.strong]}>{t('Entpacken')}</Text>
              </Pressable>
            </View>
          </View>
        </View>
      </Modal>

      <Modal visible={!!naming} transparent animationType="fade" statusBarTranslucent onRequestClose={() => setNaming(null)}>
        <View style={s.modalBg}>
          <View style={s.modal}>
            <Text style={s.title}>{naming?.mode === 'mkdir' ? t('Neuer Ordner') : t('Umbenennen')}</Text>
            <TextInput
              autoFocus
              selectTextOnFocus
              autoCorrect={false}
              value={naming?.value}
              onChangeText={(v) => setNaming((x) => (x ? { ...x, value: v } : x))}
              onSubmitEditing={commitName}
              style={s.input}
              accessibilityLabel={naming?.mode === 'mkdir' ? t('Neuer Ordner') : t('Umbenennen')}
            />
            <View style={s.modalBtns}>
              <Pressable onPress={() => setNaming(null)} style={s.modalBtn} accessibilityRole="button">
                <Text style={s.modalBtnText}>{t('Abbrechen')}</Text>
              </Pressable>
              <Pressable onPress={commitName} disabled={!naming?.value.trim()} style={s.modalBtn} accessibilityRole="button">
                <Text style={[s.modalBtnText, s.strong]}>{t('Speichern')}</Text>
              </Pressable>
            </View>
          </View>
        </View>
      </Modal>

      {(linkTarget || manageLinks) && (
        <ServerLinks
          device={{ node_id: device.node_id, name: device.name }}
          target={linkTarget}
          theme={theme}
          notify={notify}
          onClose={() => {
            setLinkTarget(null);
            setManageLinks(false);
          }}
        />
      )}

      {office && (
        <OfficeEditor session={office.session} name={office.name} theme={theme} notify={notify} onClose={() => setOffice(null)} />
      )}
    </Animated.View>
  );
}

const styles = themed((th: Theme) =>
  StyleSheet.create({
    fill: { flex: 1, backgroundColor: th.bg },
    grow: { flex: 1 },
    head: { flexDirection: 'row', alignItems: 'center', paddingHorizontal: 4, minHeight: 60 },
    backBtn: { width: 48, height: 48, borderRadius: 24, justifyContent: 'center', alignItems: 'center' },
    title: { color: th.text, fontSize: 18, lineHeight: 24, fontWeight: '700' },
    crumb: { color: th.text3, fontSize: 12, lineHeight: 16 },
    loading: { marginTop: 48 },
    note: { color: th.text2, fontSize: 14, lineHeight: 20, textAlign: 'center', padding: 40 },
    row: { flexDirection: 'row', alignItems: 'center', gap: 16, paddingLeft: 16, paddingRight: 8, minHeight: 64 },
    name: { color: th.text, fontSize: 16, lineHeight: 22 },
    meta: { color: th.text3, fontSize: 13, lineHeight: 18 },
    dl: { width: 48, height: 48, justifyContent: 'center', alignItems: 'center' },
    modalBg: { flex: 1, backgroundColor: 'rgba(10,10,9,0.42)', justifyContent: 'center', padding: 24 },
    modal: { backgroundColor: th.surface, borderRadius: 16, paddingHorizontal: 24, paddingTop: 22, paddingBottom: 12, gap: 10 },
    input: { color: th.text, fontSize: 16, borderBottomWidth: 1.5, borderBottomColor: th.accent, paddingVertical: 8 },
    modalBtns: { flexDirection: 'row', justifyContent: 'flex-end', gap: 4, marginTop: 6 },
    modalBtn: { minHeight: 48, paddingHorizontal: 14, justifyContent: 'center' },
    modalBtnText: { color: th.accent, fontSize: 15 },
    strong: { fontWeight: '700' },
  }),
);
