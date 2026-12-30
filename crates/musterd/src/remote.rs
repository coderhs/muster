//! Remote access: phones, tablets and other computers reach the daemon through a second
//! listener.
//!
//! The listener serves the built front end, a `/pair` endpoint and the same WebSocket API
//! as the local one. Only device tokens are accepted there: the master token and card
//! tokens stay on the Mac. How devices reach it is the mode:
//!
//! - `tailscale`: the listener is on loopback; `tailscale serve` terminates HTTPS on the
//!   Mac's tailnet name and proxies to it.
//! - `lan`: the listener takes plain HTTP from the local network (private addresses
//!   only) on its port.
//! - `proxy`: the listener is on loopback and the user's own reverse proxy or tunnel
//!   forwards to it; devices open the address the user entered.
//!
//! A device is paired by opening a one-time link (shown as a QR code in Settings). The
//! page trades the code for its own token, which can be revoked on its own.

use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use muster_core::util::{err, hex, invalid, now_ms, random_bytes, sha256};
use muster_core::Result;
use muster_proto::{ErrorCode, Event, RemoteMode, RemotePairResult, RemoteSetParams, RemoteStatus, TailscaleInfo};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Role as WsRole, WebSocketConfig};
use tokio_tungstenite::WebSocketStream;

use crate::log;
use crate::state::{Conn, State};

const META_KEY: &str = "remote";
const DEFAULT_PORT: u16 = 7318;
const DEFAULT_HTTPS_PORT: u16 = 8443;
const PAIR_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_HEAD: usize = 16 * 1024;
const MAX_BODY: usize = 4 * 1024;
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_DEVICE_NAME: usize = 60;
/// The same policy as the desktop window, for the page served to devices.
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; \
                   font-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    enabled: bool,
    #[serde(default)]
    mode: RemoteMode,
    port: u16,
    https_port: u16,
    /// For `proxy`: the origin devices open, normalised by `normalize_origin`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    public_url: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        // Tests run on a free port.
        let port = std::env::var("MUSTER_REMOTE_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(DEFAULT_PORT);
        Config { enabled: false, mode: RemoteMode::default(), port, https_port: DEFAULT_HTTPS_PORT, public_url: None }
    }
}

#[derive(Default)]
pub struct Remote {
    config: Mutex<Config>,
    listener: Mutex<Option<tokio::task::JoinHandle<()>>>,
    tailscale: Mutex<TailscaleInfo>,
    error: Mutex<Option<String>>,
    /// One-time pairing codes and when they were made.
    pair_codes: Mutex<HashMap<String, Instant>>,
    /// Open device connections: connection id -> (device id, connection).
    conns: Mutex<HashMap<u64, (String, Conn)>>,
    /// Serialises switching on and off.
    switching: tokio::sync::Mutex<()>,
}

impl Remote {
    /// The origin a device's page has in the current mode: `https://<tailnet name>[:port]`,
    /// `http://<LAN address>:<port>` or the address entered for a proxy. None until it is
    /// known (Tailscale without HTTPS certificates, no network, no address entered).
    pub fn origin(&self) -> Option<String> {
        let cfg = self.config.lock().unwrap().clone();
        match cfg.mode {
            RemoteMode::Tailscale => {
                let ts = self.tailscale.lock().unwrap().clone();
                let dns = ts.dns_name.filter(|_| ts.https)?;
                let port = cfg.https_port;
                Some(if port == 443 { format!("https://{dns}") } else { format!("https://{dns}:{port}") })
            }
            RemoteMode::Lan => lan_address().map(|ip| format!("http://{ip}:{}", cfg.port)),
            RemoteMode::Proxy => cfg.public_url,
        }
    }

    /// Whether a WebSocket upgrade or `/pair` comes from the page the daemon served.
    /// Device tokens, not cookies, authenticate, so this is defence in depth against
    /// other sites; in LAN mode it also refuses DNS-rebound names.
    fn origin_allowed(&self, origin: Option<&str>, host: Option<&str>) -> bool {
        let Some(origin) = origin else { return false };
        // For testing: exact extra origins.
        let extra = std::env::var("MUSTER_REMOTE_ORIGINS")
            .map(|v| v.split(',').map(str::trim).any(|o| !o.is_empty() && o == origin))
            .unwrap_or(false);
        if extra {
            return true;
        }
        if self.config.lock().unwrap().mode == RemoteMode::Lan {
            // Any of the Mac's addresses or its .local name, as long as the page is
            // the one this listener served.
            return host.is_some_and(|h| lan_host_ok(h) && origin.eq_ignore_ascii_case(&format!("http://{h}")));
        }
        self.origin().as_deref() == Some(origin)
    }

