// Office-Datei eines gekoppelten Geräts in OnlyOffice bearbeiten/ansehen. Der Server (Host) hat
// über RemoteOfficeOpen eine JWT-signierte Editor-Config geliefert; hier wird der OnlyOffice-Editor
// in einer WebView geöffnet. Die WebView lädt das Editor-Skript von der öffentlichen OnlyOffice-URL
// und spricht von dort aus mit dem Document Server; Snap reicht nur die Config durch.
import { useMemo } from 'react';
import { ActivityIndicator, Modal, Pressable, StatusBar, StyleSheet, View } from 'react-native';
import { WebView } from 'react-native-webview';
import { Text } from './text';
import { t } from './i18n';
import type { Theme } from './theme';
import { themed } from './ui';
import { Icon } from './Icon';

export interface OfficeSession {
  onlyoffice_url: string;
  config: unknown;
  token: string;
}

/// `<` wird escaped, damit ein Dateiname mit "</script>" das eingebettete Skript nicht verlassen kann.
function js(value: unknown): string {
  return JSON.stringify(value).replace(/</g, '\\u003c');
}

function buildHtml(session: OfficeSession): string {
  const base = session.onlyoffice_url.replace(/\/+$/, '');
  return `<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, maximum-scale=1, user-scalable=no">
<style>html,body,#editor{margin:0;padding:0;width:100%;height:100%;overflow:hidden}</style>
<script src="${base}/web-apps/apps/api/documents/api.js"></script>
</head>
<body>
<div id="editor"></div>
<script>
  (function () {
    try {
      var config = ${js(session.config)};
      config.token = ${js(session.token)};
      config.type = "mobile";
      config.width = "100%";
      config.height = "100%";
      new DocsAPI.DocEditor("editor", config);
    } catch (e) {
      document.body.innerHTML = "<p style='font-family:sans-serif;padding:16px'>" + String(e) + "</p>";
    }
  })();
</script>
</body>
</html>`;
}

export default function OfficeEditor({ session, name, theme, notify, onClose }: {
  session: OfficeSession;
  name: string;
  theme: Theme;
  notify: (text: string) => void;
  onClose: () => void;
}) {
  const s = useMemo(() => styles(theme), [theme]);
  const html = useMemo(() => buildHtml(session), [session]);
  return (
    <Modal visible animationType="slide" onRequestClose={onClose} statusBarTranslucent>
      <View style={s.root}>
        <StatusBar barStyle={theme.dark ? 'light-content' : 'dark-content'} />
        <View style={s.header}>
          <Pressable onPress={onClose} style={s.btn} accessibilityLabel={t('Schließen')} accessibilityRole="button">
            <Icon name="back" color={theme.text as string} />
          </Pressable>
          <Text style={s.title} numberOfLines={1}>{name}</Text>
        </View>
        <WebView
          source={{ html, baseUrl: session.onlyoffice_url }}
          originWhitelist={['*']}
          javaScriptEnabled
          domStorageEnabled
          style={s.web}
          startInLoadingState
          renderLoading={() => (
            <View style={s.loading}>
              <ActivityIndicator color={theme.accent as string} />
            </View>
          )}
          onError={() => notify(t('OnlyOffice ist nicht erreichbar. Läuft der Dienst und ist die Adresse von diesem Gerät aus erreichbar?'))}
        />
      </View>
    </Modal>
  );
}

const styles = themed((th: Theme) =>
  StyleSheet.create({
    root: { flex: 1, backgroundColor: th.bg },
    header: { flexDirection: 'row', alignItems: 'center', paddingTop: 36, paddingHorizontal: 4, paddingBottom: 4, minHeight: 88 },
    btn: { width: 48, height: 48, borderRadius: 24, justifyContent: 'center', alignItems: 'center' },
    title: { flex: 1, color: th.text, fontSize: 17, lineHeight: 24, fontWeight: '700', marginHorizontal: 4 },
    web: { flex: 1, backgroundColor: th.bg },
    loading: { position: 'absolute', top: 0, left: 0, right: 0, bottom: 0, justifyContent: 'center', alignItems: 'center' },
  }),
);
