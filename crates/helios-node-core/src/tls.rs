//! The `tls` transport (`docs/protocol.md`, "Linking nodes over TLS"):
//! a node's control and object services on one TCP port, under TLS, with
//! no certificate authority.
//!
//! - **The certificate.** Each vault mints, once, a self-signed
//!   certificate and its key ([`certificate`]), kept in the vault's
//!   `nodes/self` beside its identity (never replicated). Its fingerprint
//!   is the SHA-256 of the certificate's DER bytes, as lowercase hex.
//! - **Pinning.** The first connection, while pairing (`nodes.add`), takes
//!   the certificate presented (or checks the one `nodes.add` was given);
//!   once the remote's `nodes.hello` accepts the pairing token, its
//!   fingerprint is recorded with the known node. Every later connection
//!   requires that exact fingerprint: another certificate fails the
//!   handshake, and the link is `refused` with both fingerprints in the
//!   reason. The handshake's signature is checked against the presented
//!   certificate's key, so a pinned certificate cannot be replayed
//!   without its private key.
//! - **One port, two channels.** After the handshake the client sends one
//!   line, `{"channel":"control"}` or `{"channel":"objects"}`; then the
//!   stream carries that channel's protocol, exactly as on the Unix
//!   sockets. The control channel answers `nodes.hello` only. The bus
//!   channel, `{"channel":"bus"}`, is served when [`serve_with`] is given
//!   the node's bus (`crate::bus_link`). The relay channel,
//!   `{"channel":"relay"}`, joins two nodes that do not listen through
//!   this one (`crate::broker`).
//! - **The caller's certificate.** The port asks a client certificate and
//!   takes any one, or none: what most channels need is the pairing
//!   token. A node calling in at a listening one, or asking it for a link
//!   (`crate::broker`), presents its own ([`dial_as`]); the listener reads
//!   its fingerprint ([`peer_fingerprint`]) so that a node acts under its
//!   own vault id only.

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use helios_inspect::reach::Reach;
use helios_vault::{Store, Vault};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    ClientConfig, ClientConnection, DigitallySignedStruct, DistinguishedName, ServerConfig,
    ServerConnection, SignatureScheme, StreamOwned,
};
use serde_json::{Value, json};
use sha2::Digest;

use crate::link::{self, Channel, LinkError, Opened, Peer, States, Transport};
use crate::{bus_link, objects};

/// The certificate document's format.
pub const FORMAT: u64 = 1;
/// The longest channel line taken.
const MAX_CHANNEL_LINE: usize = 256;
/// How often the accept loop looks for a stop.
const ACCEPT_POLL: Duration = Duration::from_millis(50);

/// This node's certificate.
#[derive(Clone, Debug)]
pub struct NodeCertificate {
    pub der: Vec<u8>,
    /// The private key, PKCS #8 DER.
    pub key: Vec<u8>,
    /// [`fingerprint`] of `der`.
    pub fingerprint: String,
}

/// The SHA-256 of a certificate's DER bytes, as lowercase hex.
pub fn fingerprint(der: &[u8]) -> String {
    hex(&sha2::Sha256::digest(der))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Mints a self-signed certificate document (ECDSA P-256).
///
/// # Errors
/// The key or the certificate could not be made.
pub fn mint() -> Result<Value, String> {
    let key = rcgen::KeyPair::generate().map_err(|e| format!("a TLS key: {e}"))?;
    let mut params = rcgen::CertificateParams::new(vec!["helios-node".to_string()])
        .map_err(|e| format!("a TLS certificate: {e}"))?;
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "Helios node");
    let cert = params
        .self_signed(&key)
        .map_err(|e| format!("a TLS certificate: {e}"))?;
    let der = cert.der().to_vec();
    Ok(json!({
        "format": FORMAT,
        "certificate": hex(&der),
        "key": hex(&key.serialize_der()),
        "fingerprint": fingerprint(&der),
    }))
}

