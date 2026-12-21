//! OnlyOffice-Anbindung: Snap als Host. OnlyOffice (eigener Container) lädt die Datei über einen
//! kurzlebigen, tokengebundenen HTTP-Endpunkt dieses Dienstes und schickt die bearbeitete Fassung
//! an eine Callback-URL zurück. Abgesichert über JWT (gemeinsames Geheimnis mit OnlyOffice),
//! kurzlebige Sitzungs-Token und serverseitige Rechteprüfung. Das Parsen fremder Office-Dateien
//! passiert ausschließlich im OnlyOffice-Container, nie im Snap-Kern – hier fließen nur Bytes.
//!
//! Die Konfiguration kommt aus Umgebungsvariablen, das JWT-Geheimnis aus einer Datei
//! (`SNAP_OFFICE_JWT_FILE`); es läuft nie über das Handy. Der Endpunkt lauscht auf der in
//! `SNAP_OFFICE_LISTEN` angegebenen Adresse (im Container `0.0.0.0:<port>`, erreichbar nur im
//! Compose-Netz, kein veröffentlichter Port). Fehlen die Variablen, ist die Funktion aus.

use crate::api::error::ApiError;
use crate::api::error::ErrorCode;
use crate::api_bail;
use crate::daemon::DaemonInner;
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

/// Größte Datei, die zurückgeschrieben wird (OnlyOffice lädt die bearbeitete Fassung hoch).
pub const MAX_OFFICE_BYTES: u64 = 512 * 1024 * 1024;
/// Wie lange ein Sitzungs-Token gilt (Bearbeiten darf lange dauern).
const SESSION_TTL: Duration = Duration::from_secs(12 * 3600);
/// Von OnlyOffice unterstützte Endungen (Bearbeiten/Ansehen).
const SUPPORTED: &[&str] = &["docx", "doc", "odt", "rtf", "txt", "xlsx", "xls", "ods", "csv", "pptx", "ppt", "odp"];

/// Laufzeit-Konfiguration aus `SNAP_OFFICE_*`-Umgebungsvariablen; Geheimnis aus Datei gelesen.
#[derive(Clone)]
pub struct OfficeConfig {
    /// Öffentliche OnlyOffice-Adresse für Clients (Editor-JS, WebView) – https.
    pub public_url: String,
    /// Adresse, unter der der OnlyOffice-Container *diesen* Dienst erreicht (document.url/callback).
    pub host_url: String,
    /// Interner Ursprung, von dem die gespeicherte Fassung geladen wird (SSRF-Schutz).
    pub internal_url: String,
    /// Lauschadresse im Container, z. B. `0.0.0.0:11205`.
    pub listen: String,
    /// Gemeinsames JWT-Geheimnis (HS256).
    pub jwt_secret: String,
}

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.trim().is_empty())
}

/// Prüft, dass eine Adresse ein gültiger Ursprung ist; `require_https` erzwingt https.
fn valid_origin(u: &str, require_https: bool) -> bool {
    match reqwest::Url::parse(u) {
        Ok(url) => {
            let scheme_ok = url.scheme() == "https" || (!require_https && url.scheme() == "http");
            scheme_ok && url.host_str().is_some() && url.path() == "/" && url.query().is_none()
        }
        Err(_) => false,
    }
}

impl OfficeConfig {
    fn from_env() -> Option<Self> {
        let public_url = env("SNAP_OFFICE_PUBLIC_URL")?;
        let host_url = env("SNAP_OFFICE_HOST_URL")?;
        let listen = env("SNAP_OFFICE_LISTEN")?;
        let internal_url = env("SNAP_OFFICE_INTERNAL_URL").unwrap_or_else(|| public_url.clone());
        let jwt_file = env("SNAP_OFFICE_JWT_FILE")?;
        let jwt_secret = match std::fs::read_to_string(&jwt_file) {
            Ok(s) => s.trim().to_string(),
            Err(e) => {
                tracing::warn!("OnlyOffice: JWT-Datei {jwt_file} nicht lesbar: {e}");
                return None;
            }
        };
        // Clients erreichen die öffentliche URL: nur https. Interne Adressen dürfen http sein.
        if !valid_origin(&public_url, true) {
            tracing::warn!("OnlyOffice: SNAP_OFFICE_PUBLIC_URL muss https:// und nur ein Ursprung sein");
            return None;
        }
        if !valid_origin(&host_url, false) || !valid_origin(&internal_url, false) {
            tracing::warn!("OnlyOffice: SNAP_OFFICE_HOST_URL/INTERNAL_URL ungültig");
            return None;
        }
        if !(8..=512).contains(&jwt_secret.len()) {
            tracing::warn!("OnlyOffice: JWT-Geheimnis muss 8–512 Zeichen haben");
            return None;
        }
        Some(Self { public_url, host_url, internal_url, listen, jwt_secret })
    }
}

