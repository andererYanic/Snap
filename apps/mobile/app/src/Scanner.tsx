// Dokumentenscanner: Seiten mit der System-Kamera aufnehmen, je Seite mit dem vorhandenen
// Bildeditor begradigen/säubern und als PDF speichern/teilen. Keine Google-Dienste, keine
// Kamera-Bibliothek – die Aufnahme übernimmt die installierte Kamera-App (ACTION_IMAGE_CAPTURE).
import { useState } from 'react';
import { ActivityIndicator, Image, Modal, Pressable, ScrollView, StatusBar, StyleSheet, View } from 'react-native';
import * as core from './core';
import Editor from './Editor';
import { t } from './i18n';
import { Icon } from './Icon';
import { Text } from './text';
import type { Theme } from './theme';
import { themed } from './ui';
import { buildScanPdfBase64 } from './scanPdf';

interface Page {
  path: string;
  v: number; // Version, um den Bild-Cache nach dem Bearbeiten zu umgehen
}

export default function Scanner({ theme, onClose, notify }: {
  theme: Theme;
  onClose: () => void;
  notify: (text: string) => void;
}) {
  const s = styles(theme);
  const [pages, setPages] = useState<Page[]>([]);
  const [busy, setBusy] = useState(false);
  const [editing, setEditing] = useState<{ index: number; path: string } | null>(null);

  const addPage = async () => {
    setBusy(true);
    try {
      const path = await core.scanCapture();
      if (path) {
        setPages((ps) => [...ps, { path, v: 0 }]);
      }
    } catch (e: any) {
      notify(String(e?.message ?? e ?? t('Aufnahme fehlgeschlagen.')));
    } finally {
      setBusy(false);
    }
  };

  const removePage = (i: number) => setPages((ps) => ps.filter((_, k) => k !== i));
  const move = (i: number, d: -1 | 1) =>
    setPages((ps) => {
      const j = i + d;
      if (j < 0 || j >= ps.length) return ps;
      const n = ps.slice();
      [n[i], n[j]] = [n[j], n[i]];
      return n;
    });

  const exportPdf = async () => {
    if (pages.length === 0) return;
    setBusy(true);
    let step = t('PDF erzeugen');
    try {
      const b64 = await buildScanPdfBase64(pages.map((p) => p.path));
      step = t('PDF speichern');
      const stamp = new Date().toISOString().slice(0, 10);
      const path = await core.writeCacheFile(`Scan-${stamp}.pdf`, b64);
      step = t('PDF teilen');
      await core.shareFiles([path]);
    } catch (e: any) {
      const why = String(e?.message ?? e ?? '').slice(0, 160);
      notify(t('Das PDF konnte nicht erstellt werden ({step}): {why}', { step, why }));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal visible animationType="slide" onRequestClose={onClose} statusBarTranslucent>
      <View style={s.root}>
        <StatusBar barStyle={theme.dark ? 'light-content' : 'dark-content'} />
        <View style={s.top}>
          <Pressable onPress={onClose} style={s.btn} accessibilityLabel={t('Zurück')}>
            <Icon name="back" color={theme.text as string} />
          </Pressable>
          <Text style={[s.title, s.grow]} numberOfLines={1}>{t('Dokument scannen')}</Text>
          {pages.length > 0 && (
            <Pressable onPress={exportPdf} disabled={busy} style={s.btn} accessibilityLabel={t('Als PDF')}>
              <Icon name="share" color={theme.accent as string} />
            </Pressable>
          )}
        </View>

        <ScrollView contentContainerStyle={s.list}>
          {pages.length === 0 && (
            <Text style={s.hint}>{t('Noch keine Seite. Tippe auf „Seite aufnehmen“, um mit der Kamera zu beginnen.')}</Text>
          )}
          {pages.map((p, i) => (
            <View key={`${p.path}-${p.v}`} style={s.card}>
              <Image source={{ uri: `file://${p.path}?v=${p.v}` }} style={s.thumb} resizeMode="contain" />
              <View style={s.rowBtns}>
                <Text style={[s.pageNo, s.grow]}>{t('Seite {n}', { n: i + 1 })}</Text>
                <Pressable onPress={() => move(i, -1)} disabled={i === 0} style={s.mini} accessibilityLabel={t('Nach oben')}>
                  <Icon name="up" color={theme.text2 as string} />
                </Pressable>
                <Pressable onPress={() => move(i, 1)} disabled={i === pages.length - 1} style={s.mini} accessibilityLabel={t('Nach unten')}>
                  <Icon name="down" color={theme.text2 as string} />
                </Pressable>
                <Pressable onPress={() => setEditing({ index: i, path: p.path })} style={s.mini} accessibilityLabel={t('Bearbeiten')}>
                  <Icon name="edit" color={theme.text2 as string} />
                </Pressable>
                <Pressable onPress={() => removePage(i)} style={s.mini} accessibilityLabel={t('Entfernen')}>
                  <Icon name="trash" color={theme.danger as string} />
                </Pressable>
              </View>
            </View>
          ))}
        </ScrollView>

        <View style={s.bottom}>
          <Pressable onPress={addPage} disabled={busy} style={s.add}>
            {busy ? <ActivityIndicator color={theme.onAccent as string} /> : <Text style={s.addText}>{t('Seite aufnehmen')}</Text>}
          </Pressable>
        </View>
      </View>

      {editing && (
        <Editor
          path={editing.path}
          name="scan.jpg"
          notify={(text) => notify(text)}
          onClose={(changed) => {
            const idx = editing.index;
            setEditing(null);
            if (changed) {
              setPages((ps) => ps.map((p, k) => (k === idx ? { ...p, v: p.v + 1 } : p)));
            }
          }}
        />
      )}
    </Modal>
  );
}

const styles = themed((th) =>
  StyleSheet.create({
    root: { flex: 1, backgroundColor: th.bg },
    top: { flexDirection: 'row', alignItems: 'center', paddingTop: 36, paddingHorizontal: 4, gap: 4 },
    btn: { width: 48, height: 48, borderRadius: 24, justifyContent: 'center', alignItems: 'center' },
    title: { color: th.text, fontSize: 18, lineHeight: 24, fontWeight: '700' },
    grow: { flex: 1 },
    list: { padding: 16, gap: 16 },
    hint: { color: th.text2, fontSize: 15, lineHeight: 22, textAlign: 'center', paddingVertical: 48 },
    card: { backgroundColor: th.card, borderRadius: 12, overflow: 'hidden' },
    thumb: { width: '100%', height: 260, backgroundColor: th.surface2 },
    rowBtns: { flexDirection: 'row', alignItems: 'center', paddingHorizontal: 8, paddingVertical: 4 },
    pageNo: { color: th.text2, fontSize: 13, paddingLeft: 8 },
    mini: { width: 44, height: 44, justifyContent: 'center', alignItems: 'center' },
    bottom: { padding: 16 },
    add: { backgroundColor: th.accent, borderRadius: 12, height: 52, justifyContent: 'center', alignItems: 'center' },
    addText: { color: th.onAccent, fontSize: 16, fontWeight: '700' },
  }),
);