/// This vault's certificate, minted the first time.
///
/// # Errors
/// The vault refused, or the document kept is not a certificate.
pub fn certificate<S: Store>(vault: &Vault<S>) -> Result<NodeCertificate, String> {
    let mut minted = None;
    let doc = vault.node_certificate(|| match mint() {
        Ok(doc) => doc,
        Err(e) => {
            minted = Some(e);
            Value::Null
        }
    })?;
    if let Some(e) = minted {
        let _ = vault.set_node_certificate(None);
        return Err(e);
    }
    let field = |key: &str| doc[key].as_str().and_then(unhex);
    let (Some(der), Some(key)) = (field("certificate"), field("key")) else {
        return Err("the vault's TLS certificate document is damaged".into());
    };
    Ok(NodeCertificate {
        fingerprint: fingerprint(&der),
        der,
        key,
    })
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Accepts the certificate pinned, or, with no pin (pairing), any one;
/// remembers the one presented either way.
#[derive(Debug)]
struct Pinned {
    pin: Option<String>,
    seen: Arc<Mutex<Option<String>>>,
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let presented = fingerprint(end_entity);
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(presented.clone());
        match &self.pin {
            Some(pin) if *pin != presented => Err(rustls::Error::General(format!(
                "the certificate changed: pinned {pin}, presented {presented}"
            ))),
            _ => Ok(ServerCertVerified::assertion()),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// Takes any client certificate, or none: the port reads the one
/// presented ([`peer_fingerprint`]) where it matters. The handshake's
/// signature is still checked against the presented certificate's key,
/// so a certificate cannot be presented without its private key.
#[derive(Debug)]
struct AnyClient {
    algorithms: WebPkiSupportedAlgorithms,
}

impl ClientCertVerifier for AnyClient {
    fn client_auth_mandatory(&self) -> bool {
        false
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// The fingerprint of the certificate the client of `conn` presented,
/// once the handshake is done: `None` when it presented none.
pub(crate) fn peer_fingerprint(conn: &ServerConnection) -> Option<String> {
    conn.peer_certificates()
        .and_then(|certs| certs.first())
        .map(|cert| fingerprint(cert))
}

/// The `tls` driver: the client side.
#[derive(Default)]
pub struct TlsClient {
    states: States,
}

impl TlsClient {
    fn connect(peer: &Peer<'_>, channel: Channel) -> Result<Opened, LinkError> {
        let line = json!({ "channel": channel.name() });
        dial_as(
            peer.reach,
            peer.pin,
            &line,
            link::CONTROL_TIMEOUT,
            channel,
            peer.client,
        )
    }
}

/// The TLS client handshake over `sock`, the certificate pinned to `pin`
/// (any one with no pin, while pairing), presenting `client` when given:
/// the stream, and the fingerprint presented. `what` names the remote in
/// the reasons.
fn client_handshake<T: Read + Write>(
    sock: T,
    host: &str,
    pin: Option<&str>,
    what: &str,
    client: Option<&NodeCertificate>,
) -> Result<(StreamOwned<ClientConnection, T>, Option<String>), LinkError> {
    let provider = provider();
    let seen = Arc::new(Mutex::new(None));
    let verifier = Pinned {
        pin: pin.map(str::to_string),
        seen: seen.clone(),
        algorithms: provider.signature_verification_algorithms,
    };
    let builder = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| LinkError::down(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier));
    let config = match client {
        Some(cert) => builder
            .with_client_auth_cert(
                vec![CertificateDer::from(cert.der.clone())],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert.key.clone())),
            )
            .map_err(|e| LinkError::down(format!("this node's certificate: {e}")))?,
        None => builder.with_no_client_auth(),
    };
    let name = ServerName::try_from(host.to_string())
        .map_err(|e| LinkError::down(format!("{host}: {e}")))?;
    let conn = ClientConnection::new(Arc::new(config), name)
        .map_err(|e| LinkError::down(e.to_string()))?;
    let mut stream = StreamOwned::new(conn, sock);
    while stream.conn.is_handshaking() {
        if let Err(e) = stream.conn.complete_io(&mut stream.sock) {
            let presented = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
            return Err(match (pin, presented) {
                (Some(pin), Some(presented)) if pin != presented => LinkError::refused(format!(
                    "the certificate changed: pinned {pin}, presented {presented}"
                )),
                _ => LinkError::down(format!("{what}: TLS: {e}")),
            });
        }
    }
    let presented = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
    Ok((stream, presented))
}

/// Dials `reach` (`tls://HOST:PORT`) within `connect` per address, its
/// certificate pinned to `pin`, and sends `line` (the channel line):
/// the stream, its timeouts those of `channel`.
///
/// # Errors
/// Not a TLS reach, not reached, or another certificate than the one
/// pinned (`refused`).
pub(crate) fn dial(
    reach: &Reach,
    pin: Option<&str>,
    line: &Value,
    connect: Duration,
    channel: Channel,
) -> Result<Opened, LinkError> {
    dial_as(reach, pin, line, connect, channel, None)
}

/// [`dial`], presenting `client` (this node's certificate) when given,
/// so the remote knows which node dials.
///
/// # Errors
/// As [`dial`].
pub(crate) fn dial_as(
    reach: &Reach,
    pin: Option<&str>,
    line: &Value,
    connect: Duration,
    channel: Channel,
    client: Option<&NodeCertificate>,
) -> Result<Opened, LinkError> {
    let Reach::Tls { host, port } = reach else {
        return Err(LinkError::down(format!("{reach} is not over TLS")));
    };
    let timeout = channel.timeout();
    let addrs: Vec<SocketAddr> = (host.as_str(), *port)
        .to_socket_addrs()
        .map_err(|e| LinkError::down(format!("{host}: {e}")))?
        .collect();
    let mut last = None;
    let mut tcp = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, connect) {
            Ok(s) => {
                tcp = Some(s);
                break;
            }
            Err(e) => last = Some(e),
        }
    }
    let tcp = tcp.ok_or_else(|| {
        LinkError::down(format!(
            "{reach}: {}",
            last.map_or_else(|| "no address".into(), |e| e.to_string())
        ))
    })?;
    let io_down = |e: io::Error| LinkError::down(format!("{reach}: {e}"));
    tcp.set_read_timeout(Some(timeout)).map_err(io_down)?;
    tcp.set_write_timeout(Some(timeout)).map_err(io_down)?;
    let _ = tcp.set_nodelay(true);
    let (mut stream, presented) = client_handshake(tcp, host, pin, &reach.to_string(), client)?;
    let mut line = serde_json::to_vec(line).map_err(|e| LinkError::down(e.to_string()))?;
    line.push(b'\n');
    stream
        .write_all(&line)
        .and_then(|()| stream.flush())
        .map_err(io_down)?;
    stream
        .sock
        .set_read_timeout(Some(channel.read_timeout()))
        .map_err(io_down)?;
    Ok(Opened {
        stream: Box::new(stream),
        fingerprint: presented,
    })
}

