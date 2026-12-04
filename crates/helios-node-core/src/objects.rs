//! Object transfer between nodes (`docs/design/sync.md`, section 4;
//! `docs/design/network-backup.md`, slice B2): the bytes of photos, which
//! the bus and the JSON-RPC control messages never carry.
//!
//! A node serves its objects on a socket of its own, beside its command
//! socket: [`socket_of`] (`<command socket>.objects`), and on the objects
//! channel of its TLS port (`crate::tls`). Another node reaches it through
//! the transport driver of its reach (`crate::link`): here, through an
//! SSH tunnel, or over TLS.
//!
//! **The frame.** One request per connection: a JSON header line, then,
//! for a put, the bytes it announced (`size - offset` of them). The
//! answer is a JSON line, followed for a get by the bytes it announced
//! (`length`). Every header carries `token`, the serving node's pairing
//! token: only a node paired with it (`nodes.add`) holds it.
//!
//! - `objects.have` `{hashes, support?}` → `{held, partial}`: the hashes
//!   this node holds a present copy of, and for `support`, the bytes a
//!   cut put left in its part file, by hash (where a put resumes).
//! - `objects.put` `{hash, size, offset, support, path}` + bytes →
//!   first `{ready, offset}` (or a refusal, or `{already, location}`),
//!   then, once the bytes are in, `{verified, location}` or a refusal.
//! - `objects.get` `{hash, offset}` → `{size, offset, length}` + bytes.
//!   Besides the photos' copies, it serves the thumbnail objects this
//!   node publishes (`crate::shared`). With `{library_id, support, path}`
//!   instead of a hash, it serves a catalogue snapshot this node holds
//!   for that library (`Helios Backup/.catalogue/<library id>/…` on one
//!   of its supports), its hash in the answer: only to a paired node of
//!   the same library.
//! - `objects.catalogue` `{library_id}` → `{snapshots}`: the catalogue
//!   snapshots of that library on this node's supports plugged in
//!   (`crate::catalogue`), for a paired node of the same library.
//! - `objects.rendition` `{photo, rendition}` → `{size, offset, length,
//!   hash}` + bytes: a rendition of a photo whose original this node
//!   holds, made here at the source so the original does not move
//!   ([`RENDITIONS`]: the 1024 px thumbnail). It is rendered only when
//!   asked, from the file's embedded preview on the CPU, into this node's
//!   thumbnail cache ([`Options::thumbs`]), and read from there the next
//!   time: a node at rest renders nothing.
//! - `library.exchange` `{library_id, from, seen, changes}` →
//!   `{library_id, vault_id, seen, changes, more}`: the shared library's
//!   documents ([`crate::shared`]), both ways, in one line each.
//!
//! **Where a put lands.** `support` is one of this node's own storage
//! places (a storage folder of its config, or a storage disk), plugged
//! in, strongly identified and writable by Helios
//! (`helios_storage::strategy::may_write`); `path` is the copy's path
//! relative to its source root (the sender's library folder, or the
//! storage folder it lies in), which the copy mirrors inside the place:
//! `<storage folder>/<source folders>/<file name>`. Never under the
//! library folder nor a read-only declared folder; the place has room
//! for it. The bytes go to a hidden part file on the place
//! (`.helios-part/`, the same file system: the rename is atomic),
//! hashed with BLAKE3 as they come; the hash is checked once the part
//! is complete and read back, then the part is placed with no overwrite
//! (`import::place_numbered`: `name (2).ext` when the name holds other
//! content; a file there with the same content is the copy already). A
//! part whose hash differs is deleted. The copy is recorded in this
//! node's vault as a location and a verified copy; the node's own scan
//! then meets it as a file it knows, the same photo. A catalogue
//! snapshot (a path under `Helios Backup/.catalogue/`) is checked as a
//! database instead, kept by count and never recorded
//! (`crate::catalogue`). A sender from before storage places names
//! `Helios Backup/<path>`: taken as written.
//!
//! **Safety.** A put never overwrites, never writes outside its storage
//! place, and refuses a hash this node already holds ("already
//! have it", with where). A get serves only the files this node's vault
//! knows as present copies of that hash (originals or Helios copies).
//! Headers are capped ([`MAX_HEADER`]), objects too ([`MAX_OBJECT`]), and
//! every read or write on the socket times out ([`IDLE`]).

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use helios_storage::{Identity, VolumeId, Volumes, registry, strategy};
use helios_vault::{ImageId, Location, Presence, Store, Vault};
use serde_json::{Value, json};

/// Which hashes a node holds.
pub const HAVE: &str = "objects.have";
/// Sends an object's bytes to a node, from an offset.
pub const PUT: &str = "objects.put";
/// Reads an object's bytes from a node, from an offset.
pub const GET: &str = "objects.get";

/// Lists the catalogue snapshots a node holds for a library.
pub const CATALOGUE: &str = "objects.catalogue";

/// Renders a rendition of a photo this node holds, at the source, and
/// reads its bytes (the design note on photo access, section 4.2).
pub const RENDITION: &str = "objects.rendition";

/// The renditions [`RENDITION`] serves: the 1024 px thumbnail.
pub const RENDITIONS: &[&str] = &["thumb.1024"];

/// The node-to-node verbs of the object socket.
pub const IDS: &[&str] = &[HAVE, PUT, GET, CATALOGUE, RENDITION];