// ---------------------------------------------------------------- JWT (HS256, ohne neue Abhängigkeit)

fn b64url(b: &[u8]) -> String {
    data_encoding::BASE64URL_NOPAD.encode(b)
}

/// JWT HS256 über `ring::hmac` erzeugen. `claims` ist der JSON-Rumpf.
pub fn jwt_sign(secret: &str, claims: &serde_json::Value) -> Result<String> {
    let header = br#"{"alg":"HS256","typ":"JWT"}"#;
    let payload = serde_json::to_vec(claims)?;
    let signing_input = format!("{}.{}", b64url(header), b64url(&payload));
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes());
    let sig = ring::hmac::sign(&key, signing_input.as_bytes());
    Ok(format!("{signing_input}.{}", b64url(sig.as_ref())))
}

/// Prüft ein JWT HS256 (konstante Zeit) und gibt den Rumpf zurück. `None` = ungültig.
pub fn jwt_verify(secret: &str, token: &str) -> Option<serde_json::Value> {
    let mut parts = token.split('.');
    let (h, p, s) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let signing_input = format!("{h}.{p}");
    let sig = data_encoding::BASE64URL_NOPAD.decode(s.as_bytes()).ok()?;
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes());
    ring::hmac::verify(&key, signing_input.as_bytes(), &sig).ok()?;
    let payload = data_encoding::BASE64URL_NOPAD.decode(p.as_bytes()).ok()?;
    serde_json::from_slice(&payload).ok()
}

// ---------------------------------------------------------------- Sitzungen + Zustand

struct Session {
    share: String,
    /// Absoluter Pfad der Datei in der Freigabe (beim Öffnen aufgelöst und rechtegeprüft).
    path: PathBuf,
    name: String,
    write: bool,
    expires: Instant,
}

#[derive(Default)]
pub struct OfficeState {
    config: Option<OfficeConfig>,
    sessions: Mutex<HashMap<String, Session>>,
}

impl OfficeState {
    pub fn from_env() -> Self {
        let config = OfficeConfig::from_env();
        if config.is_some() {
            tracing::info!("OnlyOffice-Host aktiv");
        }
        Self { config, sessions: Mutex::new(HashMap::new()) }
    }

    fn config(&self) -> Result<&OfficeConfig> {
        self.config
            .as_ref()
            .ok_or_else(|| ApiError::new(ErrorCode::Unavailable, "OnlyOffice ist nicht eingerichtet.").into())
    }

    /// Bindet die Lauschadresse, falls konfiguriert.
    pub(crate) async fn bind(&self) -> Option<tokio::net::TcpListener> {
        let c = self.config.as_ref()?;
        match tokio::net::TcpListener::bind(&c.listen).await {
            Ok(l) => {
                tracing::info!("Office-Server lauscht auf {}", c.listen);
                Some(l)
            }
            Err(e) => {
                tracing::warn!("Office-Server nicht gestartet ({}): {e}", c.listen);
                None
            }
        }
    }

    fn issue(&self, s: Session) -> String {
        let mut raw = [0u8; 32];
        getrandom::fill(&mut raw).expect("Zufallszahlen des Betriebssystems");
        let token = b64url(&raw);
        let mut map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        map.retain(|_, v| v.expires > now);
        map.insert(token.clone(), s);
        token
    }