/// A TLS client inside `stream` (a relayed stream: the listener between
/// sees only ciphertext), the remote's certificate pinned to `pin`.
///
/// # Errors
/// The handshake failed, or another certificate was presented
/// (`refused`).
pub(crate) fn client_over(
    stream: Box<dyn link::Duplex>,
    pin: &str,
    what: &str,
    client: Option<&NodeCertificate>,
) -> Result<Box<dyn link::Duplex>, LinkError> {
    let (stream, _) = client_handshake(stream, "helios-node", Some(pin), what, client)?;
    Ok(Box::new(stream))
}

/// This vault's TLS server configuration, its certificate minted the
/// first time.
///
/// # Errors
/// The certificate cannot be had, or is refused by TLS.
pub(crate) fn server_config<S: Store>(vault: &Vault<S>) -> io::Result<Arc<ServerConfig>> {
    let cert = certificate(vault).map_err(io::Error::other)?;
    let provider = provider();
    let clients = AnyClient {
        algorithms: provider.signature_verification_algorithms,
    };
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .with_client_cert_verifier(Arc::new(clients))
        .with_single_cert(
            vec![CertificateDer::from(cert.der)],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert.key)),
        )
        .map_err(io::Error::other)?;
    Ok(Arc::new(config))
}

/// A TLS server inside `stream`, with `config`: the handshake runs on
/// the first read.
///
/// # Errors
/// TLS refused the configuration.
pub(crate) fn server_over<T: Read + Write>(
    stream: T,
    config: Arc<ServerConfig>,
) -> io::Result<StreamOwned<ServerConnection, T>> {
    let conn = ServerConnection::new(config).map_err(io::Error::other)?;
    Ok(StreamOwned::new(conn, stream))
}