/// The longest header line taken.
pub const MAX_HEADER: u64 = 64 * 1024;
/// The most hashes one `objects.have` asks.
pub const MAX_HASHES: usize = 1024;
/// The largest object taken (a raw, a video).
pub const MAX_OBJECT: u64 = 1 << 40;
/// How long a read or a write on the socket may wait.
pub const IDLE: Duration = Duration::from_mins(1);
/// Room a put leaves free on its support.
pub const RESERVE: u64 = 64 << 20;
/// How often the accept loop looks for a stop.
#[cfg(unix)]
const ACCEPT_POLL: Duration = Duration::from_millis(50);
/// Why the object socket is refused where there are no Unix sockets.
pub const NO_UNIX_SOCKET: &str =
    "object transfer needs a Unix socket or the link transport on this platform";
/// The part files' folder, hidden at a storage place's root.
pub const PART_FOLDER: &str = ".helios-part";

/// The object socket beside the command socket `command`.
pub fn socket_of(command: &Path) -> PathBuf {
    let mut path = command.as_os_str().to_owned();
    path.push(".objects");
    PathBuf::from(path)
}

/// A refusal: a stable code and a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub code: String,
    pub message: String,
}

impl Refused {
    fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    fn answer(&self) -> Value {
        json!({ "ok": false, "code": self.code, "error": self.message })
    }
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl From<io::Error> for Refused {
    fn from(e: io::Error) -> Self {
        Refused::new("io", e.to_string())
    }
}

/// What the object server needs besides its vault.
pub struct Options {
    /// This machine's volumes, plugged in now: where a support is looked
    /// for.
    pub volumes: Arc<dyn Volumes>,
    /// Folders a put never writes under, besides the library folder: the
    /// read-only folders the node maps.
    pub map_dirs: Vec<PathBuf>,
    /// The catalogue snapshots a support keeps per node
    /// (`catalogue.snapshotsKeptPerSupport`): a snapshot received beyond
    /// them removes the oldest.
    pub catalogue_kept: usize,
    /// This node's thumbnail cache folder (the cache owner's,
    /// `crate::photo_access::cache::Caches::thumbs`), where
    /// [`RENDITION`] renders: none, and no rendition is served.
    pub thumbs: Option<PathBuf>,
}

/// The object socket being served; stopped and removed when dropped.
pub struct Server {
    path: PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Server {
    /// The socket served.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Serves `vault`'s objects on the Unix socket `path`, one thread per
/// connection.
///
/// # Errors
/// The socket cannot be bound; always where there are no Unix sockets
/// ([`NO_UNIX_SOCKET`]).
#[cfg(not(unix))]
pub fn serve<S: Store + Send + 'static>(
    vault: Arc<Vault<S>>,
    options: Options,
    path: &Path,
) -> io::Result<Server> {
    let _ = (vault, options, path);
    Err(io::Error::new(io::ErrorKind::Unsupported, NO_UNIX_SOCKET))
}

/// Serves `vault`'s objects on the Unix socket `path`, one thread per
/// connection.
///
/// # Errors
/// The socket cannot be bound.
#[cfg(unix)]
pub fn serve<S: Store + Send + 'static>(
    vault: Arc<Vault<S>>,
    options: Options,
    path: &Path,
) -> io::Result<Server> {
    serve_service(service(vault, options), path)
}

/// The object service of `vault`, for every transport serving it: one
/// set of puts in progress, whichever socket or port they came on.
pub fn service<S: Store>(vault: Arc<Vault<S>>, options: Options) -> Service<S> {
    Service(Arc::new(Shared {
        vault,
        options,
        busy: Mutex::new(HashSet::new()),
        thumbs: OnceLock::new(),
        rendering: Mutex::new(()),
    }))
}

/// A node's object service, shared by the transports serving it.
pub struct Service<S: Store>(Arc<Shared<S>>);

impl<S: Store> Clone for Service<S> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<S: Store> Service<S> {
    /// Answers one request on `stream`: for a transport that accepts its
    /// own connections.
    pub fn answer(&self, stream: impl Read + Write) {
        self.0.stream(stream, crate::members::Caller::Local);
    }

    /// [`Service::answer`], knowing the fingerprint of the certificate
    /// the caller presented over TLS: a member of the library learned
    /// through it presents its certificate in place of a pairing token,
    /// and a member's vault id is bound to its certificate
    /// (`crate::members::bind`).
    pub fn answer_as(&self, stream: impl Read + Write, caller: Option<&str>) {
        self.0.stream(stream, crate::members::Caller::Tls(caller));
    }
}

/// Serves `service` on the Unix socket `path`, one thread per connection.
///
/// # Errors
/// Always where there are no Unix sockets ([`NO_UNIX_SOCKET`]): the TLS
/// transport serves the objects there.
#[cfg(not(unix))]
pub fn serve_service<S: Store + Send + 'static>(
    service: Service<S>,
    path: &Path,
) -> io::Result<Server> {
    let _ = (service, path);
    Err(io::Error::new(io::ErrorKind::Unsupported, NO_UNIX_SOCKET))
}

