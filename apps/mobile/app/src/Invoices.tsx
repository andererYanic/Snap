// Rechnungen schreiben und als PDF ausgeben – ohne Server, ohne fremde PDFs.
// PDF wird in JavaScript erzeugt (invoicePdf.ts), über core.writeCacheFile gespeichert und geteilt.
// Stammdaten (Absender, Konto, Grußzeile, Standardtexte) liegen nur lokal in den App-Einstellungen.
import { useEffect, useMemo, useRef, useState } from 'react';
import { ActivityIndicator, KeyboardAvoidingView, Modal, Platform, Pressable, ScrollView, StatusBar, StyleSheet, View } from 'react-native';
import { Text, TextInput } from './text';
import { Icon } from './Icon';
import * as core from './core';
import { t } from './i18n';
import type { Theme } from './theme';
import { themed } from './ui';
import {
  DEFAULT_TEXTS,
  InvoiceData,
  InvoiceItem,
  computeTotal,
  formatEuro,
  heute,
  naechsteNummer,
} from './invoice';
import { buildInvoicePdfBase64 } from './invoicePdf';

const PROFILE_KEY = 'rechnung_profil';

interface Profile {
  from: string;
  bank: string;
  gruss: string;
  intro: string;
  ust: string;
  bitte: string;
  schluss: string;
  lastNummer: string;
}

const emptyProfile: Profile = {
  from: '',
  bank: '',
  gruss: '',
  intro: DEFAULT_TEXTS.intro,
  ust: DEFAULT_TEXTS.ust,
  bitte: DEFAULT_TEXTS.bitte,
  schluss: DEFAULT_TEXTS.schluss,
  lastNummer: '',
};

function freshData(p: Profile): InvoiceData {
  return {
    from: p.from,
    bank: p.bank,
    gruss: p.gruss,
    intro: p.intro || DEFAULT_TEXTS.intro,
    ust: p.ust || DEFAULT_TEXTS.ust,
    bitte: p.bitte || DEFAULT_TEXTS.bitte,
    schluss: p.schluss || DEFAULT_TEXTS.schluss,
    to: '',
    datum: heute(),
    nummer: p.lastNummer ? naechsteNummer(p.lastNummer) : '',
    titel: '',
    items: [{ bez: '', datum: '', betrag: '' }],
  };
}