    fn get(&self, token: &str) -> Option<(String, PathBuf, String, bool)> {
        let map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        map.get(token)
            .filter(|s| s.expires > Instant::now())
            .map(|s| (s.share.clone(), s.path.clone(), s.name.clone(), s.write))
    }
}

/// `true`, wenn OnlyOffice diese Endung bearbeiten/anzeigen kann.
pub fn is_office(name: &str) -> bool {
    ext(name).is_some_and(|e| SUPPORTED.contains(&e.as_str()))
}

fn ext(name: &str) -> Option<String> {
    name.rsplit('.').next().filter(|e| *e != name).map(|e| e.to_ascii_lowercase())
}

fn doc_type(name: &str) -> &'static str {
    match ext(name).as_deref() {
        Some("xlsx" | "xls" | "ods" | "csv") => "cell",
        Some("pptx" | "ppt" | "odp") => "slide",
        _ => "word",
    }
}

/// Öffnet eine Bearbeitungs-Sitzung: Token vergeben und die fertige, JWT-signierte Editor-Config
/// (plus öffentliche OnlyOffice-URL) für den Client bauen. Rechte prüft der Aufrufer vorher.
pub(crate) fn open(
    inner: &DaemonInner,
    share: &str,
    path: &Path,
    name: &str,
    write: bool,
) -> Result<serde_json::Value> {
    let c = inner.office.config()?;
    if !is_office(name) {
        api_bail!(InvalidInput, "Dieser Dateityp lässt sich nicht mit OnlyOffice bearbeiten.");
    }
    let meta =
        std::fs::symlink_metadata(path).map_err(|_| ApiError::new(ErrorCode::NotFound, "Datei nicht gefunden"))?;
    if !meta.file_type().is_file() {
        api_bail!(InvalidInput, "Nur einzelne Dateien lassen sich bearbeiten.");
    }
    // Dokument-Schlüssel: bindet Inhalt+Zeit; bei neuem Inhalt neuer Schlüssel (OnlyOffice-Caching).
    let mtime = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let key_src = format!("{share}/{}/{mtime}", path.display());
    let doc_key: String =
        b64url(ring::digest::digest(&ring::digest::SHA256, key_src.as_bytes()).as_ref()).chars().take(40).collect();
    let token = inner.office.issue(Session {
        share: share.to_string(),
        path: path.to_path_buf(),
        name: name.to_string(),
        write,
        expires: Instant::now() + SESSION_TTL,
    });
    let base = c.host_url.trim_end_matches('/');
    let file_type = ext(name).unwrap_or_else(|| "txt".into());
    let config = serde_json::json!({
        "document": {
            "fileType": file_type,
            "key": doc_key,
            "title": name,
            "url": format!("{base}/office/{token}"),
            "permissions": { "edit": write, "download": true, "print": true },
        },
        "documentType": doc_type(name),
        "editorConfig": {
            "callbackUrl": format!("{base}/office/{token}/callback"),
            "mode": if write { "edit" } else { "view" },
            "lang": "de",
            "user": { "id": "snap", "name": "Snap" },
        },
    });
    let jwt = jwt_sign(&c.jwt_secret, &config)?;
    Ok(serde_json::json!({
        "onlyoffice_url": c.public_url.trim_end_matches('/'),
        "config": config,
        "token": jwt,
    }))
}

// ---------------------------------------------------------------- HTTP-Endpunkt (für OnlyOffice)

type Body = http_body_util::Full<bytes::Bytes>;

fn reply(status: hyper::StatusCode, body: &'static str) -> hyper::Response<Body> {
    hyper::Response::builder().status(status).body(Body::new(bytes::Bytes::from_static(body.as_bytes()))).unwrap()
}