/// Serves `service` on the Unix socket `path`, one thread per connection.
///
/// # Errors
/// The socket cannot be bound.
#[cfg(unix)]
pub fn serve_service<S: Store + Send + 'static>(
    service: Service<S>,
    path: &Path,
) -> io::Result<Server> {
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    listener.set_nonblocking(true)?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let shared = service.0;
    let thread = {
        let stop = stop.clone();
        std::thread::Builder::new()
            .name("helios-objects".into())
            .spawn(move || {
                // Polled, so a drop stops it even once the socket file is gone.
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            if stream.set_nonblocking(false).is_err() {
                                continue;
                            }
                            let shared = shared.clone();
                            let _ = std::thread::Builder::new()
                                .name("helios-object".into())
                                .spawn(move || shared.connection(stream));
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            std::thread::sleep(ACCEPT_POLL);
                        }
                        Err(_) => std::thread::sleep(ACCEPT_POLL),
                    }
                }
            })?
    };
    Ok(Server {
        path: path.to_path_buf(),
        stop,
        thread: Some(thread),
    })
}

/// The object transfers this process runs now: requests served here and
/// puts or gets it sends to another node.
static TRANSFERS: AtomicUsize = AtomicUsize::new(0);

/// How many object transfers run now in this process, served or sent: a
/// node with one is busy (`helios-node status --busy`).
pub fn transfers() -> usize {
    TRANSFERS.load(Ordering::SeqCst)
}

/// One object transfer counted in [`transfers`] while it lives.
pub(crate) struct Transfer(());

impl Transfer {
    pub(crate) fn begin() -> Self {
        TRANSFERS.fetch_add(1, Ordering::SeqCst);
        Self(())
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        TRANSFERS.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Shared<S: Store> {
    vault: Arc<Vault<S>>,
    options: Options,
    /// The hashes a put is receiving now: one put per hash at a time.
    busy: Mutex<HashSet<ImageId>>,
    /// The thumbnail cache renditions are rendered into, opened (and its
    /// folder listed) at the first one asked: a node at rest reads
    /// nothing of it.
    thumbs: OnceLock<Option<Arc<helios_thumbs::ThumbCache>>>,
    /// One rendition rendered at a time: a quiet node's CPU, and two asks
    /// of the same photo render it once.
    rendering: Mutex<()>,
}

/// Reads one header line, at most [`MAX_HEADER`] bytes.
fn read_header(reader: &mut impl BufRead) -> Result<Value, Refused> {
    let mut line = Vec::new();
    reader.take(MAX_HEADER + 1).read_until(b'\n', &mut line)?;
    if line.len() as u64 > MAX_HEADER {
        return Err(Refused::new("header", "the header line is too long"));
    }
    if line.is_empty() {
        return Err(Refused::new(
            "header",
            "the connection ended before a header",
        ));
    }
    serde_json::from_slice(&line).map_err(|e| Refused::new("header", format!("not JSON: {e}")))
}

fn write_line(to: &mut impl Write, value: &Value) -> io::Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    to.write_all(&line)?;
    to.flush()
}

fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn hash_of(header: &Value) -> Result<ImageId, Refused> {
    ImageId::from_hex(header["hash"].as_str().unwrap_or_default())
        .map_err(|e| Refused::new("hash", format!("not a BLAKE3 hash: {e}")))
}

/// The part file of `id` on a storage place mounted at `mount`.
fn part_path(mount: &Path, id: &ImageId) -> PathBuf {
    mount.join(PART_FOLDER).join(format!("node-{}", id.hex()))
}

impl<S: Store> Shared<S> {
    #[cfg(unix)]
    fn connection(&self, stream: UnixStream) {
        let _ = stream.set_read_timeout(Some(IDLE));
        let _ = stream.set_write_timeout(Some(IDLE));
        self.stream(stream, crate::members::Caller::Local);
    }

    /// Answers one request on `stream`, whichever transport gave it,
    /// `caller` the certificate the caller presented (over TLS).
    fn stream<T: Read + Write>(&self, stream: T, caller: crate::members::Caller<'_>) {
        let _transfer = Transfer::begin();
        let mut io = BufReader::new(stream);
        let answer = match read_header(&mut io) {
            Ok(header) => self.request(&header, &mut io, caller),
            Err(refused) => Err(refused),
        };
        let writer = io.get_mut();
        match answer {
            Ok(Some(answer)) => {
                let _ = write_line(writer, &answer);
            }
            // Already answered (a get's bytes), or the connection was cut.
            Ok(None) => {}
            Err(refused) => {
                log::info!(target: "helios::node", "object request refused: {refused}");
                let _ = write_line(writer, &refused.answer());
            }
        }
    }

    fn request<T: Read + Write>(
        &self,
        header: &Value,
        io: &mut BufReader<T>,
        caller: crate::members::Caller<'_>,
    ) -> Result<Option<Value>, Refused> {
        let identity = crate::nodes::identity(&self.vault).map_err(|e| Refused::new("vault", e))?;
        let token = header["token"].as_str().unwrap_or_default();
        let paired = crate::nodes::same(identity["pairing"].as_str().unwrap_or_default(), token);
        // A member learned through the library: no token, its pinned
        // certificate instead (`crate::members`).
        // A member's vault id goes with its certificate: claiming another
        // one is refused, whatever the token.
        let member = crate::members::bind(
            &self.vault,
            caller,
            header["from"].as_str().unwrap_or_default(),
        )
        .map_err(|e| Refused::new("identity", e))?;
        if !(paired || (token.is_empty() && member.is_some())) {
            return Err(Refused::new(
                "unpaired",
                "this node is not paired with the token presented",
            ));
        }
        match header["op"].as_str().unwrap_or_default() {
            HAVE => self.have(header).map(Some),
            PUT => self.put(header, io),
            GET if header.get("path").is_some() => self.get_catalogue(header, io.get_mut()),
            GET => self.get(header, io.get_mut()),
            CATALOGUE => self.catalogue(header).map(Some),
            RENDITION => self.rendition(header, io.get_mut()),
            crate::shared::EXCHANGE => crate::shared::answer(&self.vault, header).map(Some),
            other => Err(Refused::new("op", format!("no object verb `{other}`"))),
        }
    }