export default function Invoices({
  theme,
  notify,
  onClose,
}: {
  theme: Theme;
  notify: (msg: string) => void;
  onClose: () => void;
}) {
  const s = useMemo(() => styles(theme), [theme]);
  const [data, setData] = useState<InvoiceData>(() => freshData(emptyProfile));
  const [busy, setBusy] = useState(false);
  const profileRef = useRef<Profile>(emptyProfile);

  // Stammdaten laden und auf die neue Rechnung anwenden.
  useEffect(() => {
    let alive = true;
    core
      .getPref(PROFILE_KEY)
      .then((raw) => {
        if (!alive || !raw) {
          return;
        }
        try {
          const p = { ...emptyProfile, ...(JSON.parse(raw) as Partial<Profile>) };
          profileRef.current = p;
          setData(freshData(p));
        } catch {
          /* beschädigte Einstellung ignorieren */
        }
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  const set = (patch: Partial<InvoiceData>) => setData((d) => ({ ...d, ...patch }));
  const setItem = (i: number, patch: Partial<InvoiceItem>) =>
    setData((d) => ({ ...d, items: d.items.map((it, k) => (k === i ? { ...it, ...patch } : it)) }));
  const addItem = () => setData((d) => ({ ...d, items: [...d.items, { bez: '', datum: '', betrag: '' }] }));
  const delItem = (i: number) =>
    setData((d) => ({ ...d, items: d.items.length > 1 ? d.items.filter((_, k) => k !== i) : d.items }));

  const total = useMemo(() => formatEuro(computeTotal(data.items)), [data.items]);

  const saveProfile = () => {
    const p: Profile = {
      from: data.from,
      bank: data.bank,
      gruss: data.gruss,
      intro: data.intro,
      ust: data.ust,
      bitte: data.bitte,
      schluss: data.schluss,
      lastNummer: profileRef.current.lastNummer,
    };
    profileRef.current = p;
    core.setPref(PROFILE_KEY, JSON.stringify(p));
    notify(t('Meine Daten gespeichert.'));
  };

  const exportPdf = async () => {
    if (busy) {
      return;
    }
    setBusy(true);
    // Schritt für Schritt, damit eine Fehlermeldung sagt, woran es lag (statt pauschal).
    let step = t('PDF erzeugen');
    try {
      const b64 = await buildInvoicePdfBase64(data);
      step = t('PDF speichern');
      const nr = (data.nummer || 'Rechnung').replace(/[^0-9A-Za-z_-]/g, '-');
      const path = await core.writeCacheFile(`Rechnung-${nr}.pdf`, b64);
      // Zuletzt genutzte Nummer merken, damit die nächste Rechnung hochzählt.
      const p = { ...profileRef.current, lastNummer: data.nummer };
      profileRef.current = p;
      core.setPref(PROFILE_KEY, JSON.stringify(p));
      step = t('PDF teilen');
      await core.shareFiles([path]);
    } catch (e: any) {
      const why = String(e?.message ?? e ?? '').slice(0, 160);
      notify(t('Das PDF konnte nicht erstellt werden ({step}): {why}', { step, why }));
    } finally {
      setBusy(false);
    }
  };

  const field = (
    label: string,
    value: string,
    onChangeText: (v: string) => void,
    opts?: { multiline?: boolean; placeholder?: string; profil?: boolean; keyboard?: 'default' | 'numbers-and-punctuation' },
  ) => (
    <View style={s.field}>
      <Text style={s.label}>{label}</Text>
      <TextInput
        value={value}
        onChangeText={onChangeText}
        multiline={opts?.multiline}
        placeholder={opts?.placeholder}
        placeholderTextColor={theme.text3 as string}
        keyboardType={opts?.keyboard === 'numbers-and-punctuation' ? 'numbers-and-punctuation' : 'default'}
        style={[s.input, opts?.multiline && s.inputMulti, opts?.profil && s.inputProfil]}
      />
    </View>
  );

  return (
    <Modal visible animationType="slide" onRequestClose={onClose} statusBarTranslucent>
      <View style={s.root}>
        <StatusBar barStyle={theme.dark ? 'light-content' : 'dark-content'} />
        <View style={s.header}>
          <Pressable onPress={onClose} style={s.btn} accessibilityLabel={t('Schließen')} accessibilityRole="button">
            <Icon name="back" color={theme.text as string} />
          </Pressable>
          <Text style={s.title} numberOfLines={1}>{t('Neue Rechnung')}</Text>
          <Pressable onPress={exportPdf} style={[s.pdfBtn, busy && s.pdfBtnOff]} disabled={busy} accessibilityRole="button">
            {busy ? (
              <ActivityIndicator color={theme.onAccent as string} />
            ) : (
              <>
                <Icon name="share" size={18} color={theme.onAccent as string} />
                <Text style={s.pdfText}>{t('PDF')}</Text>
              </>
            )}
          </Pressable>
        </View>

        <KeyboardAvoidingView style={s.fill} behavior={Platform.OS === 'ios' ? 'padding' : undefined}>
          <ScrollView style={s.fill} contentContainerStyle={s.body} keyboardShouldPersistTaps="handled">
            <Text style={s.section}>{t('Empfänger')}</Text>
            {field(t('Empfänger'), data.to, (v) => set({ to: v }), {
              multiline: true,
              placeholder: t('Name / Firma\nStraße Hausnr.\nPLZ Ort'),
            })}

            <Text style={s.section}>{t('Rechnung')}</Text>
            {field(t('Titel'), data.titel, (v) => set({ titel: v }), { placeholder: t('Rechnung - Projekt / Leistung') })}
            <View style={s.row}>
              <View style={s.rowHalf}>{field(t('Nummer'), data.nummer, (v) => set({ nummer: v }), { placeholder: t('z. B. 2026-07') })}</View>
              <View style={s.rowHalf}>{field(t('Datum'), data.datum, (v) => set({ datum: v }))}</View>
            </View>
            {field(t('Einleitung'), data.intro, (v) => set({ intro: v }), { multiline: true })}

            <Text style={s.section}>{t('Positionen')}</Text>
            {data.items.map((it, i) => (
              <View key={i} style={s.item}>
                <View style={s.itemHead}>
                  <Text style={s.itemNo}>{t('Position {n}', { n: i + 1 })}</Text>
                  {data.items.length > 1 && (
                    <Pressable onPress={() => delItem(i)} style={s.del} accessibilityLabel={t('Position löschen')} accessibilityRole="button">
                      <Icon name="close" size={16} color={theme.text2 as string} />
                    </Pressable>
                  )}
                </View>
                <TextInput
                  value={it.bez}
                  onChangeText={(v) => setItem(i, { bez: v })}
                  placeholder={t('Bezeichnung')}
                  placeholderTextColor={theme.text3 as string}
                  style={s.input}
                />
                <View style={s.row}>
                  <View style={s.rowHalf}>
                    <TextInput
                      value={it.datum}
                      onChangeText={(v) => setItem(i, { datum: v })}
                      placeholder={t('Datum')}
                      placeholderTextColor={theme.text3 as string}
                      style={s.input}
                    />
                  </View>
                  <View style={s.rowHalf}>
                    <TextInput
                      value={it.betrag}
                      onChangeText={(v) => setItem(i, { betrag: v })}
                      placeholder={t('Betrag €')}
                      placeholderTextColor={theme.text3 as string}
                      keyboardType="numbers-and-punctuation"
                      style={[s.input, s.amount]}
                    />
                  </View>
                </View>
              </View>
            ))}
            <Pressable onPress={addItem} style={s.addBtn} accessibilityRole="button">
              <Text style={s.addText}>{t('+ Position hinzufügen')}</Text>
            </Pressable>
            <View style={s.totalRow}>
              <Text style={s.totalLabel}>{t('Rechnungsbetrag')}</Text>
              <Text style={s.totalValue}>{total}</Text>
            </View>

            <Text style={s.section}>{t('Hinweise')}</Text>
            {field(t('Umsatzsteuer-Hinweis'), data.ust, (v) => set({ ust: v }), { multiline: true })}
            {field(t('Zahlungstext'), data.bitte, (v) => set({ bitte: v }), { multiline: true })}
            {field(t('Schlusssatz'), data.schluss, (v) => set({ schluss: v }), { multiline: true })}

            <Text style={s.section}>{t('Meine Daten')}</Text>
            <Text style={s.hint}>{t('Einmal eintragen und speichern – diese Angaben erscheinen bei jeder neuen Rechnung.')}</Text>
            {field(t('Absender'), data.from, (v) => set({ from: v }), {
              multiline: true,
              profil: true,
              placeholder: t('Dein Name\nStraße Hausnr.\nPLZ Ort\nTelefon: …\nE-Mail: …\nSteuernummer: …'),
            })}
            {field(t('Kontodaten'), data.bank, (v) => set({ bank: v }), {
              multiline: true,
              profil: true,
              placeholder: t('Kreditinstitut: …\nKontoinhaber: …\nIBAN: …\nBIC: …'),
            })}
            {field(t('Grußzeile'), data.gruss, (v) => set({ gruss: v }), {
              multiline: true,
              profil: true,
              placeholder: t('Mit freundlichen Grüßen\nDein Name'),
            })}
            <Pressable onPress={saveProfile} style={s.saveBtn} accessibilityRole="button">
              <Icon name="check" size={18} color={theme.accent as string} />
              <Text style={s.saveText}>{t('Meine Daten speichern')}</Text>
            </Pressable>

            <Pressable onPress={exportPdf} style={[s.export, busy && s.pdfBtnOff]} disabled={busy} accessibilityRole="button">
              <Text style={s.exportText}>{busy ? t('PDF wird erstellt …') : t('Als PDF speichern / teilen')}</Text>
            </Pressable>
          </ScrollView>
        </KeyboardAvoidingView>
      </View>
    </Modal>
  );
}

const styles = themed((th) =>
  StyleSheet.create({
    root: { flex: 1, backgroundColor: th.surface },
    fill: { flex: 1 },
    header: {
      flexDirection: 'row',
      alignItems: 'center',
      paddingTop: 36,
      paddingHorizontal: 4,
      paddingBottom: 4,
      minHeight: 92,
    },
    btn: { minWidth: 48, height: 48, borderRadius: 24, justifyContent: 'center', alignItems: 'center', paddingHorizontal: 8 },
    title: { flex: 1, color: th.text, fontSize: 17, lineHeight: 24, fontWeight: '700', marginHorizontal: 4 },
    pdfBtn: {
      flexDirection: 'row',
      alignItems: 'center',
      gap: 6,
      minHeight: 40,
      paddingHorizontal: 14,
      marginRight: 6,
      borderRadius: 20,
      backgroundColor: th.accent,
    },
    pdfBtnOff: { opacity: 0.6 },
    pdfText: { color: th.onAccent, fontSize: 15, fontWeight: '700' },
    body: { paddingHorizontal: 18, paddingTop: 8, paddingBottom: 72 },
    section: { color: th.text3, fontSize: 12, fontWeight: '700', letterSpacing: 1, textTransform: 'uppercase', marginTop: 22, marginBottom: 8 },
    hint: { color: th.text2, fontSize: 13, lineHeight: 19, marginBottom: 10 },
    field: { marginBottom: 12 },
    label: { color: th.text2, fontSize: 13, marginBottom: 5 },
    input: {
      backgroundColor: th.surface2,
      color: th.text,
      borderRadius: 10,
      paddingHorizontal: 12,
      paddingVertical: 10,
      fontSize: 15,
      minHeight: 44,
    },
    inputMulti: { minHeight: 88, textAlignVertical: 'top' },
    inputProfil: { borderWidth: 1, borderColor: th.accentSoft },
    amount: { textAlign: 'right' },
    row: { flexDirection: 'row', gap: 10 },
    rowHalf: { flex: 1 },
    item: { backgroundColor: th.card, borderRadius: 12, padding: 12, marginBottom: 10 },
    itemHead: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', marginBottom: 8 },
    itemNo: { color: th.text2, fontSize: 13, fontWeight: '700' },
    del: { width: 32, height: 32, borderRadius: 16, justifyContent: 'center', alignItems: 'center' },
    addBtn: { alignSelf: 'flex-start', paddingVertical: 10, paddingHorizontal: 14, borderRadius: 10, borderWidth: 1, borderColor: th.line, marginTop: 2 },
    addText: { color: th.accent, fontSize: 14, fontWeight: '600' },
    totalRow: { flexDirection: 'row', justifyContent: 'space-between', alignItems: 'center', marginTop: 14, paddingVertical: 12, paddingHorizontal: 12, borderRadius: 10, backgroundColor: th.surface2 },
    totalLabel: { color: th.text, fontSize: 15, fontWeight: '700' },
    totalValue: { color: th.text, fontSize: 16, fontWeight: '700' },
    saveBtn: { flexDirection: 'row', alignItems: 'center', gap: 8, alignSelf: 'flex-start', marginTop: 4, paddingVertical: 10, paddingHorizontal: 14, borderRadius: 10, backgroundColor: th.accentSoft },
    saveText: { color: th.accent, fontSize: 14, fontWeight: '700' },
    export: { marginTop: 28, minHeight: 52, borderRadius: 14, backgroundColor: th.accent, justifyContent: 'center', alignItems: 'center' },
    exportText: { color: th.onAccent, fontSize: 16, fontWeight: '700' },
  }),
);