    pub fn register_conn(&self, conn_id: u64, device_id: &str, conn: Conn) {
        self.conns.lock().unwrap().insert(conn_id, (device_id.to_string(), conn));
    }

    pub fn unregister_conn(&self, conn_id: u64) {
        self.conns.lock().unwrap().remove(&conn_id);
    }

    /// Closes the open connections of one device, or of all devices.
    fn close_conns(&self, device_id: Option<&str>) {
        let conns = self.conns.lock().unwrap();
        for (dev, conn) in conns.values() {
            if device_id.is_none_or(|d| d == dev) {
                conn.kill.notify_one();
            }
        }
    }
}

pub fn status(st: &State) -> RemoteStatus {
    let r = &st.remote;
    let cfg = r.config.lock().unwrap().clone();
    let tailscale = r.tailscale.lock().unwrap().clone();
    let url = if cfg.enabled { r.origin().map(|o| format!("{o}/")) } else { None };
    RemoteStatus {
        enabled: cfg.enabled,
        mode: cfg.mode,
        port: cfg.port,
        https_port: cfg.https_port,
        public_url: cfg.public_url,
        url,
        web_ui: web_dir().is_some(),
        tailscale,
        error: r.error.lock().unwrap().clone(),
        devices: st.store.lock().unwrap().list_devices().unwrap_or_default(),
    }
}

fn broadcast(st: &State) {
    st.clients.broadcast(&Event::RemoteChanged(status(st)));
}

/// Reads the saved configuration and, when remote access was on, starts it again.
pub async fn init(st: &Arc<State>) {
    let saved = st.store.lock().unwrap().meta_get(META_KEY).ok().flatten();
    let mut cfg: Config = saved.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    if let Some(port) = std::env::var("MUSTER_REMOTE_PORT").ok().and_then(|p| p.parse().ok()) {
        cfg.port = port;
    }
    let enabled = cfg.enabled;
    *st.remote.config.lock().unwrap() = cfg;
    if enabled {
        let st = st.clone();
        tokio::spawn(async move {
            let p = RemoteSetParams { enabled: true, mode: None, port: None, https_port: None, public_url: None };
            let _ = set(&st, p).await;
        });
    }
}

/// Switches remote access on or off and changes how it is served: the listener,
/// `tailscale serve`, open device connections. A problem with the network or Tailscale
/// does not fail the call; it is reported in `RemoteStatus::error`.
///
/// Boxed: the listener it starts leads back to the request handler, which calls this.
pub fn set(st: &Arc<State>, p: RemoteSetParams) -> Pin<Box<dyn Future<Output = Result<RemoteStatus>> + Send + '_>> {
    Box::pin(set_inner(st, p))
}

async fn set_inner(st: &Arc<State>, p: RemoteSetParams) -> Result<RemoteStatus> {
    let r = &st.remote;
    let _guard = r.switching.lock().await;
    let old = r.config.lock().unwrap().clone();
    let mut cfg = old.clone();
    cfg.enabled = p.enabled;
    if let Some(mode) = p.mode {
        cfg.mode = mode;
    }
    if let Some(port) = p.port {
        if port < 1024 {
            return Err(invalid("pick a port from 1024 to 65535"));
        }
        cfg.port = port;
    }
    if let Some(port) = p.https_port {
        if port == 0 {
            return Err(invalid("pick a Tailscale port from 1 to 65535"));
        }
        cfg.https_port = port;
    }
    if let Some(u) = p.public_url {
        cfg.public_url = if u.trim().is_empty() {
            None
        } else {
            Some(normalize_origin(&u).ok_or_else(|| {
                invalid("enter the address devices open, such as https://muster.example.com, without a path")
            })?)
        };
    }
    if cfg.enabled && cfg.mode == RemoteMode::Proxy && cfg.public_url.is_none() {
        return Err(invalid("enter the address your proxy or tunnel serves, such as https://muster.example.com"));
    }
    let saved = serde_json::to_string(&cfg).expect("config serialises");
    st.store.lock().unwrap().meta_set(META_KEY, &saved)?;
    *r.config.lock().unwrap() = cfg.clone();
    *r.error.lock().unwrap() = None;

    let moved = old.mode != cfg.mode
        || old.port != cfg.port
        || old.https_port != cfg.https_port
        || old.public_url != cfg.public_url;
    if !cfg.enabled || moved {
        stop(r, &old).await;
    }
    if cfg.enabled {
        start(st, &cfg).await;
    }
    broadcast(st);
    Ok(status(st))
}