    /// A present copy of `id` this node's vault knows, its file there.
    fn held(&self, id: &ImageId) -> Result<Option<Location>, Refused> {
        let locations = self
            .vault
            .locations(id)
            .map_err(|e| Refused::new("vault", e))?;
        let copy = locations
            .into_iter()
            .find(|l| l.present() && l.path.is_file());
        Ok(copy.or_else(|| {
            crate::shared::thumb_file(&self.vault, id).map(|path| Location::seen(path, 0, 0, 0))
        }))
    }

    fn have(&self, header: &Value) -> Result<Value, Refused> {
        let hashes = header["hashes"].as_array().cloned().unwrap_or_default();
        if hashes.len() > MAX_HASHES {
            return Err(Refused::new(
                "limit",
                format!("at most {MAX_HASHES} hashes at a time"),
            ));
        }
        let mount = match header["support"].as_str() {
            Some(support) => Some(self.support(support)?.1),
            None => None,
        };
        let mut held = Vec::new();
        let mut partial = serde_json::Map::new();
        for hash in hashes {
            let id = hash_of(&json!({ "hash": hash }))?;
            if self.held(&id)?.is_some() {
                held.push(json!(id.hex()));
            } else if let Some(mount) = &mount
                && let Ok(meta) = std::fs::metadata(part_path(mount, &id))
            {
                partial.insert(id.hex(), json!(meta.len()));
            }
        }
        Ok(json!({ "ok": true, "held": held, "partial": partial }))
    }

    /// This node's own support `support`, plugged in and writable: the
    /// volume and its mount.
    fn support(&self, support: &str) -> Result<(helios_storage::Volume, PathBuf), Refused> {
        let mounted = self.options.volumes.volumes();
        if !mounted.iter().any(|v| v.id.as_str() == support) {
            return Err(Refused::new(
                "support",
                format!("`{support}` is not a support of this node, or is not plugged in"),
            ));
        }
        let known =
            registry::merged(&self.vault, &mounted).map_err(|e| Refused::new("vault", e))?;
        let volume = known
            .into_iter()
            .find(|v| v.id.as_str() == support)
            .ok_or_else(|| {
                Refused::new(
                    "support",
                    format!("`{support}` is plugged in but not known to this node's vault"),
                )
            })?;
        strategy::may_store_on(&volume).map_err(|e| Refused::new("read-only", e))?;
        if volume.identified_by == Identity::Weak {
            return Err(Refused::new(
                "support",
                format!(
                    "{}: known only by its label and size, a copy there would not count",
                    volume.name
                ),
            ));
        }
        let mount = volume
            .mount
            .clone()
            .ok_or_else(|| Refused::new("support", format!("{}: not plugged in", volume.name)))?;
        Ok((volume, mount))
    }

    /// Where `path` (on the support mounted at `mount`) lands, checked.
    fn target(
        &self,
        volume: &helios_storage::Volume,
        mount: &Path,
        path: &str,
    ) -> Result<PathBuf, Refused> {
        let rel = Path::new(path);
        let normal = rel.components().all(|c| matches!(c, Component::Normal(_)));
        if rel.as_os_str().is_empty() || !normal || rel.file_name().is_none() {
            return Err(Refused::new(
                "path",
                format!("`{path}`: a copy's path is relative to its storage place, with a name"),
            ));
        }
        if rel
            .components()
            .any(|c| c.as_os_str() == std::ffi::OsStr::new(PART_FOLDER))
        {
            return Err(Refused::new(
                "path",
                format!("`{path}`: the part files' folder is not a copy's place"),
            ));
        }
        let target = mount.join(rel);
        strategy::may_write(volume, &target).map_err(|e| Refused::new("path", e))?;
        let library = helios_library::import::library_root(&self.vault)
            .map_err(|e| Refused::new("vault", e))?;
        if let Some(dir) = library
            .iter()
            .chain(&self.options.map_dirs)
            .find(|dir| target.starts_with(dir))
        {
            return Err(Refused::new(
                "map-dir",
                format!(
                    "`{path}` is under {}, a folder this node reads but never writes (not a storage folder)",
                    dir.display()
                ),
            ));
        }
        Ok(target)
    }