pub(crate) async fn serve(listener: tokio::net::TcpListener, inner: Weak<DaemonInner>) {
    loop {
        let Ok((tcp, _)) = listener.accept().await else { continue };
        let inner = inner.clone();
        tokio::spawn(async move {
            let svc = hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
                let inner = inner.clone();
                async move {
                    let res = match inner.upgrade() {
                        Some(d) => handle(&d, req).await.unwrap_or_else(|e| {
                            tracing::warn!("Office-Anfrage fehlgeschlagen: {e:#}");
                            reply(hyper::StatusCode::BAD_REQUEST, "{\"error\":1}\n")
                        }),
                        None => reply(hyper::StatusCode::SERVICE_UNAVAILABLE, "{\"error\":1}\n"),
                    };
                    Ok::<_, std::convert::Infallible>(res)
                }
            });
            let mut b = hyper::server::conn::http1::Builder::new();
            b.timer(hyper_util::rt::TokioTimer::new()).header_read_timeout(Duration::from_secs(15));
            let _ = b.serve_connection(hyper_util::rt::TokioIo::new(tcp), svc).await;
        });
    }
}

async fn handle(inner: &Arc<DaemonInner>, req: hyper::Request<hyper::body::Incoming>) -> Result<hyper::Response<Body>> {
    use http_body_util::BodyExt;
    let method = req.method().clone();
    // Pfad: /office/<token> (GET) oder /office/<token>/callback (POST).
    let segs: Vec<String> = req.uri().path().trim_matches('/').split('/').map(String::from).collect();
    let token = match segs.as_slice() {
        [a, t] if a == "office" => t.clone(),
        [a, t, cb] if a == "office" && cb == "callback" => t.clone(),
        _ => return Ok(reply(hyper::StatusCode::NOT_FOUND, "{\"error\":1}\n")),
    };
    let is_callback = segs.len() == 3;
    let Some((share, abs, name, write)) = inner.office.get(&token) else {
        return Ok(reply(hyper::StatusCode::NOT_FOUND, "{\"error\":1}\n"));
    };

    if method == hyper::Method::GET && !is_callback {
        let bytes = match tokio::fs::read(&abs).await {
            Ok(b) => b,
            Err(_) => return Ok(reply(hyper::StatusCode::NOT_FOUND, "{\"error\":1}\n")),
        };
        return Ok(hyper::Response::builder()
            .header("content-type", crate::stream::mime_for(&name))
            .body(Body::new(bytes::Bytes::from(bytes)))
            .unwrap());
    }

    if method == hyper::Method::POST && is_callback {
        let auth = req
            .headers()
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim_start_matches("Bearer ").trim().to_string());
        let body = req.into_body().collect().await?.to_bytes();
        if body.len() > 1 << 20 {
            return Ok(reply(hyper::StatusCode::BAD_REQUEST, "{\"error\":1}\n"));
        }
        let data: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
        let c = inner.office.config()?;
        // JWT prüfen: Authorization-Header oder Feld "token" im Rumpf. Unsigniertes abweisen.
        let jwt = auth.or_else(|| data.get("token").and_then(|t| t.as_str()).map(String::from));
        if jwt.as_deref().and_then(|t| jwt_verify(&c.jwt_secret, t)).is_none() {
            return Ok(reply(hyper::StatusCode::FORBIDDEN, "{\"error\":1}\n"));
        }
        // status 2 = bereit zum Speichern, 6 = Speichern während des Bearbeitens.
        let status = data.get("status").and_then(|s| s.as_u64()).unwrap_or(0);
        if (status == 2 || status == 6) && write {
            if let Some(url) = data.get("url").and_then(|u| u.as_str()) {
                save_back(inner, c, url, &abs, &share).await?;
            }
        }
        return Ok(reply(hyper::StatusCode::OK, "{\"error\":0}\n"));
    }
    Ok(reply(hyper::StatusCode::NOT_FOUND, "{\"error\":1}\n"))
}

/// Lädt die bearbeitete Fassung von OnlyOffice und schreibt sie atomar in die Freigabe zurück.
/// Die Callback-URL zeigt auf die *öffentliche* Adresse; wir prüfen den Ursprung strikt und holen
/// die Datei dann vom *internen* Ursprung (SSRF-Schutz: nie ein fremder Host).
/// Prüft, dass die Callback-URL zum öffentlichen OnlyOffice-Ursprung gehört, und bildet daraus die
/// interne Abruf-URL (Ursprung ersetzt, Pfad und Query behalten). Schutz vor SSRF auf fremde Hosts.
fn rewrite_fetch_url(public: &str, internal: &str, url: &str) -> Result<reqwest::Url> {
    let u = reqwest::Url::parse(url).context("Ungültige Rückschreib-URL")?;
    let pubu = reqwest::Url::parse(public)?;
    let same_origin = u.scheme() == pubu.scheme()
        && u.host_str() == pubu.host_str()
        && u.port_or_known_default() == pubu.port_or_known_default();
    if !same_origin {
        api_bail!(InvalidInput, "Rückschreib-URL gehört nicht zum OnlyOffice-Server");
    }
    let mut fetch = reqwest::Url::parse(internal)?;
    fetch.set_path(u.path());
    fetch.set_query(u.query());
    Ok(fetch)
}

