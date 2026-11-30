//! A node on a machine that powers itself off when idle: `helios-node
//! status --busy` says 0 while the node works and 1 when it is idle or
//! gone, the busy flag file is there exactly while it works, an idle node
//! writes nothing to its vault, and SIGTERM in the middle of an object
//! transfer stops it in bounded time with the vault closed cleanly.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use helios_vault_sqlite::SqliteStore;

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        // Short: Unix socket paths are limited to about 100 bytes.
        let path = std::env::temp_dir().join(format!("hp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A `helios-node` on `vault.db`, with its busy flag at `busy`; killed
/// when dropped.
struct Node {
    child: Child,
    inspect: PathBuf,
    batch: PathBuf,
}

impl Node {
    fn start(place: &Place) -> Self {
        let dir = &place.0;
        let inspect = dir.join("n.sock");
        let batch = dir.join("b.sock");
        let mut child = Command::new(env!("CARGO_BIN_EXE_helios-node"))
            .arg("--vault")
            .arg(dir.join("vault.db"))
            .arg("--socket")
            .arg(&inspect)
            .arg("--batch-control")
            .arg(&batch)
            .arg("--busy-flag")
            .arg(dir.join("run/busy"))
            .env("HELIOS_NODES_PING_S", "1")
            .env_remove("HELIOS_DEBUG_CONTROL")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert!(line.starts_with("ready "), "{line}");
        Self {
            child,
            inspect,
            batch,
        }
    }

    /// `helios-node status --busy` against it: its exit code.
    fn busy(&self) -> i32 {
        status_busy(&self.inspect)
    }

    /// Sends SIGTERM and waits for the end, at most `within`: its stderr.
    fn terminate(mut self, within: Duration) -> String {
        let killed = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status()
            .unwrap();
        assert!(killed.success());
        let end = Instant::now() + within;
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            assert!(
                Instant::now() < end,
                "the node did not stop in {within:?} after SIGTERM"
            );
            std::thread::sleep(Duration::from_millis(50));
        };
        let mut stderr = String::new();
        std::io::Read::read_to_string(&mut self.child.stderr.take().unwrap(), &mut stderr).unwrap();
        assert!(status.success(), "{status}: {stderr}");
        stderr
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn status_busy(socket: &Path) -> i32 {
    Command::new(env!("CARGO_BIN_EXE_helios-node"))
        .args(["status", "--busy", "--listen"])
        .arg(socket)
        .stdin(Stdio::null())
        .output()
        .unwrap()
        .status
        .code()
        .unwrap()
}

fn until(within: Duration, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    done()
}

/// An object transfer under way: a connection to the node's object
/// socket, its put header begun and never ended.
fn half_put(batch: &Path) -> UnixStream {
    let socket = helios_node::objects::socket_of(batch);
    // Served just after the node says it is ready.
    let mut connected = None;
    assert!(
        until(Duration::from_secs(10), || {
            connected = UnixStream::connect(&socket).ok();
            connected.is_some()
        }),
        "the object socket is served"
    );
    let mut stream = connected.unwrap();
    // A header on its way: the server reads it (and counts the transfer)
    // until the line ends, which it never does here.
    stream
        .write_all(br#"{"op":"objects.put","token":"#)
        .unwrap();
    stream.flush().unwrap();
    stream
}

#[test]
fn status_busy_is_0_during_a_transfer_and_1_after_with_the_flag_following() {
    let p = Place::new("busy");
    let flag = p.0.join("run/busy");
    // Left by a crash: removed as the node starts.
    std::fs::create_dir_all(flag.parent().unwrap()).unwrap();
    std::fs::write(&flag, "1\n").unwrap();
    assert_eq!(status_busy(&p.0.join("n.sock")), 1, "no node: not busy");

    let node = Node::start(&p);
    assert!(
        until(Duration::from_secs(10), || !flag.exists()),
        "the stale flag is removed at start"
    );
    assert!(
        until(Duration::from_secs(10), || node.busy() == 1),
        "an idle node is not busy"
    );

    let transfer = half_put(&node.batch);
    assert!(
        until(Duration::from_secs(10), || node.busy() == 0),
        "busy during a transfer"
    );
    assert!(
        until(Duration::from_secs(10), || flag.exists()),
        "the flag is there during the transfer"
    );
    drop(transfer);
    assert!(
        until(Duration::from_secs(10), || node.busy() == 1),
        "idle once it ended"
    );
    assert!(
        until(Duration::from_secs(10), || !flag.exists()),
        "the flag is gone once idle"
    );
}

#[test]
fn sigterm_mid_transfer_stops_in_bounded_time_with_the_vault_clean_and_the_flag_gone() {
    let p = Place::new("term");
    let flag = p.0.join("run/busy");
    let node = Node::start(&p);
    let transfer = half_put(&node.batch);
    assert!(
        until(Duration::from_secs(10), || flag.exists()),
        "busy during the transfer"
    );
    let stderr = node.terminate(Duration::from_mins(1));
    assert!(stderr.contains("the vault is closed"), "{stderr}");
    drop(transfer);
    assert!(!flag.exists(), "the flag is removed as the node stops");
    let again = SqliteStore::open(&p.0.join("vault.db")).unwrap();
    assert!(!again.report().unclean_shutdown, "the vault closed cleanly");
    drop(again);

    // Started again: it serves, idle.
    let node = Node::start(&p);
    assert!(until(Duration::from_secs(10), || node.busy() == 1));
}

/// The vault's files as they stand: size and last change of each.
fn files_of(vault: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    ["", "-wal"]
        .iter()
        .filter_map(|suffix| {
            let mut name = vault.as_os_str().to_owned();
            name.push(suffix);
            let path = PathBuf::from(name);
            let meta = std::fs::metadata(&path).ok()?;
            Some((path, meta.len(), meta.modified().ok()?))
        })
        .collect()
}

#[test]
fn an_idle_node_writes_nothing_to_its_vault() {
    let p = Place::new("idle");
    let node = Node::start(&p);
    // A known node that is not there: pinged every second, offline.
    let request = serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "nodes.add",
        "params": { "name": "gone", "reach": p.0.join("none.sock").display().to_string(), "token": "t" },
    });
    // Refused (it cannot be reached), so nothing is known: the pings of
    // an idle node with no peers, and the start-up writes, settle first.
    let _ = helios_inspect::transport::request_within(
        &helios_inspect::transport::Address::Unix(node.batch.clone()),
        &request,
        Duration::from_secs(30),
    );
    // The start-up writes reach the main file by a checkpoint about 5 s
    // after them; the first health run comes 30 s after the start.
    std::thread::sleep(Duration::from_secs(7));
    let vault = p.0.join("vault.db");
    let before = files_of(&vault);
    assert!(!before.is_empty());
    // Several rounds of pings and looks at the volumes.
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(files_of(&vault), before, "no write while idle");
    assert_eq!(node.busy(), 1);
}