/// Reads a channel line, a byte at a time so nothing past it is taken:
/// `None` when the stream ends first or the line is too long.
pub(crate) fn read_channel_line(stream: &mut impl Read) -> Option<Value> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(1) if byte[0] == b'\n' => break,
            Ok(1) if line.len() < MAX_CHANNEL_LINE => line.push(byte[0]),
            Ok(_) | Err(_) => return None,
        }
    }
    serde_json::from_slice(&line).ok()
}

/// Why a served link gave no channel line.
enum NoLine {
    /// The dialer closed it (before or in the handshake): a port check, a
    /// pin refused, a dialer that gave up.
    Closed(String),
    /// It stayed silent past the time limit, or sent something else.
    Bad(String),
}

/// [`read_channel_line`] on a served link, saying why there is none.
fn channel_line(stream: &mut Served) -> Result<Value, NoLine> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(1) if byte[0] == b'\n' => break,
            Ok(1) if line.len() < MAX_CHANNEL_LINE => line.push(byte[0]),
            Ok(1) => return Err(NoLine::Bad("a channel line too long".into())),
            Ok(_) if line.is_empty() => {
                return Err(NoLine::Closed(if stream.conn.is_handshaking() {
                    "closed in the handshake".into()
                } else {
                    "closed with nothing sent".into()
                }));
            }
            Ok(_) => return Err(NoLine::Bad("closed in the middle of its line".into())),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Err(NoLine::Bad(format!(
                    "nothing within {} s",
                    objects::IDLE.as_secs()
                )));
            }
            Err(e) if stream.conn.is_handshaking() || line.is_empty() => {
                return Err(NoLine::Closed(format!("TLS: {e}")));
            }
            Err(e) => return Err(NoLine::Bad(e.to_string())),
        }
    }
    serde_json::from_slice(&line).map_err(|e| NoLine::Bad(format!("not a channel line: {e}")))
}

/// The TLS stream a node serves, as its port accepted it.
pub(crate) type Served = StreamOwned<ServerConnection, TcpStream>;

impl Transport for TlsClient {
    fn scheme(&self) -> &'static str {
        "tls"
    }

    fn open(&self, peer: &Peer<'_>, channel: Channel) -> Result<Opened, LinkError> {
        self.states.record(peer.id, Self::connect(peer, channel))
    }

    fn state(&self, id: &str) -> link::LinkState {
        self.states.get(id)
    }

    fn close(&self, id: &str) {
        self.states.forget(id);
    }
}

/// `tls://HOST:PORT`, as `--listen` takes it: the address served.
///
/// # Errors
/// Not that form.
pub fn parse_listen(text: &str) -> Result<SocketAddr, String> {
    text.strip_prefix("tls://")
        .and_then(|rest| rest.parse().ok())
        .ok_or_else(|| format!("`{text}` is not tls://ADDRESS:PORT (tls://0.0.0.0:7443)"))
}

/// The TLS port being served; stopped when dropped.
pub struct Server {
    addr: SocketAddr,
    fingerprint: String,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    /// The address bound (the port picked, for port 0).
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The certificate's fingerprint.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Serves `vault`'s control channel and `objects` on `listen` under TLS,
/// with the vault's certificate ([`certificate`]), one thread per
/// connection.
///
/// # Errors
/// The certificate cannot be had, or the port bound.
pub fn serve<S: Store + Send + 'static>(
    vault: Arc<Vault<S>>,
    objects: objects::Service<S>,
    listen: SocketAddr,
) -> io::Result<Server> {
    serve_with(vault, objects, None, listen)
}

