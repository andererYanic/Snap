// Öffentliche Freigabe-Links für Dateien auf einem gekoppelten Gerät (z. B. dem Server) – für
// Leute ohne Snap. Das Zielgerät verschlüsselt die Datei mit seinen eigenen Zugangsdaten und gibt
// nur den fertigen Link zurück; der Schlüssel steht nur im Link hinter „#". Diese Oberfläche nutzt
// die geprüften Fern-Befehle RemoteLinkSetup/Create/List/Revoke – keine Zugangsdaten auf dem Handy.
import { useCallback, useEffect, useMemo, useState } from 'react';
import { ActivityIndicator, BackHandler, Modal, Pressable, ScrollView, StatusBar, StyleSheet, View } from 'react-native';
import * as core from './core';
import { CoreError, request } from './core';
import { t } from './i18n';
import { Text, TextInput } from './text';
import type { Theme } from './theme';
import { themed } from './ui';
import { Icon } from './Icon';

interface LinkInfo {
  id: string;
  url: string;
  name: string;
  size: number;
  created_at: number;
  expires_at: number;
  max_downloads: number | null;
  password: boolean;
  state: string;
}
type Target = { share: string; path: string; name: string };

export default function ServerLinks({ device, target, theme, notify, onClose }: {
  device: { node_id: string; name: string };
  target?: Target | null;
  theme: Theme;
  notify: (text: string) => void;
  onClose: () => void;
}) {
  const s = useMemo(() => styles(theme), [theme]);
  const [view, setView] = useState<'create' | 'manage' | 'setup' | 'result'>(target ? 'create' : 'manage');
  const [busy, setBusy] = useState(false);
  const [link, setLink] = useState<LinkInfo | null>(null);
  const [links, setLinks] = useState<LinkInfo[] | null>(null);

  // Link erstellen
  const [days, setDays] = useState('7');
  const [max, setMax] = useState('');
  const [pw, setPw] = useState('');

  // Ziel einrichten (die Zugangsdaten bleiben auf dem Zielgerät)
  const [base, setBase] = useState('');
  const [endpoint, setEndpoint] = useState('');
  const [bucket, setBucket] = useState('');
  const [key, setKey] = useState('');
  const [secret, setSecret] = useState('');

  const loadLinks = useCallback(async () => {
    try {
      const r = await request<{ items: LinkInfo[] }>({ RemoteLinkList: { device: device.node_id } });
      setLinks(r.items ?? []);
    } catch (e: any) {
      if (e instanceof CoreError && e.code === 'Unavailable') {
        setLinks([]);
      } else {
        notify(e?.message ?? String(e));
        setLinks([]);
      }
    }
  }, [device.node_id, notify]);

  useEffect(() => {
    if (view === 'manage') {
      loadLinks();
    }
  }, [view, loadLinks]);

  const back = useCallback(() => {
    if (view === 'setup' || view === 'result') {
      setView(target ? 'create' : 'manage');
    } else {
      onClose();
    }
    return true;
  }, [view, target, onClose]);
  useEffect(() => {
    const sub = BackHandler.addEventListener('hardwareBackPress', back);
    return () => sub.remove();
  }, [back]);

  const d = Number(days);
  const m = max.trim() === '' ? null : Number(max);
  const createValid =
    Number.isInteger(d) &&
    d >= 1 &&
    d <= 365 &&
    (m === null || (Number.isInteger(m) && m >= 1 && m <= 10000)) &&
    (pw === '' || pw.length >= 8);
  const setupValid =
    base.startsWith('https://') && endpoint.startsWith('https://') && !!bucket.trim() && !!key.trim() && !!secret.trim();

  const createLink = async () => {
    if (!target || !createValid || busy) {
      return;
    }
    setBusy(true);
    try {
      const info = await request<LinkInfo>({
        RemoteLinkCreate: {
          device: device.node_id,
          share: target.share,
          path: target.path,
          days: d,
          max_downloads: m,
          password: pw || null,
        },
      });
      setLink(info);
      setView('result');
      await core.copyText(info.url).catch(() => {});
      notify(t('Link erstellt und kopiert.'));
    } catch (e: any) {
      if (e instanceof CoreError && e.code === 'Unavailable') {
        notify(t('Für „{name}" ist noch kein Link-Ziel eingerichtet.', { name: device.name }));
        setView('setup');
      } else {
        notify(e?.message ?? String(e));
      }
    } finally {
      setBusy(false);
    }
  };

  const saveSetup = async () => {
    if (!setupValid || busy) {
      return;
    }
    setBusy(true);
    try {
      await request({
        RemoteLinkSetup: {
          device: device.node_id,
          settings: {
            base_url: base.trim(),
            s3: {
              endpoint: endpoint.trim(),
              bucket: bucket.trim(),
              region: 'auto',
              access_key_id: key.trim(),
              secret_access_key: secret,
            },
          },
        },
      });
      setSecret('');
      notify(t('Link-Ziel auf „{name}" eingerichtet.', { name: device.name }));
      setView(target ? 'create' : 'manage');
    } catch (e: any) {
      notify(e?.message ?? String(e));
    } finally {
      setBusy(false);
    }
  };

  const revoke = async (l: LinkInfo) => {
    setBusy(true);
    try {
      await request({ RemoteLinkRevoke: { device: device.node_id, id: l.id } });
      notify(t('Link widerrufen.'));
      loadLinks();
    } catch (e: any) {
      notify(e?.message ?? String(e));
    } finally {
      setBusy(false);
    }
  };

  const title =
    view === 'setup'
      ? t('Link-Ziel einrichten')
      : view === 'result'
        ? t('Link fertig')
        : view === 'manage'
          ? t('Geteilte Links')
          : t('Als Link teilen');

  const field = (label: string, value: string, onChangeText: (v: string) => void, opts?: { ph?: string; secure?: boolean; keyboard?: 'default' | 'url' | 'numeric' }) => (
    <View style={s.field}>
      <Text style={s.label}>{label}</Text>
      <TextInput
        value={value}
        onChangeText={onChangeText}
        placeholder={opts?.ph}
        placeholderTextColor={theme.text3 as string}
        secureTextEntry={opts?.secure}
        autoCapitalize="none"
        autoCorrect={false}
        keyboardType={opts?.keyboard === 'url' ? 'url' : opts?.keyboard === 'numeric' ? 'numeric' : 'default'}
        style={s.input}
      />
    </View>
  );

  return (
    <Modal visible animationType="slide" onRequestClose={() => { back(); }} statusBarTranslucent>
      <View style={s.root}>
        <StatusBar barStyle={theme.dark ? 'light-content' : 'dark-content'} />
        <View style={s.header}>
          <Pressable onPress={back} style={s.iconBtn} accessibilityLabel={t('Zurück')} accessibilityRole="button">
            <Icon name="back" color={theme.text as string} />
          </Pressable>
          <Text style={s.title} numberOfLines={1}>{title}</Text>
          {view === 'manage' ? (
            <Pressable onPress={() => setView('setup')} style={s.headerText} accessibilityRole="button">
              <Text style={s.link}>{t('Ziel')}</Text>
            </Pressable>
          ) : null}
        </View>

        <ScrollView style={s.fill} contentContainerStyle={s.body} keyboardShouldPersistTaps="handled">
          {view === 'create' && target ? (
            <>
              <Text style={s.fileName} numberOfLines={2}>{target.name}</Text>
              <Text style={s.hint}>{t('Erzeugt einen Link, den auch Leute ohne Snap öffnen können. Die Datei wird verschlüsselt auf das Link-Ziel von „{name}" geladen; der Schlüssel steht nur im Link.', { name: device.name })}</Text>
              {field(t('Gültig für (Tage)'), days, setDays, { keyboard: 'numeric', ph: '7' })}
              {field(t('Höchstzahl Downloads (optional)'), max, setMax, { keyboard: 'numeric', ph: t('unbegrenzt') })}
              {field(t('Passwort (optional, mind. 8 Zeichen)'), pw, setPw, { secure: true })}
              <Pressable onPress={createLink} disabled={!createValid || busy} style={[s.primary, (!createValid || busy) && s.off]} accessibilityRole="button">
                {busy ? <ActivityIndicator color={theme.onAccent as string} /> : <Text style={s.primaryText}>{t('Link erstellen')}</Text>}
              </Pressable>
              <Pressable onPress={() => setView('manage')} style={s.ghost} accessibilityRole="button">
                <Text style={s.ghostText}>{t('Geteilte Links verwalten')}</Text>
              </Pressable>
            </>
          ) : view === 'result' && link ? (
            <>
              <Text style={s.fileName} numberOfLines={2}>{link.name}</Text>
              <Text style={s.urlBox} selectable>{link.url}</Text>
              <Text style={s.hint}>
                {link.password ? t('Mit Passwort. ') : ''}
                {t('Der Link enthält den Schlüssel hinter „#" – gib ihn nur weiter, wenn die Datei geteilt werden darf. Jederzeit widerrufbar.')}
              </Text>
              <Pressable onPress={() => core.copyText(link.url).then(() => notify(t('Kopiert.'))).catch(() => {})} style={s.primary} accessibilityRole="button">
                <Text style={s.primaryText}>{t('Link kopieren')}</Text>
              </Pressable>
              <Pressable onPress={() => core.openLink(link.url).catch(() => {})} style={s.ghost} accessibilityRole="button">
                <Text style={s.ghostText}>{t('Im Browser öffnen')}</Text>
              </Pressable>
              <Pressable onPress={() => setView(target ? 'create' : 'manage')} style={s.ghost} accessibilityRole="button">
                <Text style={s.ghostText}>{t('Fertig')}</Text>
              </Pressable>
            </>
          ) : view === 'setup' ? (
            <>
              <Text style={s.hint}>{t('Einmalig: Snap lädt verschlüsselte Dateien zu einem S3-kompatiblen Speicher (z. B. Cloudflare R2) und veröffentlicht sie über deine Worker-Adresse. Die Zugangsdaten bleiben auf „{name}" und werden nie wieder angezeigt. Anleitung: gateway/cloudflare/README.md.', { name: device.name })}</Text>
              {field(t('Link-Adresse (Worker)'), base, setBase, { keyboard: 'url', ph: 'https://share.example.de' })}
              {field(t('S3-Endpunkt'), endpoint, setEndpoint, { keyboard: 'url', ph: 'https://….r2.cloudflarestorage.com' })}
              {field(t('Bucket'), bucket, setBucket)}
              {field(t('Zugangsschlüssel-ID'), key, setKey)}
              {field(t('Geheimer Schlüssel'), secret, setSecret, { secure: true })}
              <Pressable onPress={saveSetup} disabled={!setupValid || busy} style={[s.primary, (!setupValid || busy) && s.off]} accessibilityRole="button">
                {busy ? <ActivityIndicator color={theme.onAccent as string} /> : <Text style={s.primaryText}>{t('Einrichten')}</Text>}
              </Pressable>
            </>
          ) : (
            // manage
            links === null ? (
              <ActivityIndicator style={s.loading} color={theme.accent as string} />
            ) : links.length === 0 ? (
              <Text style={s.note}>{t('Noch keine Links geteilt. Öffne eine Datei auf „{name}" und wähle „Als Link teilen".', { name: device.name })}</Text>
            ) : (
              links.map((l) => (
                <View key={l.id} style={s.row}>
                  <View style={s.grow}>
                    <Text style={s.name} numberOfLines={1}>{l.name}</Text>
                    <Text style={s.meta} numberOfLines={1}>
                      {l.state === 'revoked' ? t('widerrufen') : l.state === 'expired' ? t('abgelaufen') : t('aktiv')}
                      {l.password ? t(' · Passwort') : ''}
                    </Text>
                  </View>
                  {l.state === 'active' ? (
                    <>
                      <Pressable onPress={() => core.copyText(l.url).then(() => notify(t('Kopiert.'))).catch(() => {})} style={s.rowBtn} accessibilityLabel={t('Link kopieren')}>
                        <Icon name="copy" size={20} color={theme.accent as string} />
                      </Pressable>
                      <Pressable onPress={() => revoke(l)} disabled={busy} style={s.rowBtn} accessibilityLabel={t('Widerrufen')}>
                        <Icon name="trash" size={20} color={theme.danger as string} />
                      </Pressable>
                    </>
                  ) : null}
                </View>
              ))
            )
          )}
        </ScrollView>
      </View>
    </Modal>
  );
}

