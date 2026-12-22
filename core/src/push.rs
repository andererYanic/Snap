//! Push-Wecken für gekoppelte Geräte: Ein Gerät, das gerade schläft (App beendet, kein
//! Dauerdienst), bekommt über seinen selbst gewählten Push-Dienst (z. B. ntfy) eine 10-Byte-
//! Nachricht. Es prüft das Weck-Tag und fährt seinen Snap-Endpunkt kurz hoch; danach läuft der
//! Zugriff wie immer über die verschlüsselte, über die iroh-Identität gegenseitig geprüfte
//! Verbindung.
//!
//! Anders als bei Snap Drop gibt es hier **keinen** eigenen Proof-Tausch: Der Adresstausch läuft
//! über die schon authentifizierte Operation `snap/ops/1` (`RemoteOp::PushSet`), deren Aufrufer
//! durch seine iroh-Endpunkt-Identität feststeht und gegen die Liste gekoppelter Geräte geprüft
//! wird. Jedes Gerät hinterlegt so bei seinen Gegenstellen seine eigene Push-Adresse samt einem
//! gemeinsamen Weck-Schlüssel.
//!
//! - **Weck-Nachricht:** `POST` mit 10 Byte: Version, Merkmale (0) und das Weck-Tag (HMAC-SHA256
//!   über die Epoche, 8 Byte). Der Push-Dienst sieht nur einen alle 15 Minuten wechselnden
//!   Zufallswert.
//! - **Adressen sind feindlich:** nur `https` auf Port 443, nur Domainnamen, keine Zugangsdaten,
//!   höchstens 512 Zeichen. Alle aufgelösten IP-Adressen müssen öffentlich sein, die geprüfte
//!   Adresse wird für die Anfrage festgehalten (kein zweites Auflösen), keine Weiterleitungen,
//!   kein Proxy, kurze Zeitgrenzen, Antwortinhalt wird nie gelesen.
//!
//! HMAC-SHA256 statt BLAKE3 für das Tag, weil Android es ohne den Rust-Kern prüft (javax.crypto).
//! Fuzz-Ziel: `fuzz/fuzz_targets/push_url.rs`.

use crate::api::error::{ApiError, ErrorCode};
use crate::api_bail;
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

pub const MAX_PUSH_URL: usize = 512;
/// Länge eines Weck-Schlüssels (hex: 64 Zeichen).
pub const WAKE_KEY_LEN: usize = 32;
/// Weck-Nachricht: Version, Merkmale, 8 Byte Weck-Tag.
pub const BODY_LEN: usize = 10;
pub const BODY_VERSION: u8 = 1;
/// Höchstens eine Weck-Nachricht je Gerät in diesem Abstand.
pub const MIN_INTERVAL: Duration = Duration::from_secs(20);
/// Länge einer Weck-Epoche (Sekunden).
pub const EPOCH_SECS: i64 = 900;
const TAG_CONTEXT: &[u8] = b"snap-wake-v1";
/// Nach so langer Zeit ist eine Weck-Nachricht wertlos (`TTL`-Kopfzeile, Sekunden).
const TTL_SECS: u32 = 60;
const DNS_TIMEOUT: Duration = Duration::from_secs(3);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

// ---------------------------------------------------------------- Adressen

/// Eine geprüfte Push-Adresse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushUrl {
    url: url::Url,
    domain: String,
}