    fn put(
        &self,
        header: &Value,
        io: &mut BufReader<impl Read + Write>,
    ) -> Result<Option<Value>, Refused> {
        let id = hash_of(header)?;
        let size = header["size"]
            .as_u64()
            .ok_or_else(|| Refused::new("size", "a put names its size"))?;
        let offset = header["offset"].as_u64().unwrap_or(0);
        if size > MAX_OBJECT {
            return Err(Refused::new(
                "limit",
                format!("{size} bytes: objects are at most {MAX_OBJECT} bytes"),
            ));
        }
        if offset > size {
            return Err(Refused::new("offset", "the offset is past the size"));
        }
        let (volume, mount) = self.support(header["support"].as_str().unwrap_or_default())?;
        let target = self.target(&volume, &mount, header["path"].as_str().unwrap_or_default())?;
        let catalogue =
            crate::catalogue::is_catalogue(Path::new(header["path"].as_str().unwrap_or_default()));
        if !catalogue && let Some(location) = self.held(&id)? {
            return Ok(Some(json!({
                "ok": true,
                "already": true,
                "verified": true,
                "location": location_answer(&location),
            })));
        }
        if let Some(free) = volume.free
            && free.saturating_sub(RESERVE) < size - offset
        {
            return Err(Refused::new(
                "quota",
                format!(
                    "{}: no room for {} more bytes ({free} free, {RESERVE} kept free)",
                    volume.name,
                    size - offset
                ),
            ));
        }
        let _busy = Busy::take(&self.busy, id)?;
        let part = part_path(&mount, &id);
        let staging = part.parent().unwrap_or(&mount);
        strategy::may_write(&volume, &part).map_err(|e| Refused::new("path", e))?;
        std::fs::create_dir_all(staging)?;
        let had = std::fs::metadata(&part).map_or(0, |m| m.len());
        if offset > had {
            return Err(Refused::new(
                "offset",
                format!("the part holds {had} bytes, a put resumes at {had} at most"),
            ));
        }
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&part)?;
        file.set_len(offset)?;
        // The hash of what the part already holds, then of what comes.
        let mut hasher = blake3::Hasher::new();
        file.seek(SeekFrom::Start(0))?;
        io::copy(&mut (&mut file).take(offset), &mut hasher)?;
        file.seek(SeekFrom::Start(offset))?;
        write_line(
            io.get_mut(),
            &json!({ "ok": true, "ready": true, "offset": offset }),
        )?;
        let mut left = size - offset;
        let mut buffer = vec![0u8; 1 << 20];
        while left > 0 {
            let want = usize::try_from(left.min(buffer.len() as u64)).unwrap_or(buffer.len());
            let n = match io.read(&mut buffer[..want]) {
                Ok(0) | Err(_) => {
                    // Cut: keep what came, for a put that resumes.
                    file.sync_all()?;
                    return Ok(None);
                }
                Ok(n) => n,
            };
            hasher.update(&buffer[..n]);
            file.write_all(&buffer[..n])?;
            left -= n as u64;
        }
        file.sync_all()?;
        drop(file);
        let came = ImageId(helios_core::ContentHash(*hasher.finalize().as_bytes()));
        let back = helios_library::import::hash_file(&part).map_err(|e| Refused::new("io", e));
        if came != id || back.as_ref().ok() != Some(&id) {
            let _ = std::fs::remove_file(&part);
            return Err(Refused::new(
                "mismatch",
                format!(
                    "the bytes received hash to {}, not {}: the part was removed",
                    came.hex(),
                    id.hex()
                ),
            ));
        }
        let dir = target.parent().unwrap_or(&mount);
        let stem = target
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("image");
        let ext = target.extension().and_then(|e| e.to_str()).unwrap_or("");
        let (placed, _) = helios_library::import::place_numbered(&part, dir, stem, ext, &id)
            .map_err(|e| Refused::new("io", e))?;
        let rel = placed
            .strip_prefix(&mount)
            .map_err(|_| Refused::new("io", "the copy landed outside its support"))?
            .to_path_buf();
        if catalogue {
            // A catalogue snapshot is no photo: checked as a database,
            // kept by count, never recorded as a copy.
            crate::catalogue::received(&placed, self.options.catalogue_kept)
                .map_err(|e| Refused::new("mismatch", e))?;
            return Ok(Some(json!({
                "ok": true,
                "verified": true,
                "location": { "support": volume.id.as_str(), "path": rel },
            })));
        }
        let meta = std::fs::metadata(&placed)?;
        let modified = meta
            .modified()
            .ok()
            .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        let now = now_s();
        let location = Location {
            path: placed.clone(),
            size: meta.len(),
            modified,
            last_verified: now,
            volume: Some(volume.id.clone()),
            rel_path: Some(rel.clone()),
            presence: Presence::Present,
        };
        self.vault
            .know_image(&placed, id)
            .map_err(|e| Refused::new("vault", e))?;
        self.vault
            .update_locations(&[(id, placed, location.clone())])
            .map_err(|e| Refused::new("vault", e))?;
        strategy::record_verified(&self.vault, &id, &volume.id, &rel, now)
            .map_err(|e| Refused::new("vault", e))?;
        Ok(Some(json!({
            "ok": true,
            "verified": true,
            "location": location_answer(&location),
        })))
    }

    /// This node's library, which `header` must name: catalogue
    /// snapshots go only to nodes of the same library.
    fn same_library(&self, header: &Value) -> Result<String, Refused> {
        let own = crate::shared::library_id(&self.vault).map_err(|e| Refused::new("vault", e))?;
        let theirs = header["library_id"].as_str().unwrap_or_default();
        if own.is_empty() || theirs != own {
            return Err(Refused::new(
                "library",
                format!("this node holds library {own}, not library {theirs}: another library"),
            ));
        }
        Ok(own)
    }