/// Brings the listener up for `cfg` and checks the way devices reach it.
async fn start(st: &Arc<State>, cfg: &Config) {
    let r = &st.remote;
    if r.listener.lock().unwrap().is_none() {
        let host = if cfg.mode == RemoteMode::Lan { Ipv4Addr::UNSPECIFIED } else { Ipv4Addr::LOCALHOST };
        match TcpListener::bind((host, cfg.port)).await {
            Ok(l) => {
                log!("remote access: listening on {host}:{} ({:?})", cfg.port, cfg.mode);
                *r.listener.lock().unwrap() = Some(tokio::spawn(serve(st.clone(), l, cfg.mode)));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                *r.error.lock().unwrap() =
                    Some(format!("port {} is already in use by another program; pick another port", cfg.port));
            }
            Err(e) => {
                *r.error.lock().unwrap() = Some(format!("cannot listen on {host}:{}: {e}", cfg.port));
            }
        }
    }
    let ts = tailscale_path();
    let info =
        if cfg.mode == RemoteMode::Tailscale { tailscale_info(ts.as_deref()).await } else { TailscaleInfo::default() };
    *r.tailscale.lock().unwrap() = info.clone();
    if r.error.lock().unwrap().is_some() {
        return;
    }
    let problem = if web_dir().is_none() {
        Some("the web app was not found next to the daemon; rebuild Muster".to_string())
    } else {
        match cfg.mode {
            RemoteMode::Tailscale if !info.found => Some("Tailscale is not installed".to_string()),
            RemoteMode::Tailscale if !info.running => {
                Some("Tailscale is not connected; open Tailscale and log in".to_string())
            }
            RemoteMode::Tailscale if !info.https => Some(
                "HTTPS certificates are off for your tailnet; turn on MagicDNS and HTTPS in the Tailscale admin \
                 console (DNS page)"
                    .to_string(),
            ),
            RemoteMode::Tailscale => {
                let ts = ts.as_deref().unwrap();
                match serve_owner(ts, cfg.https_port, cfg.port).await {
                    // Never take over a port another program (or another Muster) serves:
                    // `tailscale serve` would replace its mapping without a word.
                    ServeOwner::Other(target) => Some(format!(
                        "port {} on your tailnet already forwards to {target}, perhaps another Muster; pick another \
                         Tailscale port",
                        cfg.https_port
                    )),
                    _ => serve_on(ts, cfg.https_port, cfg.port).await.err(),
                }
            }
            RemoteMode::Lan if lan_address().is_none() => {
                Some("this Mac has no local network address; connect to Wi-Fi or Ethernet".to_string())
            }
            RemoteMode::Lan | RemoteMode::Proxy => None,
        }
    };
    *r.error.lock().unwrap() = problem;
}

/// Takes down what `start` set up for `cfg`, closing device connections.
async fn stop(r: &Remote, cfg: &Config) {
    if let Some(h) = r.listener.lock().unwrap().take() {
        h.abort();
        log!("remote access: stopped");
    }
    r.close_conns(None);
    r.pair_codes.lock().unwrap().clear();
    if cfg.enabled && cfg.mode == RemoteMode::Tailscale {
        if let Some(ts) = tailscale_path() {
            // Only take down a mapping that is ours: the port may belong to someone else
            // when switching on found it taken.
            match serve_owner(&ts, cfg.https_port, cfg.port).await {
                ServeOwner::Ours | ServeOwner::Unknown => {
                    if let Err(e) = serve_off(&ts, cfg.https_port).await {
                        log!("remote access: {e}");
                    }
                }
                ServeOwner::Free | ServeOwner::Other(_) => {}
            }
        }
    }
}

/// Makes a one-time pairing link.
pub fn pair(st: &State) -> Result<RemotePairResult> {
    let r = &st.remote;
    if !r.config.lock().unwrap().enabled {
        return Err(invalid("remote access is off"));
    }
    if r.listener.lock().unwrap().is_none() {
        let why = r.error.lock().unwrap().clone().unwrap_or_else(|| "remote access is not listening".into());
        return Err(err(ErrorCode::Unavailable, why));
    }
    let Some(origin) = r.origin() else {
        let why = match r.config.lock().unwrap().mode {
            RemoteMode::Tailscale => "Tailscale is not serving Muster yet",
            RemoteMode::Lan => "this Mac has no local network address",
            RemoteMode::Proxy => "enter the address devices open first",
        };
        return Err(err(ErrorCode::Unavailable, why));
    };
    let code = hex(&random_bytes(16));
    let mut codes = r.pair_codes.lock().unwrap();
    codes.retain(|_, t| t.elapsed() < PAIR_TTL);
    codes.insert(code.clone(), Instant::now());
    Ok(RemotePairResult { url: format!("{origin}/#pair={code}"), expires_at: now_ms() + PAIR_TTL.as_millis() as i64 })
}