impl PushUrl {
    pub fn parse(s: &str) -> Result<Self> {
        if s.is_empty() || s.len() > MAX_PUSH_URL {
            api_bail!(InvalidInput, "Push-Adresse ist leer oder zu lang");
        }
        if s.chars().any(|c| c.is_control() || c.is_whitespace()) {
            api_bail!(InvalidInput, "Push-Adresse enthält ungültige Zeichen");
        }
        let url = url::Url::parse(s).map_err(|_| ApiError::new(ErrorCode::InvalidInput, "Ungültige Push-Adresse"))?;
        if url.scheme() != "https" {
            api_bail!(InvalidInput, "Push-Adresse muss mit https:// beginnen");
        }
        if !url.username().is_empty() || url.password().is_some() {
            api_bail!(InvalidInput, "Push-Adresse darf keine Zugangsdaten enthalten");
        }
        // `url` lässt den Standardport weg: jeder andere Port ist nicht erlaubt.
        if url.port().is_some() {
            api_bail!(InvalidInput, "Push-Adresse: nur Port 443");
        }
        if url.fragment().is_some() {
            api_bail!(InvalidInput, "Push-Adresse darf keinen #-Teil haben");
        }
        let domain = match url.host() {
            Some(url::Host::Domain(d)) => d.trim_end_matches('.').to_ascii_lowercase(),
            _ => api_bail!(InvalidInput, "Push-Adresse braucht einen Domainnamen (keine IP-Adresse)"),
        };
        if !domain.contains('.')
            || domain == "localhost"
            || [".localhost", ".local", ".internal", ".home.arpa", ".lan", ".onion"].iter().any(|s| domain.ends_with(s))
        {
            api_bail!(InvalidInput, "Push-Adresse muss ein öffentlicher Domainname sein");
        }
        // Nach der Normalisierung (Prozent-Kodierung, Punycode) erneut begrenzen.
        if url.as_str().len() > MAX_PUSH_URL {
            api_bail!(InvalidInput, "Push-Adresse ist zu lang");
        }
        Ok(Self { url, domain })
    }

    pub fn as_str(&self) -> &str {
        self.url.as_str()
    }

    pub fn domain(&self) -> &str {
        &self.domain
    }
}

/// Prüft einen Weck-Schlüssel (32 Byte als 64 Hex-Zeichen).
pub fn valid_wake_key(hex: &str) -> bool {
    hex.len() == WAKE_KEY_LEN * 2 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Öffentlich erreichbare Adresse? (Eigene Prüfung, `IpAddr::is_global` ist noch nicht stabil.)
pub fn is_global(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_global_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_global_v4(v4);
            }
            let s = v6.segments();
            // Nur globale Unicast-Adressen (2000::/3) …
            if s[0] & 0xe000 != 0x2000 {
                return false;
            }
            // … ohne Dokumentation (2001:db8::/32), IETF-Protokolle inkl. Teredo (2001::/23),
            // 6to4 (2002::/16, enthält beliebige IPv4-Adressen) und NAT64 (64:ff9b::/96 liegt
            // ohnehin außerhalb von 2000::/3).
            !(s[0] == 0x2001 && s[1] == 0x0db8) && !(s[0] == 0x2001 && s[1] < 0x0200) && s[0] != 0x2002
        }
    }
}

fn is_global_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64/10 (Carrier-NAT)
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0/24
        || (o[0] == 198 && (o[1] & 0xfe) == 18) // 198.18/15 (Messnetze)
        || o[0] >= 240) // 240/4 (reserviert)
}

/// Alle Adressen öffentlich → eine davon; sonst Fehler (auch, wenn nur eine nicht passt:
/// gemischte Antworten sind verdächtig).
pub fn pick_global(addrs: &[SocketAddr]) -> Result<SocketAddr> {
    if addrs.is_empty() {
        api_bail!(Unavailable, "Push-Dienst nicht auflösbar");
    }
    if addrs.iter().any(|a| !is_global(a.ip())) {
        api_bail!(PermissionDenied, "Push-Dienst zeigt auf eine nicht öffentliche Adresse");
    }
    Ok(addrs[0])
}

// ---------------------------------------------------------------- Weck-Tag

/// HMAC-SHA256 (RFC 2104) mit `sha2` – ohne zusätzliche Abhängigkeit.
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(msg);
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// Epoche zu einer Unix-Zeit.
pub fn epoch(unix_secs: i64) -> i64 {
    unix_secs.div_euclid(EPOCH_SECS)
}

