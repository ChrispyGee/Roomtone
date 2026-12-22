//! One connection to one Cast device: TLS to port 8009, Cast v2 messages on top.
//!
//! The connection is looked after by a thread of its own: it writes what the program queues,
//! reads what the device says, answers the device's heartbeat and sends its own every few seconds.
//! Callers wait for the device's answer to a request by its `requestId` (with a time limit), so
//! nothing here blocks forever on a device that has gone quiet.
//!
//! Certificates: a Cast device presents a certificate it made for itself, which no authority
//! signed, so it can't be checked the usual way. The program therefore *does not check the
//! certificate chain*, but only ever connects to home-network addresses (`connect` refuses the
//! rest) and still checks that the device proves it holds the key of the certificate it sent.
//! Google's own device-authentication step (which proves a device is genuine) is not done: this
//! sender only plays music to a speaker the person picked on their own network.

use std::collections::HashMap;
use std::io::{ErrorKind, Read};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{ring, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use serde_json::{json, Value};

use super::proto::{self, CastMessage};
use super::Device;
use crate::cast_play::{CastLink, CastSession, Player, SessionStatus};

pub const NS_CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
pub const NS_HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
pub const NS_RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
pub const NS_MEDIA: &str = "urn:x-cast:com.google.cast.media";
/// The Default Media Receiver: Google's own receiver app that plays a web address it is given.
pub const DEFAULT_MEDIA_RECEIVER: &str = "CC1AD845";
const SENDER: &str = "sender-0";
const RECEIVER: &str = "receiver-0";
const PING_EVERY: Duration = Duration::from_secs(5);
/// A device that says nothing for this long is gone.
const SILENCE: Duration = Duration::from_secs(20);

/// Accepts a device's own certificate (see the module note) but still checks its signature.
#[derive(Debug)]
struct HomeNetOnly(Arc<CryptoProvider>);

impl ServerCertVerifier for HomeNetOnly {
    fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

fn tls_config() -> Result<Arc<ClientConfig>, String> {
    // rustls 0.23.49 marks this provider deprecated only for lacking post-quantum key exchange, which
    // a Cast device (an old TLS server on the home network) can't use; the behaviour is unchanged.
    #[allow(deprecated)]
    let provider = Arc::new(ring::default_provider());
    let cfg = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(HomeNetOnly(provider)))
        .with_no_client_auth();
    Ok(Arc::new(cfg))
}

/// Connects to real devices (the program's own sender).
pub struct NetLink;

impl CastLink for NetLink {
    fn connect(&self, dev: &Device) -> Result<Arc<dyn CastSession>, String> {
        Ok(NetSession::connect(dev)?)
    }
}

#[derive(Default)]
struct Inner {
    /// Why the connection is over, once it is.
    closed: Option<String>,
    /// The receiver app's `transportId` and `sessionId`, while it runs.
    app: Option<(String, String)>,
    /// Which app that is (its id and its name on the device's screen).
    app_id: String,
    /// The app's `transportId` that we have opened a virtual connection to.
    connected: Option<String>,
    /// We started the player, so we may end it when we leave. (An app that was already playing
    /// when we connected is left alone unless a person says stop.)
    ours: bool,
    /// We asked the receiver to end its app, and are waiting for it to go.
    stopping: bool,
    title: String,
    live: bool,
    /// An app we launched has since ended (someone else started something).
    app_gone: bool,
    media_session: Option<i64>,
    player: Player,
    position: f32,
    duration: f32,
    at: Option<Instant>,
    idle_reason: Option<String>,
    volume: Option<(f32, bool)>,
    /// Answers by `requestId`, waiting to be picked up.
    replies: HashMap<u64, Value>,
}

struct Shared {
    m: Mutex<Inner>,
    cv: Condvar,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.m.lock().unwrap_or_else(|e| e.into_inner())
    }
}

enum Out {
    Msg(CastMessage),
    Shutdown,
}

pub struct NetSession {
    tx: Sender<Out>,
    sh: Arc<Shared>,
    next: AtomicU64,
    name: String,
}

fn closed_words(name: &str) -> String {
    t!("The connection to {name} was lost.", name = name).to_string()
}