/// Forgets a device and closes its connections.
pub fn revoke(st: &State, id: &str) -> Result<RemoteStatus> {
    if !st.store.lock().unwrap().delete_device(id)? {
        return Err(err(ErrorCode::NotFound, "no such device"));
    }
    st.remote.close_conns(Some(id));
    log!("remote access: revoked device {id}");
    broadcast(st);
    Ok(status(st))
}

/// The device a token belongs to.
pub fn device_for_token(st: &State, token: &str) -> Option<(String, String)> {
    if token.is_empty() {
        return None;
    }
    let hash = hex(&sha256(token.as_bytes()));
    let id = st.store.lock().unwrap().device_for_token_hash(&hash).ok().flatten()?;
    Some((id, hash))
}

/// Whether a device id still owns this token hash (it was not revoked).
pub fn device_valid(st: &State, id: &str, hash: &str) -> bool {
    st.store.lock().unwrap().device_for_token_hash(hash).ok().flatten().as_deref() == Some(id)
}

pub fn enabled(st: &State) -> bool {
    st.remote.config.lock().unwrap().enabled
}

pub fn device_seen(st: &State, id: &str) {
    let _ = st.store.lock().unwrap().touch_device(id, now_ms());
}

// ---------------------------------------------------------------------------
// HTTP
// ---------------------------------------------------------------------------

async fn serve(st: Arc<State>, listener: TcpListener, mode: RemoteMode) {
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(s) => s,
            Err(e) => {
                log!("remote accept: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        // `tailscale serve` and a proxy on the Mac connect from loopback; in LAN mode
        // only private addresses may connect, should the Mac sit on a public one.
        let ok = match mode {
            RemoteMode::Lan => local_peer(peer.ip()),
            RemoteMode::Tailscale | RemoteMode::Proxy => peer.ip().is_loopback(),
        };
        if !ok {
            continue;
        }
        let _ = stream.set_nodelay(true);
        let st = st.clone();
        tokio::spawn(async move {
            if let Err(e) = http(st, stream).await {
                log!("remote connection: {e}");
            }
        });
    }
}

struct Head {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    /// Bytes read past the end of the head.
    rest: Vec<u8>,
}

impl Head {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    fn has_token(&self, name: &str, token: &str) -> bool {
        self.header(name).is_some_and(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case(token)))
    }
}

async fn read_head(stream: &mut TcpStream) -> std::result::Result<Option<Head>, String> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];
    loop {
        let n = stream.read(&mut chunk).await.map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&chunk[..n]);
        let mut headers = [httparse::EMPTY_HEADER; 64];
        let mut req = httparse::Request::new(&mut headers);
        match req.parse(&buf) {
            Ok(httparse::Status::Complete(len)) => {
                return Ok(Some(Head {
                    method: req.method.unwrap_or("").to_string(),
                    path: req.path.unwrap_or("/").to_string(),
                    headers: req
                        .headers
                        .iter()
                        .map(|h| (h.name.to_string(), String::from_utf8_lossy(h.value).into_owned()))
                        .collect(),
                    rest: buf[len..].to_vec(),
                }))
            }
            Ok(httparse::Status::Partial) if buf.len() < MAX_HEAD => continue,
            Ok(httparse::Status::Partial) => return Err("request head too large".into()),
            Err(e) => return Err(format!("bad request: {e}")),
        }
    }
}

async fn http(st: Arc<State>, mut stream: TcpStream) -> std::result::Result<(), String> {
    let head = match tokio::time::timeout(HEAD_TIMEOUT, read_head(&mut stream)).await {
        Ok(Ok(Some(h))) => h,
        Ok(Ok(None)) | Err(_) => return Ok(()),
        Ok(Err(e)) => {
            respond(&mut stream, 400, "text/plain", &[], b"bad request").await;
            return Err(e);
        }
    };
    let path = head.path.split(['?', '#']).next().unwrap_or("/").to_string();
    match (head.method.as_str(), path.as_str()) {
        ("GET", "/ws") if head.has_token("upgrade", "websocket") && head.has_token("connection", "upgrade") => {
            websocket(st, stream, head).await
        }
        ("POST", "/pair") => {
            pair_request(&st, &mut stream, head).await;
            Ok(())
        }
        ("GET" | "HEAD", _) => {
            static_file(&mut stream, &path, head.method == "HEAD").await;
            Ok(())
        }
        _ => {
            respond(&mut stream, 405, "text/plain", &[], b"method not allowed").await;
            Ok(())
        }
    }
}