/// Weck-Tag für eine Epoche aus dem (binären) Weck-Schlüssel.
pub fn wake_tag(wake_key: &[u8], epoch: i64) -> [u8; 8] {
    let mut msg = Vec::with_capacity(TAG_CONTEXT.len() + 8);
    msg.extend_from_slice(TAG_CONTEXT);
    msg.extend_from_slice(&epoch.to_be_bytes());
    let mac = hmac_sha256(wake_key, &msg);
    let mut t = [0u8; 8];
    t.copy_from_slice(&mac[..8]);
    t
}

// ---------------------------------------------------------------- Weck-Nachricht

pub fn body(tag: &[u8; 8]) -> [u8; BODY_LEN] {
    let mut b = [0u8; BODY_LEN];
    b[0] = BODY_VERSION;
    b[2..].copy_from_slice(tag);
    b
}

/// Liest eine Weck-Nachricht (Gegenstück für Tests und die Android-Seite).
pub fn parse_body(b: &[u8]) -> Option<[u8; 8]> {
    if b.len() != BODY_LEN || b[0] != BODY_VERSION || b[1] != 0 {
        return None;
    }
    let mut t = [0u8; 8];
    t.copy_from_slice(&b[2..]);
    Some(t)
}

/// HTTP-Client nur für diese eine Anfrage: feste Adresse, eingebaute Mozilla-Wurzeln (keine
/// Systemeinstellungen, kein Proxy), keine Weiterleitungen, kurze Zeitgrenzen.
#[doc(hidden)]
pub fn client_for(domain: &str, addr: SocketAddr) -> Result<reqwest::Client> {
    let tls = iroh::tls::CaTlsConfig::embedded()
        .client_config(iroh::tls::default_provider())
        .map_err(|e| anyhow::anyhow!("TLS: {e}"))?;
    reqwest::Client::builder()
        .use_preconfigured_tls(tls)
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .resolve(domain, addr)
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .pool_max_idle_per_host(0)
        .user_agent("snap")
        .build()
        .map_err(|e| anyhow::anyhow!("HTTP-Client: {e}"))
}

/// Ergebnis einer Weck-Nachricht.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    Ok,
    /// Adresse gibt es nicht mehr (404/410): vergessen.
    Gone,
}