impl NetSession {
    /// Connect to a device on the home network, say hello and read what it is doing.
    pub fn connect(dev: &Device) -> Result<Arc<NetSession>, String> {
        let name = dev.name.clone();
        if !crate::local_play::is_private_host(&dev.ip.to_string()) {
            return Err(t!("{name} isn't on your home network, so Roomtone won't connect to it.", name = name).to_string());
        }
        let shown = name.clone();
        let cant = move |e: &dyn std::fmt::Display| t!("Couldn't reach {name}: {error}", name = shown, error = e.to_string()).to_string();
        let tcp = TcpStream::connect_timeout(&SocketAddr::new(dev.ip, dev.port), Duration::from_secs(5)).map_err(|e| cant(&e))?;
        let _ = tcp.set_nodelay(true);
        let _ = tcp.set_read_timeout(Some(Duration::from_millis(100)));
        let _ = tcp.set_write_timeout(Some(Duration::from_secs(5)));
        let conn = ClientConnection::new(tls_config()?, ServerName::IpAddress(dev.ip.into())).map_err(|e| cant(&e))?;
        let mut stream = StreamOwned::new(conn, tcp);
        // The first write finishes the TLS handshake.
        let hello = CastMessage::json(SENDER, RECEIVER, NS_CONNECTION, &json!({"type": "CONNECT", "origin": {}, "userAgent": "Roomtone", "connType": 0}));
        proto::write_frame(&mut stream, &hello).map_err(|e| cant(&e))?;

        let (tx, rx) = channel::<Out>();
        let sh = Arc::new(Shared { m: Mutex::new(Inner::default()), cv: Condvar::new() });
        {
            let sh = sh.clone();
            let name = name.clone();
            thread::spawn(move || io_loop(stream, rx, sh, name));
        }
        let s = Arc::new(NetSession { tx, sh, next: AtomicU64::new(0), name });
        // What is the device doing, and how loud is it? (Also proves it speaks Cast.)
        s.request(NS_RECEIVER, RECEIVER, json!({"type": "GET_STATUS"}), Duration::from_secs(5)).map_err(|e| cant(&e))?;
        // Something may already be playing that this connection didn't start: join it (only
        // listening and asking; nothing is changed).
        s.attach(true);
        Ok(s)
    }

    fn send(&self, ns: &str, dest: &str, payload: Value) {
        let _ = self.tx.send(Out::Msg(CastMessage::json(SENDER, dest, ns, &payload)));
    }

    /// Send a request and wait for the answer with its `requestId`.
    fn request(&self, ns: &str, dest: &str, mut payload: Value, timeout: Duration) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        payload["requestId"] = json!(id);
        if let Some(why) = self.sh.lock().closed.clone() {
            return Err(why);
        }
        self.send(ns, dest, payload);
        let until = Instant::now() + timeout;
        let mut g = self.sh.lock();
        loop {
            if let Some(v) = g.replies.remove(&id) {
                return Ok(v);
            }
            if let Some(why) = g.closed.clone() {
                return Err(why);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(t!("{name} didn't answer.", name = self.name).to_string());
            }
            g = self.sh.cv.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Make sure the Default Media Receiver is running; returns its transport and session ids.
    fn ensure_app(&self) -> Result<(String, String), String> {
        if let Some(a) = self.ours_running() {
            self.attach(false);
            return Ok(a);
        }
        self.request(NS_RECEIVER, RECEIVER, json!({"type": "GET_STATUS"}), Duration::from_secs(5))?;
        if self.ours_running().is_none() {
            let r = self.request(NS_RECEIVER, RECEIVER, json!({"type": "LAUNCH", "appId": DEFAULT_MEDIA_RECEIVER}), Duration::from_secs(10))?;
            if r["type"] == "LAUNCH_ERROR" {
                let why = r["reason"].as_str().unwrap_or("it refused");
                return Err(t!("{name} wouldn't start its player ({why}).", name = self.name, why = why).to_string());
            }
        }
        // The device lists the running app in its status messages; wait until it does.
        let until = Instant::now() + Duration::from_secs(10);
        let app = {
            let mut g = self.sh.lock();
            loop {
                if let Some(a) = g.app.clone().filter(|_| g.app_id == DEFAULT_MEDIA_RECEIVER) {
                    break a;
                }
                if let Some(why) = g.closed.clone() {
                    return Err(why);
                }
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(t!("{name} didn't start its player.", name = self.name).to_string());
                }
                g = self.sh.cv.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
            }
        };
        self.attach(false);
        let mut g = self.sh.lock();
        g.app_gone = false;
        g.ours = true;
        Ok(app)
    }

    /// Our player, if it is the one running.
    fn ours_running(&self) -> Option<(String, String)> {
        let g = self.sh.lock();
        g.app.clone().filter(|_| g.app_id == DEFAULT_MEDIA_RECEIVER)
    }