const styles = themed((th: Theme) =>
  StyleSheet.create({
    root: { flex: 1, backgroundColor: th.bg },
    fill: { flex: 1 },
    grow: { flex: 1 },
    header: { flexDirection: 'row', alignItems: 'center', paddingTop: 36, paddingHorizontal: 4, paddingBottom: 4, minHeight: 92 },
    iconBtn: { width: 48, height: 48, borderRadius: 24, justifyContent: 'center', alignItems: 'center' },
    title: { flex: 1, color: th.text, fontSize: 18, lineHeight: 24, fontWeight: '700', marginHorizontal: 4 },
    headerText: { minHeight: 44, paddingHorizontal: 14, justifyContent: 'center' },
    link: { color: th.accent, fontSize: 15, fontWeight: '600' },
    body: { paddingHorizontal: 18, paddingTop: 6, paddingBottom: 60 },
    fileName: { color: th.text, fontSize: 18, fontWeight: '700', marginBottom: 8 },
    hint: { color: th.text2, fontSize: 13, lineHeight: 19, marginBottom: 14 },
    field: { marginBottom: 12 },
    label: { color: th.text2, fontSize: 13, marginBottom: 5 },
    input: { backgroundColor: th.surface2, color: th.text, borderRadius: 10, paddingHorizontal: 12, paddingVertical: 10, fontSize: 15, minHeight: 44 },
    urlBox: { backgroundColor: th.surface2, color: th.text, borderRadius: 10, padding: 12, fontSize: 13, marginBottom: 12 },
    primary: { marginTop: 10, minHeight: 52, borderRadius: 14, backgroundColor: th.accent, justifyContent: 'center', alignItems: 'center' },
    primaryText: { color: th.onAccent, fontSize: 16, fontWeight: '700' },
    off: { opacity: 0.5 },
    ghost: { marginTop: 10, minHeight: 48, borderRadius: 12, justifyContent: 'center', alignItems: 'center' },
    ghostText: { color: th.accent, fontSize: 15, fontWeight: '600' },
    loading: { marginTop: 48 },
    note: { color: th.text2, fontSize: 14, lineHeight: 20, textAlign: 'center', padding: 36 },
    row: { flexDirection: 'row', alignItems: 'center', gap: 8, paddingVertical: 12, borderBottomWidth: StyleSheet.hairlineWidth, borderBottomColor: th.line },
    name: { color: th.text, fontSize: 15, lineHeight: 20 },
    meta: { color: th.text3, fontSize: 12, lineHeight: 16 },
    rowBtn: { width: 44, height: 44, borderRadius: 22, justifyContent: 'center', alignItems: 'center' },
  }),
);