    /// `objects.catalogue`: the snapshots of this library on the supports
    /// plugged in here.
    fn catalogue(&self, header: &Value) -> Result<Value, Refused> {
        let library = self.same_library(header)?;
        let volumes = self.options.volumes.volumes();
        let found = crate::catalogue::held(&volumes, &library);
        Ok(json!({ "ok": true, "snapshots": found }))
    }

    /// `objects.get` of a catalogue snapshot by its place: a file under
    /// this library's `Helios Backup/.catalogue/<library id>/` on a
    /// support plugged in, never elsewhere.
    fn get_catalogue(
        &self,
        header: &Value,
        writer: &mut impl Write,
    ) -> Result<Option<Value>, Refused> {
        let library = self.same_library(header)?;
        let rel = Path::new(header["path"].as_str().unwrap_or_default());
        if !crate::catalogue::is_snapshot_of(rel, &library) {
            return Err(Refused::new(
                "path",
                format!("{} is no catalogue snapshot of this library", rel.display()),
            ));
        }
        let support = header["support"].as_str().unwrap_or_default();
        let mount = self
            .options
            .volumes
            .volumes()
            .into_iter()
            .find(|v| v.id.as_str() == support)
            .and_then(|v| v.mount)
            .ok_or_else(|| Refused::new("support", format!("no support `{support}` plugged in")))?;
        let path = mount.join(rel);
        let hash =
            helios_library::import::hash_file(&path).map_err(|e| Refused::new("unknown", e))?;
        let offset = header["offset"].as_u64().unwrap_or(0);
        let mut file = File::open(&path)?;
        let size = file.metadata()?.len();
        if offset > size {
            return Err(Refused::new("offset", "the offset is past the size"));
        }
        file.seek(SeekFrom::Start(offset))?;
        let length = size - offset;
        write_line(
            writer,
            &json!({ "ok": true, "size": size, "offset": offset, "length": length,
                     "hash": hash.hex() }),
        )?;
        io::copy(&mut file.take(length), writer)?;
        writer.flush()?;
        Ok(None)
    }

    /// The thumbnail cache renditions go to, opened once.
    fn rendition_cache(&self) -> Option<Arc<helios_thumbs::ThumbCache>> {
        self.thumbs
            .get_or_init(|| {
                let dir = self.options.thumbs.as_ref()?;
                helios_thumbs::ThumbCache::open(dir, helios_thumbs::DEFAULT_LIMIT)
                    .map_err(|e| log::warn!(target: "helios::node", "renditions: {e}"))
                    .ok()
                    .map(Arc::new)
            })
            .clone()
    }

    /// The 1024 px thumbnail of the photo `id`, from its original held
    /// here: the cache's entry, rendered into it first when missing.
    #[expect(
        clippy::disallowed_methods,
        reason = "photo access: kept out of the layer on purpose: the holder renders the large thumbnail of its own copy, the node-link driver's other end"
    )]
    fn render_large(&self, id: &ImageId) -> Result<PathBuf, Refused> {
        let cache = self
            .rendition_cache()
            .ok_or_else(|| Refused::new("rendition", "this node keeps no thumbnail cache"))?;
        let hex = id.hex();
        let key = helios_thumbs::key_of(&hex);
        let file = cache.dir().join(cache.file_of(&key, helios_thumbs::LARGE));
        let _one = self
            .rendering
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if file.is_file() {
            return Ok(file);
        }
        let locations = self
            .vault
            .locations(id)
            .map_err(|e| Refused::new("vault", e))?;
        let original = locations
            .into_iter()
            .find(|l| !l.is_remote() && l.present() && l.path.is_file())
            .ok_or_else(|| {
                Refused::new(
                    "unknown",
                    format!("this node holds no original of {hex} at hand"),
                )
            })?;
        let thumb = match helios_thumbs::read::read(&original.path, helios_thumbs::LARGE) {
            Ok(Some(thumb)) => thumb,
            Ok(None) => {
                return Err(Refused::new(
                    "no-preview",
                    format!("{hex}: nothing readable as a picture"),
                ));
            }
            Err(e) => return Err(Refused::new("unreadable", format!("{hex}: {e}"))),
        };
        cache
            .put(&key, helios_thumbs::LARGE, &thumb)
            .map_err(|e| Refused::new("io", e))?;
        log::info!(target: "helios::node", "rendition thumb.1024 of {hex} rendered for a node");
        Ok(file)
    }

    /// `objects.rendition`: a rendition of a photo held here, made at the
    /// source, its bytes and their hash.
    fn rendition(&self, header: &Value, writer: &mut impl Write) -> Result<Option<Value>, Refused> {
        let id = ImageId::from_hex(header["photo"].as_str().unwrap_or_default())
            .map_err(|e| Refused::new("photo", format!("not a photo id: {e}")))?;
        let want = header["rendition"].as_str().unwrap_or_default();
        if !RENDITIONS.contains(&want) {
            return Err(Refused::new(
                "rendition",
                format!("`{want}` is not served at the source (only {RENDITIONS:?})"),
            ));
        }
        let path = self.render_large(&id)?;
        let bytes = std::fs::read(&path)?;
        let hash = ImageId(helios_core::ContentHash::of(&bytes));
        let size = bytes.len() as u64;
        write_line(
            writer,
            &json!({ "ok": true, "size": size, "offset": 0, "length": size,
                     "hash": hash.hex() }),
        )?;
        writer.write_all(&bytes)?;
        writer.flush()?;
        Ok(None)
    }

    fn get(&self, header: &Value, writer: &mut impl Write) -> Result<Option<Value>, Refused> {
        let id = hash_of(header)?;
        let offset = header["offset"].as_u64().unwrap_or(0);
        let location = self.held(&id)?.ok_or_else(|| {
            Refused::new(
                "unknown",
                format!("this node knows no copy of {}", id.hex()),
            )
        })?;
        let mut file = File::open(&location.path)?;
        let size = file.metadata()?.len();
        if offset > size {
            return Err(Refused::new("offset", "the offset is past the size"));
        }
        file.seek(SeekFrom::Start(offset))?;
        let length = size - offset;
        write_line(
            writer,
            &json!({ "ok": true, "size": size, "offset": offset, "length": length }),
        )?;
        io::copy(&mut file.take(length), writer)?;
        writer.flush()?;
        Ok(None)
    }
}