    /// Open a virtual connection to whatever app is running, once, and (if asked) learn what it is
    /// playing, so that pause, play and stop work on something this connection didn't start.
    fn attach(&self, ask: bool) {
        let (app, connected) = {
            let g = self.sh.lock();
            (g.app.clone(), g.connected.clone())
        };
        let Some((transport, _)) = app else { return };
        if connected.as_deref() == Some(&transport) {
            return;
        }
        self.send(NS_CONNECTION, &transport, json!({"type": "CONNECT", "origin": {}, "userAgent": "Roomtone", "connType": 0}));
        self.sh.lock().connected = Some(transport.clone());
        if ask {
            let _ = self.request(NS_MEDIA, &transport, json!({"type": "GET_STATUS"}), Duration::from_secs(3));
        }
    }

    fn media_command(&self, kind: &str, extra: Value) -> Result<(), String> {
        self.attach(true);
        let (transport, ms) = {
            let g = self.sh.lock();
            (g.app.as_ref().map(|a| a.0.clone()), g.media_session)
        };
        let (Some(transport), Some(ms)) = (transport, ms) else { return Err(t!("Nothing is loaded on {name} right now.", name = self.name).to_string()) };
        let mut payload = json!({"type": kind, "mediaSessionId": ms});
        if let (Some(p), Some(e)) = (payload.as_object_mut(), extra.as_object()) {
            p.extend(e.clone());
        }
        let r = self.request(NS_MEDIA, &transport, payload, Duration::from_secs(5))?;
        match r["type"].as_str() {
            Some("INVALID_REQUEST") | Some("INVALID_PLAYER_STATE") => {
                Err(t!("{name} couldn't do that ({why}).", name = self.name, why = r["reason"].as_str().unwrap_or("not now")).to_string())
            }
            _ => Ok(()),
        }
    }
}

impl CastSession for NetSession {
    fn load(&self, url: &str, content_type: &str, title: &str, artist: &str, art: &str, live: bool) -> Result<(), String> {
        let (transport, session) = self.ensure_app()?;
        let mut metadata = json!({"metadataType": 3, "title": title});
        if !artist.is_empty() {
            metadata["artist"] = json!(artist);
        }
        if art.starts_with("http://") || art.starts_with("https://") {
            metadata["images"] = json!([{"url": art}]);
        }
        {
            let mut g = self.sh.lock();
            g.player = Player::Buffering;
            g.idle_reason = None;
            g.position = 0.0;
            g.duration = 0.0;
            g.at = Some(Instant::now());
            g.media_session = None;
        }
        let payload = json!({
            "type": "LOAD",
            "sessionId": session,
            "media": {"contentId": url, "streamType": if live { "LIVE" } else { "BUFFERED" }, "contentType": content_type, "metadata": metadata},
            "autoplay": true,
            "currentTime": 0,
        });
        let r = self.request(NS_MEDIA, &transport, payload, Duration::from_secs(20))?;
        match r["type"].as_str() {
            Some("LOAD_FAILED") | Some("LOAD_CANCELLED") | Some("INVALID_REQUEST") => {
                let why = r["detailedErrorCode"]
                    .as_i64()
                    .map(|c| format!("error {c}"))
                    .or_else(|| r["reason"].as_str().map(str::to_string))
                    .unwrap_or_else(|| "it wouldn't play it".into());
                Err(t!("{name} couldn't play it: {why}.", name = self.name, why = why).to_string())
            }
            _ => Ok(()),
        }
    }
    fn play(&self) -> Result<(), String> {
        self.media_command("PLAY", json!({}))
    }
    fn pause(&self) -> Result<(), String> {
        self.media_command("PAUSE", json!({}))
    }
    fn seek(&self, secs: f32) -> Result<(), String> {
        self.media_command("SEEK", json!({"currentTime": secs.max(0.0)}))
    }
    fn stop(&self) {
        // End the device's whole app, not only the item in it: stopping one item can leave another
        // that was started elsewhere playing.
        let app = {
            let mut g = self.sh.lock();
            g.stopping = true;
            g.app.clone()
        };
        if let Some((_, session)) = app {
            let _ = self.request(NS_RECEIVER, RECEIVER, json!({"type": "STOP", "sessionId": session}), Duration::from_secs(3));
        }
        let mut g = self.sh.lock();
        g.stopping = false;
        g.app = None;
        g.connected = None;
        g.app_gone = false;
        g.player = Player::Idle;
        g.idle_reason = Some("CANCELLED".into());
        g.media_session = None;
        g.title.clear();
    }
    fn set_volume(&self, level: f32, muted: bool) -> Result<(), String> {
        let level = level.clamp(0.0, 1.0);
        self.request(NS_RECEIVER, RECEIVER, json!({"type": "SET_VOLUME", "volume": {"level": level, "muted": muted}}), Duration::from_secs(5))?;
        Ok(())
    }
    fn status(&self) -> SessionStatus {
        let g = self.sh.lock();
        let mut position = g.position;
        if g.player == Player::Playing {
            if let Some(at) = g.at {
                position += at.elapsed().as_secs_f32();
            }
        }
        let failed = if let Some(why) = &g.closed {
            Some(why.clone())
        } else if g.app_gone {
            Some(t!("{name} stopped playing. Something else may have started on it.", name = self.name).to_string())
        } else if g.player == Player::Idle && g.idle_reason.as_deref() == Some("ERROR") {
            Some(t!("{name} stopped because it couldn't keep playing this.", name = self.name).to_string())
        } else {
            None
        };
        SessionStatus {
            player: g.player,
            position: if g.duration > 0.0 { position.min(g.duration) } else { position },
            duration: g.duration,
            ended: g.player == Player::Idle && g.idle_reason.as_deref() == Some("FINISHED"),
            failed,
            volume: g.volume,
            title: g.title.clone(),
            live: g.live,
        }
    }
    fn close(&self) {
        let (app, ours) = {
            let g = self.sh.lock();
            (g.app.clone(), g.ours)
        };
        if let Some((transport, session)) = app {
            // Leave the speaker free: end the player we started, then the connection. What was
            // already playing when we connected is not ours to end.
            if ours {
                self.send(NS_RECEIVER, RECEIVER, json!({"type": "STOP", "sessionId": session, "requestId": self.next.fetch_add(1, Ordering::SeqCst) + 1}));
            }
            self.send(NS_CONNECTION, &transport, json!({"type": "CLOSE"}));
        }
        self.send(NS_CONNECTION, RECEIVER, json!({"type": "CLOSE"}));
        let _ = self.tx.send(Out::Shutdown);
    }
}