async fn save_back(inner: &Arc<DaemonInner>, c: &OfficeConfig, url: &str, abs: &Path, share: &str) -> Result<()> {
    let fetch = rewrite_fetch_url(&c.public_url, &c.internal_url, url)?;
    // Ziel muss weiter innerhalb der Freigabe liegen (Defense-in-Depth).
    let root = inner
        .db
        .list_shares()?
        .into_iter()
        .find(|s| s.name == share)
        .map(|s| PathBuf::from(s.root))
        .context("Freigabe nicht mehr vorhanden")?;
    if !abs.starts_with(&root) {
        api_bail!(PermissionDenied, "Pfad außerhalb der Freigabe");
    }
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build()?;
    let mut resp = client.get(fetch).send().await?.error_for_status()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() as u64 > MAX_OFFICE_BYTES {
            api_bail!(InvalidInput, "Bearbeitete Datei ist zu groß");
        }
    }
    let tmp = abs.with_extension("snap-office-tmp");
    tokio::fs::write(&tmp, &bytes).await?;
    tokio::fs::rename(&tmp, abs).await?;
    tracing::info!("OnlyOffice: {} zurückgeschrieben ({} Bytes)", abs.display(), bytes.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jwt_round_trip_and_tamper() {
        let claims = serde_json::json!({ "a": 1, "b": "x" });
        let tok = jwt_sign("geheim-geheim", &claims).unwrap();
        assert_eq!(jwt_verify("geheim-geheim", &tok), Some(claims));
        assert_eq!(jwt_verify("anderes-geheim", &tok), None);
        let mut parts: Vec<&str> = tok.split('.').collect();
        parts[1] = "eyJhIjoyfQ";
        assert_eq!(jwt_verify("geheim-geheim", &parts.join(".")), None);
        assert_eq!(jwt_verify("geheim-geheim", "kein.jwt"), None);
    }

    #[test]
    fn origin_validation() {
        assert!(valid_origin("https://office.example.de", true));
        assert!(valid_origin("http://onlyoffice", false));
        assert!(!valid_origin("http://office.example.de", true), "öffentlich muss https sein");
        assert!(!valid_origin("https://x/pfad", false), "nur Ursprung, kein Pfad");
        assert!(!valid_origin("kein-url", false));
    }

    #[test]
    fn ssrf_rewrite() {
        let pub_ = "https://office.example.de";
        let int = "http://onlyoffice";
        // Gültig: öffentlicher Ursprung → interner Ursprung, Pfad/Query bleiben.
        let f = rewrite_fetch_url(pub_, int, "https://office.example.de/cache/files/x.docx?md5=abc").unwrap();
        assert_eq!(f.as_str(), "http://onlyoffice/cache/files/x.docx?md5=abc");
        // Fremder Ursprung → abgelehnt (kein SSRF).
        assert!(rewrite_fetch_url(pub_, int, "http://192.168.178.1/evil").is_err());
        assert!(rewrite_fetch_url(pub_, int, "https://boese.example/x").is_err());
        assert!(rewrite_fetch_url(pub_, int, "http://office.example.de/x").is_err(), "Schema muss passen");
    }

    #[test]
    fn office_types() {
        assert!(is_office("Brief.docx"));
        assert!(is_office("Tabelle.XLSX"));
        assert!(!is_office("foto.jpg"));
        assert!(!is_office("ohneendung"));
        assert_eq!(doc_type("a.xlsx"), "cell");
        assert_eq!(doc_type("a.pptx"), "slide");
        assert_eq!(doc_type("a.docx"), "word");
    }
}