/// A hash being received, freed when dropped.
struct Busy<'a> {
    set: &'a Mutex<HashSet<ImageId>>,
    id: ImageId,
}

impl<'a> Busy<'a> {
    fn take(set: &'a Mutex<HashSet<ImageId>>, id: ImageId) -> Result<Self, Refused> {
        if !set
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id)
        {
            return Err(Refused::new(
                "busy",
                format!("{} is being received already", id.hex()),
            ));
        }
        Ok(Self { set, id })
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.set
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}

fn location_answer(location: &Location) -> Value {
    json!({
        "support": location.volume.as_ref().map(VolumeId::as_str),
        "path": location.rel_path,
    })
}

// The client side: one request per stream.

pub use crate::link::Duplex;

/// How a stream to a node's object service is opened: the transport's
/// part (`crate::link`'s drivers: a Unix socket here, forwarded by SSH,
/// or TLS). The object frame knows nothing else of the transport.
pub trait Link {
    /// A new stream, its timeouts set.
    ///
    /// # Errors
    /// The node cannot be reached (code `offline`).
    fn open(&self) -> Result<Box<dyn Duplex>, Refused>;
}

/// The object service on a Unix socket: a node's own, or the end of an
/// SSH tunnel forwarding it.
pub struct UnixLink(pub PathBuf);

impl Link for UnixLink {
    #[cfg(not(unix))]
    fn open(&self) -> Result<Box<dyn Duplex>, Refused> {
        Err(Refused::new("unsupported", NO_UNIX_SOCKET))
    }

    #[cfg(unix)]
    fn open(&self) -> Result<Box<dyn Duplex>, Refused> {
        let stream = UnixStream::connect(&self.0)
            .map_err(|e| Refused::new("offline", format!("{}: {e}", self.0.display())))?;
        stream.set_read_timeout(Some(IDLE))?;
        stream.set_write_timeout(Some(IDLE))?;
        Ok(Box::new(stream))
    }
}

fn connect(link: &dyn Link) -> Result<BufReader<Box<dyn Duplex>>, Refused> {
    Ok(BufReader::new(link.open()?))
}

/// Sends a request's header line: a link the node's end closed (a broken
/// pipe, a reset) is `offline`, as a missing answer is, whichever of the
/// write or the read sees the cut first.
fn send(io: &mut BufReader<Box<dyn Duplex>>, header: &Value) -> Result<(), Refused> {
    write_line(io.get_mut(), header).map_err(|e| Refused::new("offline", format!("no answer: {e}")))
}

/// An answer line, a refusal turned into an error.
fn answer(reader: &mut impl BufRead) -> Result<Value, Refused> {
    let value = read_header(reader)
        .map_err(|e| Refused::new("offline", format!("no answer: {}", e.message)))?;
    if value["ok"] == json!(true) {
        Ok(value)
    } else {
        Err(Refused::new(
            value["code"].as_str().unwrap_or("refused"),
            value["error"].as_str().unwrap_or("refused"),
        ))
    }
}

/// `objects.have` over `link`.
///
/// # Errors
/// The node cannot be reached, or refused.
pub fn have(
    link: &dyn Link,
    token: &str,
    hashes: &[ImageId],
    support: Option<&str>,
) -> Result<Value, Refused> {
    let mut io = connect(link)?;
    let hashes: Vec<String> = hashes.iter().map(ImageId::hex).collect();
    let mut header = json!({ "op": HAVE, "token": token, "hashes": hashes });
    if let Some(support) = support {
        header["support"] = json!(support);
    }
    send(&mut io, &header)?;
    answer(&mut io)
}

/// A `library.exchange` over `link`: its `header` (op, token and body
/// in one line), the node's answer.
///
/// # Errors
/// The node cannot be reached, or refused (code `library` for another
/// library).
pub fn exchange(link: &dyn Link, header: &Value) -> Result<Value, Refused> {
    let mut io = connect(link)?;
    send(&mut io, header)?;
    answer(&mut io)
}

/// What a put asks.
pub struct Put<'a> {
    pub token: &'a str,
    pub hash: ImageId,
    pub support: &'a str,
    pub path: &'a str,
    /// Where the bytes start: what the node's part already holds.
    pub offset: u64,
}