impl Drop for NetSession {
    fn drop(&mut self) {
        let _ = self.tx.send(Out::Shutdown);
    }
}

fn close_with(sh: &Shared, why: String) {
    let mut g = sh.lock();
    if g.closed.is_none() {
        g.closed = Some(why);
    }
    drop(g);
    sh.cv.notify_all();
}

fn io_loop(mut stream: StreamOwned<ClientConnection, TcpStream>, rx: std::sync::mpsc::Receiver<Out>, sh: Arc<Shared>, name: String) {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut last_rx = Instant::now();
    let mut last_ping = Instant::now();
    loop {
        // Everything queued goes out first.
        let mut shutdown = false;
        while let Ok(o) = rx.try_recv() {
            match o {
                Out::Msg(m) => {
                    if let Err(e) = proto::write_frame(&mut stream, &m) {
                        close_with(&sh, closed_words(&name));
                        let _ = e;
                        return;
                    }
                }
                Out::Shutdown => shutdown = true,
            }
        }
        if shutdown {
            stream.conn.send_close_notify();
            let _ = std::io::Write::flush(&mut stream);
            close_with(&sh, "Disconnected.".to_string());
            return;
        }
        if last_ping.elapsed() >= PING_EVERY {
            last_ping = Instant::now();
            let ping = CastMessage::json(SENDER, RECEIVER, NS_HEARTBEAT, &json!({"type": "PING"}));
            if proto::write_frame(&mut stream, &ping).is_err() {
                close_with(&sh, closed_words(&name));
                return;
            }
        }
        match stream.read(&mut chunk) {
            Ok(0) => {
                close_with(&sh, closed_words(&name));
                return;
            }
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                last_rx = Instant::now();
                loop {
                    match proto::take_frame(&mut buf) {
                        Ok(Some(m)) => {
                            for reply in handle(&sh, m) {
                                if proto::write_frame(&mut stream, &reply).is_err() {
                                    close_with(&sh, closed_words(&name));
                                    return;
                                }
                            }
                        }
                        Ok(None) => break,
                        Err(_) => {
                            close_with(&sh, closed_words(&name));
                            return;
                        }
                    }
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(_) => {
                close_with(&sh, closed_words(&name));
                return;
            }
        }
        if last_rx.elapsed() > SILENCE {
            close_with(&sh, closed_words(&name));
            return;
        }
    }
}

fn player_of(s: &str) -> Player {
    match s {
        "PLAYING" => Player::Playing,
        "PAUSED" => Player::Paused,
        "BUFFERING" => Player::Buffering,
        _ => Player::Idle,
    }
}

/// Act on one message from the device; returns what to send back.
fn handle(sh: &Shared, m: CastMessage) -> Vec<CastMessage> {
    let mut out = vec![];
    let Some(p) = m.payload() else { return out };
    let kind = p["type"].as_str().unwrap_or("");
    let mut g = sh.lock();
    match (m.namespace.as_str(), kind) {
        (NS_HEARTBEAT, "PING") => out.push(CastMessage::json(SENDER, RECEIVER, NS_HEARTBEAT, &json!({"type": "PONG"}))),
        (NS_CONNECTION, "CLOSE") => {
            if m.source == RECEIVER {
                g.closed.get_or_insert_with(|| "The speaker closed the connection.".to_string());
            } else if g.app.as_ref().is_some_and(|a| a.0 == m.source) {
                g.app = None;
                g.media_session = None;
                g.app_gone = true;
                g.player = Player::Idle;
            }
        }
        (NS_RECEIVER, "RECEIVER_STATUS") => {
            let status = &p["status"];
            if let Some(v) = status["volume"]["level"].as_f64() {
                g.volume = Some((v as f32, status["volume"]["muted"].as_bool().unwrap_or(false)));
            }
            // Our player if it is running, otherwise any app that plays media (so it can be paused).
            let apps = status["applications"].as_array();
            let has_media = |a: &Value| a["namespaces"].as_array().is_some_and(|n| n.iter().any(|x| x["name"] == NS_MEDIA));
            let usable = apps.and_then(|apps| apps.iter().find(|a| a["appId"] == DEFAULT_MEDIA_RECEIVER).or_else(|| apps.iter().find(|a| has_media(a))));
            match usable {
                Some(a) => {
                    if let (Some(t), Some(s)) = (a["transportId"].as_str(), a["sessionId"].as_str()) {
                        if g.app.as_ref().map(|x| (&x.0[..], &x.1[..])) != Some((t, s)) {
                            let was_ours_player = g.app.is_some() && g.app_id == DEFAULT_MEDIA_RECEIVER;
                            let id = a["appId"].as_str().unwrap_or("").to_string();
                            if g.app.as_ref().is_some_and(|x| x.0 != t) {
                                g.connected = None;
                                g.media_session = None;
                                g.player = Player::Idle;
                                g.title.clear();
                            }
                            // Someone put another app in place of the player we were using.
                            if was_ours_player && id != DEFAULT_MEDIA_RECEIVER && !g.stopping {
                                g.app_gone = true;
                            }
                            g.app = Some((t.to_string(), s.to_string()));
                            g.app_id = id;
                        }
                    }
                }
                None => {
                    if g.app.take().is_some() {
                        g.media_session = None;
                        g.connected = None;
                        g.title.clear();
                        g.player = Player::Idle;
                        if !g.stopping {
                            g.app_gone = true;
                        }
                    }
                }
            }
        }
        (NS_MEDIA, "MEDIA_STATUS") => {
            if let Some(s) = p["status"].as_array().and_then(|a| a.first()) {
                if let Some(ms) = s["mediaSessionId"].as_i64() {
                    g.media_session = Some(ms);
                }
                g.player = player_of(s["playerState"].as_str().unwrap_or("IDLE"));
                g.idle_reason = s["idleReason"].as_str().map(str::to_string);
                if let Some(t) = s["currentTime"].as_f64() {
                    g.position = t as f32;
                    g.at = Some(Instant::now());
                }
                if let Some(d) = s["media"]["duration"].as_f64() {
                    g.duration = d as f32;
                }
                if s["media"].is_object() {
                    g.live = s["media"]["streamType"] == "LIVE";
                    g.title = s["media"]["metadata"]["title"].as_str().unwrap_or("").to_string();
                }
                if let Some(v) = s["volume"]["level"].as_f64() {
                    g.volume = Some((v as f32, s["volume"]["muted"].as_bool().unwrap_or(false)));
                }
            }
        }
        _ => {}
    }
    if let Some(id) = p["requestId"].as_u64().filter(|&i| i != 0) {
        if g.replies.len() > 64 {
            g.replies.clear();
        }
        g.replies.insert(id, p);
    }
    drop(g);
    sh.cv.notify_all();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::PrivateKeyDer;
    use rustls::{ServerConfig, ServerConnection};
    use std::io::Write;
    use std::net::TcpListener;

    /// A stand-in for a Cast device, on this computer: a TLS server with a self-signed certificate
    /// (a throw-away one made for these tests) that answers like the real thing, as far as
    /// Roomtone uses it. Records what it was sent.
    struct Fake {
        port: u16,
        log: Arc<Mutex<Vec<String>>>,
        /// Messages to send to the sender unprompted (namespace, payload).
        outbox: Arc<Mutex<Vec<(String, Value)>>>,
        loads: Arc<Mutex<Vec<Value>>>,
    }

    fn fake() -> Fake {
        fake_with(false)
    }

    /// `busy`: something is already playing on the device before anyone connects (a live station
    /// started by an earlier run, or by another app).
    fn fake_with(busy: bool) -> Fake {
        // A throw-away certificate made on the spot, as a real device makes its own.
        let made = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
        let certs = vec![CertificateDer::from_pem_slice(made.cert.pem().as_bytes()).unwrap()];
        let key = PrivateKeyDer::from_pem_slice(made.signing_key.serialize_pem().as_bytes()).unwrap();
        #[allow(deprecated)]
        let provider = Arc::new(ring::default_provider());
        let cfg =
            Arc::new(ServerConfig::builder_with_provider(provider).with_safe_default_protocol_versions().unwrap().with_no_client_auth().with_single_cert(certs, key).unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let f = Fake { port, log: Default::default(), outbox: Default::default(), loads: Default::default() };
        let (log, outbox, loads) = (f.log.clone(), f.outbox.clone(), f.loads.clone());
        thread::spawn(move || {
            let Ok((tcp, _)) = listener.accept() else { return };
            tcp.set_read_timeout(Some(Duration::from_millis(30))).unwrap();
            let mut stream = rustls::StreamOwned::new(ServerConnection::new(cfg).unwrap(), tcp);
            let (mut buf, mut chunk) = (Vec::new(), [0u8; 4096]);
            let (mut app, mut player, mut ms_pos) = (busy, if busy { "PLAYING" } else { "IDLE" }, 0.0f64);
            let status = |app: bool, req: u64| {
                let apps =
                    if app { json!([{"appId": DEFAULT_MEDIA_RECEIVER, "transportId": "web-1", "sessionId": "sess-1", "namespaces": [{"name": NS_MEDIA}]}]) } else { json!([]) };
                json!({"type": "RECEIVER_STATUS", "requestId": req, "status": {"applications": apps, "volume": {"level": 0.4, "muted": false}}})
            };
            let media = |player: &str, pos: f64, req: u64| json!({"type": "MEDIA_STATUS", "requestId": req, "status": [{"mediaSessionId": 1, "playerState": player, "currentTime": pos, "media": {"duration": 200.0, "streamType": "BUFFERED", "metadata": {"title": "Already on"}}}]});
            loop {
                for (ns, p) in outbox.lock().unwrap().drain(..) {
                    if ns == NS_RECEIVER {
                        app = p["status"]["applications"].as_array().is_some_and(|a| !a.is_empty());
                    }
                    if proto::write_frame(&mut stream, &CastMessage::json(if ns == NS_RECEIVER { RECEIVER } else { "web-1" }, SENDER, &ns, &p)).is_err() {
                        return;
                    }
                }
                match stream.read(&mut chunk) {
                    Ok(0) => return,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                    Err(_) => return,
                }
                while let Ok(Some(m)) = proto::take_frame(&mut buf) {
                    let p = m.payload().unwrap_or(json!({}));
                    let kind = p["type"].as_str().unwrap_or("").to_string();
                    let req = p["requestId"].as_u64().unwrap_or(0);
                    log.lock().unwrap().push(format!("{} {} -> {}", m.namespace.rsplit('.').next().unwrap(), kind, m.destination));
                    let reply: Option<(&str, Value)> = match (m.namespace.as_str(), kind.as_str()) {
                        (NS_HEARTBEAT, "PING") => Some((NS_HEARTBEAT, json!({"type": "PONG"}))),
                        (NS_RECEIVER, "GET_STATUS") => Some((NS_RECEIVER, status(app, req))),
                        (NS_RECEIVER, "LAUNCH") => {
                            app = true;
                            Some((NS_RECEIVER, status(true, req)))
                        }
                        (NS_RECEIVER, "SET_VOLUME") => Some((NS_RECEIVER, status(app, req))),
                        (NS_RECEIVER, "STOP") => {
                            app = false;
                            Some((NS_RECEIVER, status(false, req)))
                        }
                        (NS_MEDIA, "GET_STATUS") => {
                            if player == "IDLE" {
                                Some((NS_MEDIA, json!({"type": "MEDIA_STATUS", "requestId": req, "status": []})))
                            } else {
                                Some((NS_MEDIA, media(player, ms_pos, req)))
                            }
                        }
                        (NS_MEDIA, "LOAD") => {
                            loads.lock().unwrap().push(p.clone());
                            if p["media"]["contentId"].as_str().is_some_and(|c| c.contains("bad")) {
                                Some((NS_MEDIA, json!({"type": "LOAD_FAILED", "requestId": req, "detailedErrorCode": 905})))
                            } else {
                                player = "PLAYING";
                                ms_pos = 0.0;
                                Some((NS_MEDIA, media(player, ms_pos, req)))
                            }
                        }
                        (NS_MEDIA, "PAUSE") => {
                            player = "PAUSED";
                            Some((NS_MEDIA, media(player, ms_pos, req)))
                        }
                        (NS_MEDIA, "PLAY") => {
                            player = "PLAYING";
                            Some((NS_MEDIA, media(player, ms_pos, req)))
                        }
                        (NS_MEDIA, "SEEK") => {
                            ms_pos = p["currentTime"].as_f64().unwrap_or(0.0);
                            Some((NS_MEDIA, media(player, ms_pos, req)))
                        }
                        (NS_MEDIA, "STOP") => {
                            player = "IDLE";
                            Some((NS_MEDIA, json!({"type": "MEDIA_STATUS", "requestId": req, "status": [{"mediaSessionId": 1, "playerState": "IDLE", "idleReason": "CANCELLED"}]})))
                        }
                        _ => None,
                    };
                    if let Some((ns, payload)) = reply {
                        let from = if ns == NS_MEDIA { "web-1" } else { RECEIVER };
                        if proto::write_frame(&mut stream, &CastMessage::json(from, SENDER, ns, &payload)).is_err() {
                            return;
                        }
                        let _ = stream.flush();
                    }
                }
            }
        });
        f
    }

    fn device(port: u16) -> Device {
        Device { id: "fake".into(), name: "Fake speaker".into(), model: "Test".into(), ip: "127.0.0.1".parse().unwrap(), port, group: false, audio_only: true }
    }

    fn wait(cond: impl Fn() -> bool) -> bool {
        crate::test_support::wait_for(5, cond)
    }

    #[test]
    fn the_whole_conversation_with_a_device_with_its_own_certificate() {
        crate::test_support::isolate();
        let f = fake();
        let s = NetSession::connect(&device(f.port)).expect("the device's self-signed certificate is accepted on the home network");
        // Connecting reads the device's volume and starts nothing.
        assert_eq!(s.status().volume, Some((0.4, false)));
        assert_eq!(s.status().player, Player::Idle);
        assert!(!f.log.lock().unwrap().iter().any(|l| l.starts_with("media") || l.contains("LAUNCH")), "{:?}", f.log.lock().unwrap());

        s.load("http://192.168.1.5:52880/t/a.flac", "audio/flac", "A song", "An artist", "http://192.168.1.5/art.jpg", false).unwrap();
        let load = f.loads.lock().unwrap()[0].clone();
        assert_eq!(load["media"]["contentId"], "http://192.168.1.5:52880/t/a.flac");
        assert_eq!(load["media"]["contentType"], "audio/flac");
        assert_eq!(load["media"]["streamType"], "BUFFERED");
        assert_eq!(load["media"]["metadata"]["title"], "A song");
        assert_eq!(load["media"]["metadata"]["images"][0]["url"], "http://192.168.1.5/art.jpg");
        assert_eq!(load["sessionId"], "sess-1");
        assert_eq!(load["autoplay"], true);
        let st = s.status();
        assert_eq!((st.player, st.duration), (Player::Playing, 200.0));

        s.pause().unwrap();
        assert_eq!(s.status().player, Player::Paused);
        s.play().unwrap();
        assert_eq!(s.status().player, Player::Playing);
        s.seek(42.0).unwrap();
        assert!(s.status().position >= 42.0);
        s.set_volume(0.25, false).unwrap();
        s.stop();
        assert_eq!(s.status().player, Player::Idle);
        s.close();
        assert!(wait(|| f.log.lock().unwrap().iter().any(|l| l.starts_with("connection CLOSE"))));

        let log = f.log.lock().unwrap().join("\n");
        let at = |needle: &str| log.find(needle).unwrap_or_else(|| panic!("{needle} missing in\n{log}"));
        assert!(at("connection CONNECT -> receiver-0") < at("receiver GET_STATUS"));
        assert!(at("receiver LAUNCH") < at("connection CONNECT -> web-1"));
        assert!(at("connection CONNECT -> web-1") < at("media LOAD -> web-1"));
        assert!(at("media LOAD") < at("media PAUSE") && at("media PAUSE") < at("media PLAY") && at("media PLAY") < at("media SEEK"));
        assert!(at("media SEEK") < at("receiver SET_VOLUME") && at("receiver SET_VOLUME") < at("receiver STOP"));
        assert!(!log.contains("media STOP"), "stopping ends the whole app on the device, not only one item");
    }

    #[test]
    fn a_station_is_loaded_as_live_and_a_refused_address_is_said_so() {
        crate::test_support::isolate();
        let f = fake();
        let s = NetSession::connect(&device(f.port)).unwrap();
        s.load("https://radio.example/live", "audio/mpeg", "Test FM", "", "", true).unwrap();
        assert_eq!(f.loads.lock().unwrap()[0]["media"]["streamType"], "LIVE");
        let e = s.load("https://radio.example/bad.mp3", "audio/mpeg", "Bad", "", "", false).unwrap_err();
        assert!(e.contains("Fake speaker") && e.contains("905"), "{e}");
        s.close();
    }

    #[test]
    fn the_device_saying_a_song_finished_or_another_app_taking_over_shows_in_the_status() {
        crate::test_support::isolate();
        let f = fake();
        let s = NetSession::connect(&device(f.port)).unwrap();
        s.load("https://cdn.example/a.mp3", "audio/mpeg", "A", "", "", false).unwrap();
        f.outbox
            .lock()
            .unwrap()
            .push((NS_MEDIA.into(), json!({"type": "MEDIA_STATUS", "requestId": 0, "status": [{"mediaSessionId": 1, "playerState": "IDLE", "idleReason": "FINISHED"}]})));
        assert!(wait(|| s.status().ended), "{:?}", s.status());
        assert!(s.status().failed.is_none());
        s.load("https://cdn.example/b.mp3", "audio/mpeg", "B", "", "", false).unwrap();
        // Someone starts YouTube on the speaker: our app is no longer listed.
        f.outbox
            .lock()
            .unwrap()
            .push((NS_RECEIVER.into(), json!({"type": "RECEIVER_STATUS", "requestId": 0, "status": {"applications": [], "volume": {"level": 0.4, "muted": false}}})));
        assert!(wait(|| s.status().failed.is_some()), "{:?}", s.status());
        assert!(s.status().failed.unwrap().contains("Fake speaker"));
    }

    #[test]
    fn a_device_that_hangs_up_is_reported_and_commands_then_fail_quickly() {
        crate::test_support::isolate();
        let f = fake();
        let s = NetSession::connect(&device(f.port)).unwrap();
        drop(f); // the server thread keeps the connection; end it from the sender's side instead
        s.close();
        assert!(wait(|| s.status().failed.is_some()));
        let t = Instant::now();
        assert!(s.pause().is_err());
        assert!(s.set_volume(0.5, false).is_err());
        assert!(t.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn addresses_off_the_home_network_are_refused_without_connecting() {
        crate::test_support::isolate();
        for ip in ["8.8.8.8", "93.184.216.34", "2606:4700::1111"] {
            let d = Device { ip: ip.parse().unwrap(), ..device(8009) };
            let t = Instant::now();
            let e = NetSession::connect(&d).err().expect("refused");
            assert!(e.contains("home network"), "{e}");
            assert!(t.elapsed() < Duration::from_secs(1), "no connection was tried for {ip}");
        }
    }

    #[test]
    fn nothing_listening_is_said_in_words() {
        crate::test_support::isolate();
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let e = NetSession::connect(&device(port)).err().expect("refused");
        assert!(e.contains("Couldn't reach Fake speaker"), "{e}");
    }

    #[test]
    fn something_already_playing_is_joined_and_can_be_paused_and_stopped() {
        crate::test_support::isolate();
        let f = fake_with(true);
        let s = NetSession::connect(&device(f.port)).unwrap();
        let st = s.status();
        assert_eq!((st.player, st.title.as_str()), (Player::Playing, "Already on"), "{st:?}");
        assert!(st.failed.is_none());
        {
            let log = f.log.lock().unwrap().join("\n");
            assert!(log.contains("connection CONNECT -> web-1") && log.contains("media GET_STATUS"), "{log}");
            assert!(!log.contains("LAUNCH") && !log.contains("LOAD"), "joining changes nothing: {log}");
        }
        s.pause().unwrap();
        assert_eq!(s.status().player, Player::Paused);
        s.play().unwrap();
        s.stop();
        assert_eq!(s.status().player, Player::Idle);
        assert!(s.status().failed.is_none(), "a stop we asked for is not a takeover: {:?}", s.status());
        assert!(f.log.lock().unwrap().iter().any(|l| l.starts_with("receiver STOP")));
        s.close();
    }

    #[test]
    fn leaving_does_not_end_what_we_only_joined() {
        crate::test_support::isolate();
        let f = fake_with(true);
        let s = NetSession::connect(&device(f.port)).unwrap();
        s.close();
        assert!(wait(|| f.log.lock().unwrap().iter().any(|l| l.starts_with("connection CLOSE"))));
        assert!(!f.log.lock().unwrap().iter().any(|l| l.starts_with("receiver STOP")), "{:?}", f.log.lock().unwrap());
    }
}