async fn websocket(st: Arc<State>, mut stream: TcpStream, head: Head) -> std::result::Result<(), String> {
    if !st.remote.origin_allowed(head.header("origin"), head.header("host")) {
        respond(&mut stream, 403, "text/plain", &[], b"origin not allowed").await;
        return Ok(());
    }
    let Some(key) = head.header("sec-websocket-key") else {
        respond(&mut stream, 400, "text/plain", &[], b"missing Sec-WebSocket-Key").await;
        return Ok(());
    };
    let resp = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Accept: {}\r\n\r\n",
        derive_accept_key(key.as_bytes())
    );
    stream.write_all(resp.as_bytes()).await.map_err(|e| e.to_string())?;
    let mut cfg = WebSocketConfig::default();
    cfg.max_message_size = Some(16 << 20);
    cfg.max_frame_size = Some(16 << 20);
    let ws = WebSocketStream::from_partially_read(stream, head.rest, WsRole::Server, Some(cfg)).await;
    crate::server::connection(st, ws, crate::server::Listener::Remote).await
}

#[derive(Deserialize)]
struct PairRequest {
    code: String,
    #[serde(default)]
    name: String,
}

#[derive(Serialize)]
struct PairResponse {
    token: String,
    #[serde(rename = "deviceId")]
    device_id: String,
}

async fn pair_request(st: &Arc<State>, stream: &mut TcpStream, head: Head) {
    if !st.remote.origin_allowed(head.header("origin"), head.header("host")) {
        return respond(stream, 403, "text/plain", &[], b"origin not allowed").await;
    }
    let len: usize = head.header("content-length").and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    if len > MAX_BODY {
        return respond(stream, 413, "text/plain", &[], b"too large").await;
    }
    let mut body = head.rest;
    while body.len() < len {
        let mut chunk = vec![0u8; len - body.len()];
        match tokio::time::timeout(HEAD_TIMEOUT, stream.read(&mut chunk)).await {
            Ok(Ok(n)) if n > 0 => body.extend_from_slice(&chunk[..n]),
            _ => return,
        }
    }
    body.truncate(len);
    let Ok(req) = serde_json::from_slice::<PairRequest>(&body) else {
        return respond(stream, 400, "text/plain", &[], b"bad request").await;
    };
    if st.hello_locked() {
        tokio::time::sleep(Duration::from_secs(1)).await;
        return respond(stream, 429, "text/plain", &[], b"too many attempts; try again later").await;
    }
    let valid = {
        let mut codes = st.remote.pair_codes.lock().unwrap();
        codes.retain(|_, t| t.elapsed() < PAIR_TTL);
        codes.remove(&req.code).is_some()
    };
    if !valid {
        st.hello_failed();
        return respond(stream, 403, "text/plain", &[], b"this pairing link has expired or was already used").await;
    }
    let name: String = req.name.trim().chars().filter(|c| !c.is_control()).take(MAX_DEVICE_NAME).collect();
    let name = if name.is_empty() { "Device".to_string() } else { name };
    let token = hex(&random_bytes(32));
    let added = st.store.lock().unwrap().add_device(&name, &hex(&sha256(token.as_bytes())));
    let device = match added {
        Ok(d) => d,
        Err(e) => {
            log!("remote access: saving device: {}", e.msg);
            return respond(stream, 500, "text/plain", &[], b"could not save the device").await;
        }
    };
    log!("remote access: paired device {} ({})", device.id, device.name);
    broadcast(st);
    let body = serde_json::to_vec(&PairResponse { token, device_id: device.id }).expect("serialise");
    respond(stream, 200, "application/json", &[("Cache-Control", "no-store")], &body).await;
}

/// Where the built front end is: `MUSTER_WEB_DIR`, the app bundle's resources, or the
/// repository's `app/dist` for development builds.
pub fn web_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(d) = std::env::var_os("MUSTER_WEB_DIR").filter(|d| !d.is_empty()) {
        candidates.push(PathBuf::from(d));
    }
    if let Some(exe) = std::env::current_exe().ok().and_then(|e| muster_core::util::canonical(e).ok()) {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("../Resources/web"));
            // The Debian package: binaries in /usr/bin, resources in /usr/lib/Muster.
            candidates.push(dir.join("../lib/Muster/web"));
            candidates.push(dir.join("web"));
            candidates.push(dir.join("../../app/dist"));
        }
    }
    candidates.into_iter().find(|d| d.join("index.html").is_file()).and_then(|d| muster_core::util::canonical(d).ok())
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Resolves a request path to a file inside `root`. Anything unusual is refused rather
/// than decoded: the front end's own file names are plain.
fn resolve_static(root: &Path, path: &str) -> Option<PathBuf> {
    let rel = path.trim_start_matches('/');
    if rel.contains("..")
        || rel.contains('\\')
        || rel.contains('%')
        || (cfg!(windows) && rel.contains(':'))
        || rel.contains('\0')
    {
        return None;
    }
    let file = if rel.is_empty() { root.join("index.html") } else { root.join(rel) };
    let file = muster_core::util::canonical(file).ok()?;
    (file.starts_with(root) && file.is_file()).then_some(file)
}