/// `objects.put` of `file` over `link`: the node's last answer
/// (`verified` or `already`, and `location`).
///
/// # Errors
/// The node cannot be reached, refused, or the link was cut (a put
/// resumes from what the part holds, `objects.have`'s `partial`).
pub fn put(link: &dyn Link, put: &Put<'_>, file: &Path) -> Result<Value, Refused> {
    let mut source = File::open(file)?;
    let size = source.metadata()?.len();
    let mut io = connect(link)?;
    send(
        &mut io,
        &json!({
            "op": PUT, "token": put.token, "hash": put.hash.hex(), "size": size,
            "offset": put.offset, "support": put.support, "path": put.path,
        }),
    )?;
    let first = answer(&mut io)?;
    if first["ready"] != json!(true) {
        return Ok(first);
    }
    let offset = first["offset"].as_u64().unwrap_or(put.offset);
    source.seek(SeekFrom::Start(offset))?;
    let stream = io.get_mut();
    io::copy(&mut source.take(size - offset), stream)?;
    stream.flush()?;
    answer(&mut io)
}

/// `objects.get` of `hash` from `offset` over `link`, the bytes appended
/// to `to`: the object's whole size.
///
/// # Errors
/// The node cannot be reached, refused, or the link was cut.
pub fn get(
    link: &dyn Link,
    token: &str,
    hash: &ImageId,
    offset: u64,
    to: &mut impl Write,
) -> Result<u64, Refused> {
    let mut io = connect(link)?;
    send(
        &mut io,
        &json!({ "op": GET, "token": token, "hash": hash.hex(), "offset": offset }),
    )?;
    let head = answer(&mut io)?;
    let length = head["length"].as_u64().unwrap_or(0);
    let copied = io::copy(&mut (&mut io).take(length), to)?;
    if copied != length {
        return Err(Refused::new(
            "cut",
            format!("the link was cut after {copied} of {length} bytes"),
        ));
    }
    Ok(head["size"].as_u64().unwrap_or(0))
}

/// `objects.rendition` over `link`: rendition `rendition` of photo
/// `photo`, made by the node holding its original, its bytes written to
/// `to` and checked against the hash the node announced: their size.
///
/// # Errors
/// The node cannot be reached, refused (code `unknown` when it holds no
/// original of the photo, `op` when it serves no rendition), the link was
/// cut, or the bytes do not match their hash (code `mismatch`).
pub fn rendition(
    link: &dyn Link,
    token: &str,
    photo: &ImageId,
    rendition: &str,
    to: &mut impl Write,
) -> Result<u64, Refused> {
    let mut io = connect(link)?;
    send(
        &mut io,
        &json!({ "op": RENDITION, "token": token, "photo": photo.hex(),
                 "rendition": rendition }),
    )?;
    let head = answer(&mut io)?;
    let length = head["length"].as_u64().unwrap_or(0);
    let mut bytes = Vec::new();
    let copied = io::copy(&mut (&mut io).take(length), &mut bytes)?;
    if copied != length {
        return Err(Refused::new(
            "cut",
            format!("the link was cut after {copied} of {length} bytes"),
        ));
    }
    let hash = ImageId(helios_core::ContentHash::of(&bytes));
    if head["hash"].as_str() != Some(hash.hex().as_str()) {
        return Err(Refused::new(
            "mismatch",
            format!(
                "the rendition's bytes hash to {}, not as announced",
                hash.hex()
            ),
        ));
    }
    to.write_all(&bytes)?;
    Ok(length)
}

/// `objects.catalogue` over `link`: the snapshots of `library` the node
/// holds on its supports.
///
/// # Errors
/// The node cannot be reached, or refused (code `library` for another
/// library, `unpaired` for a wrong token).
pub fn catalogue(link: &dyn Link, token: &str, library: &str) -> Result<Value, Refused> {
    let mut io = connect(link)?;
    write_line(
        io.get_mut(),
        &json!({ "op": CATALOGUE, "token": token, "library_id": library }),
    )?;
    answer(&mut io)
}

/// `objects.get` of the catalogue snapshot at `path` on the node's
/// `support`, the bytes written to `to`: the hash the node announced.
///
/// # Errors
/// The node cannot be reached, refused, or the link was cut.
pub fn get_catalogue(
    link: &dyn Link,
    token: &str,
    library: &str,
    support: &str,
    path: &str,
    to: &mut impl Write,
) -> Result<ImageId, Refused> {
    let mut io = connect(link)?;
    write_line(
        io.get_mut(),
        &json!({ "op": GET, "token": token, "library_id": library,
                 "support": support, "path": path, "offset": 0 }),
    )?;
    let head = answer(&mut io)?;
    let length = head["length"].as_u64().unwrap_or(0);
    let copied = io::copy(&mut (&mut io).take(length), to)?;
    if copied != length {
        return Err(Refused::new(
            "cut",
            format!("the link was cut after {copied} of {length} bytes"),
        ));
    }
    ImageId::from_hex(head["hash"].as_str().unwrap_or_default())
        .map_err(|e| Refused::new("hash", format!("no hash announced: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_object_socket_sits_beside_the_command_socket() {
        assert_eq!(
            socket_of(Path::new("/srv/helios/node.sock")),
            PathBuf::from("/srv/helios/node.sock.objects")
        );
    }

    #[test]
    fn a_header_line_is_capped() {
        let long = vec![b'a'; usize::try_from(MAX_HEADER).unwrap() + 10];
        let err = read_header(&mut &long[..]).unwrap_err();
        assert_eq!(err.code, "header");
        let ok = read_header(&mut &b"{\"op\":\"x\"}\n"[..]).unwrap();
        assert_eq!(ok["op"], "x");
    }
}
