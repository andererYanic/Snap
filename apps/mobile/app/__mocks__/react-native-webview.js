// Jest-Mock für das native Modul react-native-webview: eine einfache View statt des echten
// Browsers. Die WebView wird in den Tests nicht gerendert/ausgeführt.
const React = require('react');
const { View } = require('react-native');

function WebView(props) {
  return React.createElement(View, props);
}

module.exports = { WebView, default: WebView };