/// [`serve`], with the bus channel too when `bus` is given
/// (`crate::bus_link`): a linked node's crossable facts, both ways.
///
/// # Errors
/// The certificate cannot be had, or the port bound.
pub fn serve_with<S: Store + Send + 'static>(
    vault: Arc<Vault<S>>,
    objects: objects::Service<S>,
    bus: Option<bus_link::Service<S>>,
    listen: SocketAddr,
) -> io::Result<Server> {
    let cert = certificate(&vault).map_err(io::Error::other)?;
    let config = server_config(&vault)?;
    let listener = TcpListener::bind(listen)?;
    listener.set_nonblocking(true)?;
    let addr = listener.local_addr()?;
    let stop = Arc::new(AtomicBool::new(false));
    let thread = {
        let stop = stop.clone();
        std::thread::Builder::new()
            .name("helios-tls".into())
            .spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((tcp, _)) => {
                            let (vault, objects, bus, config) =
                                (vault.clone(), objects.clone(), bus.clone(), config.clone());
                            let _ = std::thread::Builder::new()
                                .name("helios-tls-link".into())
                                .spawn(move || {
                                    connection(&vault, &objects, bus.as_ref(), config, tcp);
                                });
                        }
                        Err(_) => std::thread::sleep(ACCEPT_POLL),
                    }
                }
            })?
    };
    Ok(Server {
        addr,
        fingerprint: cert.fingerprint,
        stop,
        thread: Some(thread),
    })
}

fn connection<S: Store + Send + 'static>(
    vault: &Vault<S>,
    objects: &objects::Service<S>,
    bus: Option<&bus_link::Service<S>>,
    config: Arc<ServerConfig>,
    tcp: TcpStream,
) {
    if tcp.set_nonblocking(false).is_err()
        || tcp.set_read_timeout(Some(objects::IDLE)).is_err()
        || tcp.set_write_timeout(Some(objects::IDLE)).is_err()
    {
        return;
    }
    let Ok(conn) = ServerConnection::new(config) else {
        return;
    };
    let peer = tcp.peer_addr().ok();
    let mut stream = StreamOwned::new(conn, tcp);
    let opened = std::time::Instant::now();
    let channel = match channel_line(&mut stream) {
        Ok(channel) => channel,
        Err(NoLine::Closed(why)) => {
            // A port check, or a dialer that refused this node's
            // certificate (its pin did not match) or gave up: nothing to
            // answer, nothing wrong here.
            log::debug!(
                target: "helios::node",
                "a TLS link from {} closed before its channel line: {why}",
                peer.map_or_else(|| "?".into(), |p| p.to_string())
            );
            return;
        }
        Err(NoLine::Bad(why)) => {
            log::info!(
                target: "helios::node",
                "a TLS link from {} sent no channel line after {} s: {why}",
                peer.map_or_else(|| "?".into(), |p| p.to_string()),
                opened.elapsed().as_secs()
            );
            return;
        }
    };
    // A known node calling from a new address: kept as a hint to reach
    // it by (`nodes::heard_from`), matched by its key, never its address.
    if let (Some(ip), Some(caller)) = (peer.map(|p| p.ip()), peer_fingerprint(&stream.conn)) {
        crate::nodes::heard_from(vault, &caller, ip);
    }
    match channel["channel"].as_str() {
        Some("control") => {
            let caller = peer_fingerprint(&stream.conn);
            link::answer_control_as(vault, &mut stream, peer, caller.as_deref());
        }
        Some("relay") => {
            // The relay owns the stream until both ends are done.
            crate::broker::relay_channel(vault, stream, &channel);
            return;
        }
        Some("objects") => {
            let caller = peer_fingerprint(&stream.conn);
            objects.answer_as(&mut stream, caller.as_deref());
        }
        Some("bus") => match bus {
            Some(bus) => {
                if stream
                    .sock
                    .set_read_timeout(Some(Channel::Bus.read_timeout()))
                    .is_ok()
                {
                    // The pump owns the stream until the link ends.
                    let caller = peer_fingerprint(&stream.conn);
                    bus.answer_as(Box::new(stream), caller.as_deref());
                }
                return;
            }
            None => log::info!(target: "helios::node", "a TLS link asked the bus, not served here"),
        },
        other => {
            log::info!(target: "helios::node", "a TLS link asked no known channel: {other:?}");
        }
    }
    stream.conn.send_close_notify();
    let _ = stream.flush();
}