async fn static_file(stream: &mut TcpStream, path: &str, head_only: bool) {
    let Some(root) = web_dir() else {
        return respond(stream, 503, "text/plain", &[], b"the Muster web app is not installed").await;
    };
    let file = match resolve_static(&root, path) {
        Some(f) => f,
        // An unknown path without an extension is a page of the app.
        None if !path.rsplit('/').next().unwrap_or("").contains('.') => root.join("index.html"),
        None => return respond(stream, 404, "text/plain", &[], b"not found").await,
    };
    let read = tokio::task::spawn_blocking({
        let file = file.clone();
        move || std::fs::read(file)
    });
    let Ok(Ok(body)) = read.await else {
        return respond(stream, 404, "text/plain", &[], b"not found").await;
    };
    let cache = if path.starts_with("/assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    let ctype = content_type(&file);
    let headers = [("Cache-Control", cache), ("Content-Security-Policy", CSP)];
    if head_only {
        return respond_len(stream, 200, ctype, &headers, body.len(), &[]).await;
    }
    respond(stream, 200, ctype, &headers, &body).await
}

async fn respond(stream: &mut TcpStream, code: u16, ctype: &str, extra: &[(&str, &str)], body: &[u8]) {
    respond_len(stream, code, ctype, extra, body.len(), body).await
}

async fn respond_len(stream: &mut TcpStream, code: u16, ctype: &str, extra: &[(&str, &str)], len: usize, body: &[u8]) {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let mut head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {len}\r\nConnection: close\r\n\
         X-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\n"
    );
    for (k, v) in extra {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(body).await;
    let _ = stream.flush().await;
}

// ---------------------------------------------------------------------------
// Addresses
// ---------------------------------------------------------------------------

/// The Mac's address on the local network: the one its default route leaves from.
/// `MUSTER_LAN_ADDRESS` overrides it (tests).
fn lan_address() -> Option<Ipv4Addr> {
    if let Ok(a) = std::env::var("MUSTER_LAN_ADDRESS") {
        return a.parse().ok();
    }
    // Connecting a UDP socket sends nothing; it only picks the route. 192.0.2.1 is a
    // documentation address, never a real host.
    let s = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

/// A peer allowed on the LAN listener: loopback, private, link-local, or Tailscale's
/// shared range (100.64.0.0/10).
fn local_peer(ip: IpAddr) -> bool {
    let v4 = match ip {
        IpAddr::V4(v) => v,
        IpAddr::V6(v) => match v.to_ipv4_mapped() {
            Some(v) => v,
            None => return v.is_loopback(),
        },
    };
    let [a, b, ..] = v4.octets();
    v4.is_loopback() || v4.is_private() || v4.is_link_local() || (a == 100 && (64..128).contains(&b))
}

/// A `Host` header naming this Mac on the local network: an IPv4 address or a `.local`
/// name, with an optional port. Any other name is refused (DNS rebinding).
fn lan_host_ok(host: &str) -> bool {
    let (name, port) = host.split_once(':').unwrap_or((host, ""));
    let port_ok = port.is_empty() || (port.len() <= 5 && port.bytes().all(|b| b.is_ascii_digit()));
    let name_ok = name.parse::<Ipv4Addr>().is_ok()
        || (name.len() > 6
            && name.to_ascii_lowercase().ends_with(".local")
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.'));
    port_ok && name_ok
}

/// `http(s)://host[:port]`, lowercased, without a trailing slash or a default port.
/// None for anything with a path, query, credentials or another scheme: the page
/// expects to be served at the root.
fn normalize_origin(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/').to_ascii_lowercase();
    let (scheme, rest) = url.split_once("://")?;
    if !matches!(scheme, "http" | "https") || rest.is_empty() {
        return None;
    }
    if rest
        .bytes()
        .any(|b| matches!(b, b'/' | b'?' | b'#' | b'@' | b'\\') || b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return None;
    }
    let rest = match rest.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() && !p.contains(']') => {
            if p.is_empty() || p.len() > 5 || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            if (scheme, p) == ("https", "443") || (scheme, p) == ("http", "80") {
                h
            } else {
                rest
            }
        }
        _ => rest,
    };
    Some(format!("{scheme}://{rest}"))
}

// ---------------------------------------------------------------------------
// Tailscale
// ---------------------------------------------------------------------------

/// The `tailscale` command. launchd gives the daemon a minimal PATH, so known places
/// are tried; `MUSTER_TAILSCALE` overrides them.
fn tailscale_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("MUSTER_TAILSCALE").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p)).filter(|p| p.is_file());
    }
    #[cfg(windows)]
    return std::env::var_os("ProgramFiles")
        .map(|p| PathBuf::from(p).join("Tailscale").join("tailscale.exe"))
        .filter(|p| p.is_file())
        .or_else(|| muster_core::winhost::launch::find_program("tailscale"));
    #[cfg(unix)]
    [
        "/usr/local/bin/tailscale",
        "/usr/bin/tailscale",
        "/opt/homebrew/bin/tailscale",
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
}

