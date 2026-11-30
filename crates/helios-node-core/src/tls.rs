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
//!   the node's bus (`crate::bus_link`).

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
use rustls::{
    ClientConfig, ClientConnection, DigitallySignedStruct, ServerConfig, ServerConnection,
    SignatureScheme, StreamOwned,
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

/// The `tls` driver: the client side.
#[derive(Default)]
pub struct TlsClient {
    states: States,
}

impl TlsClient {
    fn connect(peer: &Peer<'_>, channel: Channel) -> Result<Opened, LinkError> {
        let Reach::Tls { host, port } = peer.reach else {
            return Err(LinkError::down(format!("{} is not over TLS", peer.reach)));
        };
        let timeout = channel.timeout();
        let addrs: Vec<SocketAddr> = (host.as_str(), *port)
            .to_socket_addrs()
            .map_err(|e| LinkError::down(format!("{host}: {e}")))?
            .collect();
        let mut last = None;
        let mut tcp = None;
        for addr in addrs {
            match TcpStream::connect_timeout(&addr, link::CONTROL_TIMEOUT) {
                Ok(s) => {
                    tcp = Some(s);
                    break;
                }
                Err(e) => last = Some(e),
            }
        }
        let tcp = tcp.ok_or_else(|| {
            LinkError::down(format!(
                "{}: {}",
                peer.reach,
                last.map_or_else(|| "no address".into(), |e| e.to_string())
            ))
        })?;
        let io_down = |e: io::Error| LinkError::down(format!("{}: {e}", peer.reach));
        tcp.set_read_timeout(Some(timeout)).map_err(io_down)?;
        tcp.set_write_timeout(Some(timeout)).map_err(io_down)?;
        let _ = tcp.set_nodelay(true);
        let provider = provider();
        let seen = Arc::new(Mutex::new(None));
        let verifier = Pinned {
            pin: peer.pin.map(str::to_string),
            seen: seen.clone(),
            algorithms: provider.signature_verification_algorithms,
        };
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| LinkError::down(e.to_string()))?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(verifier))
            .with_no_client_auth();
        let name = ServerName::try_from(host.clone())
            .map_err(|e| LinkError::down(format!("{host}: {e}")))?;
        let conn = ClientConnection::new(Arc::new(config), name)
            .map_err(|e| LinkError::down(e.to_string()))?;
        let mut stream = StreamOwned::new(conn, tcp);
        while stream.conn.is_handshaking() {
            if let Err(e) = stream.conn.complete_io(&mut stream.sock) {
                let presented = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
                return Err(match (peer.pin, presented) {
                    (Some(pin), Some(presented)) if pin != presented => LinkError::refused(
                        format!("the certificate changed: pinned {pin}, presented {presented}"),
                    ),
                    _ => LinkError::down(format!("{}: TLS: {e}", peer.reach)),
                });
            }
        }
        let presented = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let mut line = serde_json::to_vec(&json!({ "channel": channel.name() }))
            .map_err(|e| LinkError::down(e.to_string()))?;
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
}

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
    let config = ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(cert.der.clone())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert.key.clone())),
        )
        .map_err(io::Error::other)?;
    let config = Arc::new(config);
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
    let mut stream = StreamOwned::new(conn, tcp);
    // The channel line, read a byte at a time so nothing past it is taken.
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(1) if byte[0] == b'\n' => break,
            Ok(1) if line.len() < MAX_CHANNEL_LINE => line.push(byte[0]),
            Ok(_) | Err(_) => {
                log::info!(target: "helios::node", "a TLS link sent no channel line");
                return;
            }
        }
    }
    let channel = serde_json::from_slice::<Value>(&line).unwrap_or_default();
    match channel["channel"].as_str() {
        Some("control") => link::answer_control(vault, &mut stream),
        Some("objects") => objects.answer(&mut stream),
        Some("bus") => match bus {
            Some(bus) => {
                if stream
                    .sock
                    .set_read_timeout(Some(Channel::Bus.read_timeout()))
                    .is_ok()
                {
                    // The pump owns the stream until the link ends.
                    bus.answer(Box::new(stream));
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