/// Schickt die Weck-Nachricht (TLS mit den eingebauten Mozilla-Wurzeln, ohne Systemeinstellungen).
pub async fn send(url: &PushUrl, tag: &[u8; 8]) -> Result<Sent> {
    let addrs: Vec<SocketAddr> = tokio::time::timeout(DNS_TIMEOUT, tokio::net::lookup_host((url.domain(), 443)))
        .await
        .map_err(|_| ApiError::new(ErrorCode::Unavailable, "Push-Dienst nicht auflösbar"))?
        .map_err(|_| ApiError::new(ErrorCode::Unavailable, "Push-Dienst nicht auflösbar"))?
        .take(16)
        .collect();
    let addr = pick_global(&addrs)?;
    let client = client_for(url.domain(), addr)?;
    let resp = client
        .post(url.as_str())
        .header("TTL", TTL_SECS.to_string())
        .header("Urgency", "high")
        .header("Content-Type", "application/octet-stream")
        .body(body(tag).to_vec())
        .send()
        .await
        .map_err(|_| ApiError::new(ErrorCode::Unavailable, "Push-Dienst nicht erreichbar"))?;
    let status = resp.status().as_u16();
    drop(resp); // Inhalt nie lesen
    match status {
        200..=299 => Ok(Sent::Ok),
        404 | 410 => Ok(Sent::Gone),
        _ => api_bail!(Unavailable, "Push-Dienst antwortet mit {status}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        data_encoding::HEXLOWER.encode(b)
    }

    #[test]
    fn adressen_werden_streng_geprueft() {
        for ok in [
            "https://ntfy.sh/upAbC123?up=1",
            "https://push.example.org/index.php/apps/uppush/push/x",
            "https://NTFY.SH./a",
        ] {
            assert!(PushUrl::parse(ok).is_ok(), "{ok}");
        }
        assert_eq!(PushUrl::parse("https://NTFY.SH./a").unwrap().domain(), "ntfy.sh");
        for bad in [
            "",
            "http://ntfy.sh/x",
            "https://ntfy.sh:8443/x",
            "https://user:pw@ntfy.sh/x",
            "https://user@ntfy.sh/x",
            "https://127.0.0.1/x",
            "https://2130706433/x",
            "https://[::1]/x",
            "https://localhost/x",
            "https://foo.localhost/x",
            "https://printer.local/x",
            "https://router.lan/x",
            "https://intranet/x",
            "https://ntfy.sh/x#frag",
            "https://ntfy.sh/a b",
            "https://ntfy.sh/a\nb",
            "ftp://ntfy.sh/x",
            "file:///etc/passwd",
            "javascript:alert(1)",
        ] {
            assert!(PushUrl::parse(bad).is_err(), "{bad:?}");
        }
        let long = format!("https://ntfy.sh/{}", "a".repeat(MAX_PUSH_URL));
        assert!(PushUrl::parse(&long).is_err());
    }

    #[test]
    fn nur_oeffentliche_ip_adressen() {
        for bad in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "240.0.0.1",
            "192.0.2.1",
            "198.18.0.1",
            "192.0.0.8",
            "::1",
            "fe80::1",
            "fc00::1",
            "ff02::1",
            "2001:db8::1",
            "2001::1",
            "2002:c0a8:101::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(!is_global(bad.parse().unwrap()), "{bad}");
        }
        for ok in ["1.1.1.1", "159.69.1.2", "2a01:4f8::1", "2606:4700::1111", "::ffff:1.1.1.1"] {
            assert!(is_global(ok.parse().unwrap()), "{ok}");
        }
        let g: SocketAddr = "1.1.1.1:443".parse().unwrap();
        let l: SocketAddr = "10.0.0.1:443".parse().unwrap();
        assert_eq!(pick_global(&[g]).unwrap(), g);
        assert!(pick_global(&[g, l]).is_err(), "gemischte Antwort");
        assert!(pick_global(&[]).is_err());
    }

    #[test]
    fn weck_nachricht_hin_und_zurueck() {
        let t = [1, 2, 3, 4, 5, 6, 7, 8];
        let b = body(&t);
        assert_eq!(b.len(), BODY_LEN);
        assert_eq!(b[..2], [1, 0]);
        assert_eq!(parse_body(&b), Some(t));
        assert_eq!(parse_body(&b[..9]), None);
        let mut v = b;
        v[0] = 2;
        assert_eq!(parse_body(&v), None);
        let mut f = b;
        f[1] = 1;
        assert_eq!(parse_body(&f), None);
    }

    #[test]
    fn tags_wechseln_und_passen_nur_zum_schluessel() {
        let k = [7u8; 32];
        assert_eq!(wake_tag(&k, 5), wake_tag(&k, 5));
        assert_ne!(wake_tag(&k, 5), wake_tag(&k, 6));
        assert_ne!(wake_tag(&k, 5), wake_tag(&[8u8; 32], 5));
        assert_eq!(epoch(899), 0);
        assert_eq!(epoch(900), 1);
        assert_eq!(epoch(-1), -1);
        // Fester Vektor – dieselbe Rechnung prüft die Android-Seite.
        assert_eq!(hex(&wake_tag(&[0x11u8; 32], 1_000_000)), "57c4dc25019c290f");
    }

    #[test]
    fn hmac_wie_rfc_4231() {
        assert_eq!(
            hex(&hmac_sha256(&[0x0b; 20], b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            hex(&hmac_sha256(&[0xaa; 131], b"Test Using Larger Than Block-Size Key - Hash Key First")),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn wake_key_hex_geprueft() {
        assert!(valid_wake_key(&"ab".repeat(32)));
        assert!(!valid_wake_key(&"ab".repeat(31)));
        assert!(!valid_wake_key(&"zz".repeat(32)));
    }
}