async fn run_tailscale(ts: &Path, args: &[&str]) -> std::result::Result<String, String> {
    let mut cmd = tokio::process::Command::new(ts);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let child = cmd.spawn().map_err(|e| format!("running tailscale: {e}"))?;
    // `tailscale serve` waits, printing a link, when Serve is not enabled for the tailnet.
    match tokio::time::timeout(Duration::from_secs(20), child.wait_with_output()).await {
        Ok(Ok(out)) if out.status.success() => Ok(String::from_utf8_lossy(&out.stdout).into_owned()),
        Ok(Ok(out)) => {
            let text = format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
            Err(format!("tailscale {}: {}", args.first().unwrap_or(&""), text.trim()))
        }
        Ok(Err(e)) => Err(format!("running tailscale: {e}")),
        Err(_) => Err(format!(
            "tailscale {} did not finish; Serve may need to be enabled for your tailnet (run `tailscale serve` \
             in a terminal to see the link)",
            args.first().unwrap_or(&"")
        )),
    }
}

async fn tailscale_info(ts: Option<&Path>) -> TailscaleInfo {
    let Some(ts) = ts else { return TailscaleInfo::default() };
    let mut info = TailscaleInfo { found: true, ..Default::default() };
    let Ok(out) = run_tailscale(ts, &["status", "--json"]).await else { return info };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&out) else { return info };
    info.running = v["BackendState"] == "Running";
    info.dns_name =
        v["Self"]["DNSName"].as_str().map(|s| s.trim_end_matches('.').to_string()).filter(|s| !s.is_empty());
    info.https = v["CertDomains"].as_array().is_some_and(|a| !a.is_empty());
    info
}

async fn serve_on(ts: &Path, https_port: u16, port: u16) -> std::result::Result<(), String> {
    let https = format!("--https={https_port}");
    let target = format!("http://127.0.0.1:{port}");
    run_tailscale(ts, &["serve", "--bg", &https, &target]).await.map(|_| ())
}

/// Who `tailscale serve` forwards an HTTPS port to.
#[derive(Debug, PartialEq)]
enum ServeOwner {
    /// Not served.
    Free,
    /// Forwarded to this listener.
    Ours,
    /// Forwarded elsewhere: the target, as Tailscale reports it.
    Other(String),
    /// `tailscale serve status` could not be read.
    Unknown,
}

async fn serve_owner(ts: &Path, https_port: u16, port: u16) -> ServeOwner {
    match run_tailscale(ts, &["serve", "status", "--json"]).await {
        Ok(out) => match serde_json::from_str::<serde_json::Value>(out.trim()) {
            Ok(v) => serve_owner_in(&v, https_port, port),
            // Nothing served prints nothing (or `{}`).
            Err(_) if out.trim().is_empty() => ServeOwner::Free,
            Err(_) => ServeOwner::Unknown,
        },
        Err(_) => ServeOwner::Unknown,
    }
}

/// Reads `tailscale serve status --json`: `TCP` lists the ports, `Web` the HTTP
/// handlers by `host:port`.
fn serve_owner_in(v: &serde_json::Value, https_port: u16, port: u16) -> ServeOwner {
    let key = https_port.to_string();
    let tcp = &v["TCP"][&key];
    if tcp.is_null() {
        return ServeOwner::Free;
    }
    if let Some(fwd) = tcp["TCPForward"].as_str() {
        return ServeOwner::Other(fwd.to_string());
    }
    let ours = format!("http://127.0.0.1:{port}");
    let suffix = format!(":{https_port}");
    let mut targets = Vec::new();
    if let Some(web) = v["Web"].as_object() {
        for conf in web.iter().filter(|(h, _)| h.ends_with(&suffix)).map(|(_, c)| c) {
            for h in conf["Handlers"].as_object().into_iter().flat_map(|m| m.values()) {
                let t = h["Proxy"].as_str().map(str::to_string).unwrap_or_else(|| "a file or text handler".into());
                targets.push(t);
            }
        }
    }
    let ours_only =
        |t: &String| t.trim_end_matches('/') == ours || t.trim_end_matches('/') == format!("localhost:{port}");
    match targets.iter().find(|t| !ours_only(t)) {
        Some(other) => ServeOwner::Other(other.clone()),
        None if targets.is_empty() => ServeOwner::Other("something else".into()),
        None => ServeOwner::Ours,
    }
}

async fn serve_off(ts: &Path, https_port: u16) -> std::result::Result<(), String> {
    let https = format!("--https={https_port}");
    run_tailscale(ts, &["serve", &https, "off"]).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_paths_stay_inside_the_root() {
        let dir = std::env::temp_dir().join(format!("muster-web-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join("index.html"), "<html>").unwrap();
        std::fs::write(dir.join("assets/app.js"), "x").unwrap();
        let root = muster_core::util::canonical(&dir).unwrap();
        assert_eq!(resolve_static(&root, "/"), Some(root.join("index.html")));
        assert_eq!(resolve_static(&root, "/assets/app.js"), Some(root.join("assets/app.js")));
        assert_eq!(resolve_static(&root, "/../etc/passwd"), None);
        assert_eq!(resolve_static(&root, "/assets/%2e%2e/x"), None);
        assert_eq!(resolve_static(&root, "/missing.js"), None);
        assert_eq!(resolve_static(&root, "/assets"), None);
    }

    #[test]
    fn origins_are_normalised() {
        assert_eq!(normalize_origin("https://Muster.Example.com/").as_deref(), Some("https://muster.example.com"));
        assert_eq!(normalize_origin("https://muster.example.com:443").as_deref(), Some("https://muster.example.com"));
        assert_eq!(normalize_origin("http://10.0.0.5:9000").as_deref(), Some("http://10.0.0.5:9000"));
        assert_eq!(normalize_origin("https://[fd00::1]:8443").as_deref(), Some("https://[fd00::1]:8443"));
        assert_eq!(normalize_origin("https://example.com/muster"), None);
        assert_eq!(normalize_origin("https://user@example.com"), None);
        assert_eq!(normalize_origin("ftp://example.com"), None);
        assert_eq!(normalize_origin("https://example.com:x"), None);
        assert_eq!(normalize_origin("example.com"), None);
    }

    #[test]
    fn lan_hosts_and_peers() {
        assert!(lan_host_ok("192.168.1.20:7318"));
        assert!(lan_host_ok("my-mac.local:7318"));
        assert!(lan_host_ok("10.0.0.2"));
        assert!(!lan_host_ok("rebind.example.com:7318"));
        assert!(!lan_host_ok("192.168.1.20:abc"));
        assert!(!lan_host_ok(".local"));
        for ip in ["192.168.1.9", "10.1.2.3", "172.16.0.1", "169.254.1.1", "100.100.1.1", "127.0.0.1"] {
            assert!(local_peer(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "100.200.1.1", "172.32.0.1", "2001:db8::1"] {
            assert!(!local_peer(ip.parse().unwrap()), "{ip}");
        }
        assert!(local_peer("::ffff:192.168.0.4".parse().unwrap()));
    }

    #[test]
    fn who_serves_a_tailnet_port() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"TCP":{"8443":{"HTTPS":true},"8444":{"HTTPS":true},"9000":{"TCPForward":"127.0.0.1:22"}},
                "Web":{"host.example.ts.net:8443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:7318"}}},
                       "host.example.ts.net:8444":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:7319"}}}}}"#,
        )
        .unwrap();
        assert_eq!(serve_owner_in(&v, 8443, 7318), ServeOwner::Ours);
        assert_eq!(serve_owner_in(&v, 8443, 7319), ServeOwner::Other("http://127.0.0.1:7318".into()));
        assert_eq!(serve_owner_in(&v, 9000, 7319), ServeOwner::Other("127.0.0.1:22".into()));
        assert_eq!(serve_owner_in(&v, 443, 7319), ServeOwner::Free);
    }

    #[test]
    fn content_types() {
        assert_eq!(content_type(Path::new("a.js")), "text/javascript; charset=utf-8");
        assert_eq!(content_type(Path::new("m.webmanifest")), "application/manifest+json");
        assert_eq!(content_type(Path::new("x")), "application/octet-stream");
    }
}
