//! The node-to-node link: one `helios-node` pairs with another reached
//! over "ssh" (a stand-in for the system ssh that forwards the Unix
//! socket the same way, `-L here:there`, so no sshd is needed), pings it,
//! lists it, sees it offline when it stops and online again when it is
//! back, and refuses the wrong token and a vault id other than the one
//! it paired with.
#![cfg(unix)]

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use helios_inspect::transport::{Address, request_within};
use serde_json::{Value, json};

const NETWORK: &str = r#"{
  "sources": [{ "name": "src", "synthetic": { "kind": "ramp", "width": 16, "height": 8, "channels": 4 } }],
  "modules": [{ "name": "exp", "module": "exposure" }],
  "connections": [{ "from": "src", "port": "image", "to": "exp", "input": "input" }],
  "renders": [{ "node": "exp", "port": "output", "region": { "x": 0, "y": 0, "width": 16, "height": 8 } }]
}"#;

/// Stands in for `ssh`: logs its arguments, then forwards the `-L`
/// socket to the remote path, as `ssh -N -L here:there` does.
const FAKE_SSH: &str = r"#!/usr/bin/env python3
import os, socket, sys, threading
args = sys.argv[1:]
fwd = None
i = 0
while i < len(args):
    if args[i] == '-L':
        fwd = args[i + 1]; i += 2
    elif args[i] in ('-o', '-p'):
        i += 2
    else:
        i += 1
with open(os.environ['FAKE_SSH_LOG'], 'a') as log:
    log.write(' '.join(args) + '\n')
here, there = fwd.split(':', 1)
try:
    os.unlink(here)
except FileNotFoundError:
    pass
server = socket.socket(socket.AF_UNIX)
# Bound and listening aside, then put in place: a client that sees the
# socket file is never refused.
aside = here + '.aside'
try:
    os.unlink(aside)
except FileNotFoundError:
    pass
server.bind(aside)
server.listen(16)
os.rename(aside, here)
def pump(a, b):
    try:
        while True:
            data = a.recv(65536)
            if not data:
                break
            b.sendall(data)
    except OSError:
        pass
    try:
        b.shutdown(socket.SHUT_WR)
    except OSError:
        pass
def serve(client):
    remote = socket.socket(socket.AF_UNIX)
    try:
        remote.connect(there)
    except OSError:
        client.close()
        return
    threading.Thread(target=pump, args=(remote, client), daemon=True).start()
    pump(client, remote)
while True:
    client, _ = server.accept()
    threading.Thread(target=serve, args=(client,), daemon=True).start()
";

struct Place(PathBuf);

impl Place {
    fn new_named(name: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        // Short: Unix socket paths are limited to about 100 bytes.
        let path = std::env::temp_dir().join(format!("hl-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("network.json"), NETWORK).unwrap();
        let ssh = path.join("ssh");
        std::fs::write(&ssh, FAKE_SSH).unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self(path)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A `helios-node` on vault `name`.db, its batch endpoint at
/// `name`.sock; killed when dropped.
struct Node {
    child: Child,
    batch: PathBuf,
}

impl Node {
    fn start(place: &Place, name: &str) -> Self {
        Self::start_vault(place, name, name)
    }

    /// A node on vault `vault`.db, its batch endpoint at `name`.sock.
    fn start_vault(place: &Place, vault: &str, name: &str) -> Self {
        Self::start_pinging(place, vault, name, "0")
    }

    /// A node on vault `vault`.db pinging its known nodes every `ping_s`
    /// seconds (`0`: only when asked).
    fn start_pinging(place: &Place, vault: &str, name: &str, ping_s: &str) -> Self {
        let dir = &place.0;
        let batch = dir.join(format!("{name}.sock"));
        let mut child = Command::new(env!("CARGO_BIN_EXE_helios-node"))
            .arg("--graph")
            .arg(dir.join("network.json"))
            .arg("--vault")
            .arg(dir.join(format!("{vault}.db")))
            .arg("--socket")
            .arg(dir.join(format!("{name}-inspect.sock")))
            .arg("--batch-control")
            .arg(&batch)
            .env("HELIOS_SSH", dir.join("ssh"))
            .env("FAKE_SSH_LOG", dir.join("ssh.log"))
            .env("HELIOS_NODES_PING_S", ping_s)
            .env_remove("HELIOS_DEBUG_CONTROL")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert!(line.starts_with("ready "), "{line}");
        Self { child, batch }
    }

    /// Calls `method` on its batch endpoint: its result, or its error.
    fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let request = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let answer = request_within(
            &Address::Unix(self.batch.clone()),
            &request,
            Duration::from_secs(30),
        )
        .unwrap();
        match answer.get("error") {
            Some(error) => Err(error["message"].as_str().unwrap_or_default().to_string()),
            None => Ok(answer["result"].clone()),
        }
    }

    fn stop(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Stops it by SIGTERM, as systemd or a poweroff does, and waits.
    fn terminate(mut self) {
        let killed = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status()
            .unwrap();
        assert!(killed.success());
        let end = std::time::Instant::now() + Duration::from_mins(1);
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            assert!(
                std::time::Instant::now() < end,
                "no stop in 60 s after SIGTERM"
            );
            std::thread::sleep(Duration::from_millis(50));
        };
        assert!(status.success(), "{status}");
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn reach(socket: &Path) -> String {
    format!("ssh://photo@nas.invalid:2222{}", socket.display())
}

#[test]
fn a_node_pairs_over_ssh_and_sees_the_other_go_offline_and_come_back() {
    let place = Place::new_named("link");
    let pc = Node::start(&place, "pc");
    let nas = Node::start(&place, "nas");
    let pairing = nas.call("nodes.pairing", json!({})).unwrap();
    let token = pairing["token"].as_str().unwrap().to_string();

    let added = pc
        .call(
            "nodes.add",
            json!({ "name": "NAS", "reach": reach(&nas.batch), "token": token }),
        )
        .unwrap();
    assert_eq!(added["vault_id"], pairing["vault_id"], "{added}");
    assert_eq!(added["state"], "online", "{added}");
    let id = added["id"].as_str().unwrap().to_string();
    let log = std::fs::read_to_string(place.0.join("ssh.log")).unwrap();
    assert!(log.contains("photo@nas.invalid"), "{log}");
    assert!(
        log.contains("BatchMode=yes"),
        "never asks a password: {log}"
    );
    assert!(log.contains("-p 2222"), "{log}");

    let listed = pc.call("nodes.list", json!({})).unwrap();
    let nodes = listed["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 1, "{listed}");
    assert_eq!(nodes[0]["name"], "NAS");
    assert_eq!(nodes[0]["reach"], reach(&nas.batch));
    assert_eq!(nodes[0]["supports"], json!([]));
    assert!(
        !listed.to_string().contains(&token),
        "the token is never listed"
    );

    let ping = pc.call("nodes.ping", json!({ "id": id })).unwrap();
    assert_eq!(ping["online"], true, "{ping}");
    assert_eq!(ping["vault_id"], pairing["vault_id"]);
    assert!(ping["latency_ms"].is_u64(), "{ping}");
    assert_eq!(ping["version"], env!("CARGO_PKG_VERSION"));
    let seen = ping["last_seen"].as_u64().unwrap();

    // The NAS stops: offline, still known, its last sighting kept.
    nas.stop();
    let ping = pc.call("nodes.ping", json!({ "id": id })).unwrap();
    assert_eq!(ping["online"], false, "{ping}");
    assert_eq!(ping["state"], "offline", "{ping}");
    let listed = pc.call("nodes.list", json!({})).unwrap();
    assert_eq!(listed["nodes"][0]["state"], "offline", "{listed}");
    assert_eq!(listed["nodes"][0]["last_seen"], seen, "{listed}");

    // Back on the same vault: online again.
    let nas = Node::start(&place, "nas");
    let ping = pc.call("nodes.ping", json!({ "id": id })).unwrap();
    assert_eq!(ping["state"], "online", "{ping}");

    // Removed: no longer known.
    pc.call("nodes.remove", json!({ "id": id })).unwrap();
    let listed = pc.call("nodes.list", json!({})).unwrap();
    assert_eq!(listed["nodes"], json!([]), "{listed}");
    drop(nas);
}

#[test]
fn the_wrong_token_and_another_vault_are_refused() {
    let place = Place::new_named("refused");
    let pc = Node::start(&place, "pc");
    let nas = Node::start(&place, "nas");
    let pairing = nas.call("nodes.pairing", json!({})).unwrap();
    let token = pairing["token"].as_str().unwrap().to_string();

    let wrong = pc
        .call(
            "nodes.add",
            json!({ "name": "NAS", "reach": reach(&nas.batch), "token": "not-the-token" }),
        )
        .unwrap_err();
    assert!(wrong.contains("refused"), "{wrong}");
    assert_eq!(
        pc.call("nodes.list", json!({})).unwrap()["nodes"],
        json!([])
    );

    let added = pc
        .call(
            "nodes.add",
            json!({ "name": "NAS", "reach": reach(&nas.batch), "token": token }),
        )
        .unwrap();
    let id = added["id"].as_str().unwrap().to_string();
    assert!(
        pc.call(
            "nodes.add",
            json!({ "name": "again", "reach": reach(&nas.batch), "token": token }),
        )
        .unwrap_err()
        .contains("known already")
    );

    // Another vault answers at the same place, with the same pairing
    // token: its vault id is not the one recorded.
    nas.stop();
    {
        let other = helios_vault::Vault::new(
            helios_vault_sqlite::SqliteStore::open(&place.0.join("other.db")).unwrap(),
        );
        other
            .node_identity(|| json!({ "vault_id": "another-vault", "pairing": token }))
            .unwrap();
    }
    let other = Node::start_vault(&place, "other", "nas");
    let ping = pc.call("nodes.ping", json!({ "id": id })).unwrap();
    assert_eq!(ping["state"], "refused", "{ping}");
    assert_eq!(ping["vault_id"], "another-vault", "{ping}");
    assert!(
        ping["reason"].as_str().unwrap().contains("paired with"),
        "{ping}"
    );
    drop(other);
}

/// The vault's files as they stand: size and last change of each.
fn files_of(vault: &Path) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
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

/// A NAS that powers itself off: stopped by SIGTERM, it tells the PC it
/// goes away; the PC marks it asleep (no reason, not a fault), keeps it
/// asleep while its pings do not reach it, writes nothing to its vault
/// meanwhile, and sees it online again once it is back.
#[test]
fn a_node_stopped_by_sigterm_is_asleep_for_its_peer_which_writes_nothing_meanwhile() {
    let place = Place::new_named("asleep");
    let pc = Node::start_pinging(&place, "pc", "pc", "1");
    let nas = Node::start(&place, "nas");
    // Paired both ways: the NAS knows the PC it tells.
    let pair = |from: &Node, to: &Node, name: &str| {
        let token = to.call("nodes.pairing", json!({})).unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string();
        from.call(
            "nodes.add",
            json!({ "name": name, "reach": reach(&to.batch), "token": token }),
        )
        .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let id = pair(&pc, &nas, "NAS");
    pair(&nas, &pc, "PC");

    nas.terminate();
    let listed = pc.call("nodes.list", json!({})).unwrap();
    assert_eq!(listed["nodes"][0]["state"], "asleep", "{listed}");
    assert!(listed["nodes"][0].get("reason").is_none(), "{listed}");
    let ping = pc.call("nodes.ping", json!({ "id": id })).unwrap();
    assert_eq!(ping["state"], "asleep", "not lost: {ping}");
    assert!(ping.get("reason").is_none(), "{ping}");

    // Pinged every second, still asleep: nothing written, once the
    // asleep mark reached the main file (a checkpoint about 5 s later),
    // before the first health run (30 s after the start).
    std::thread::sleep(Duration::from_secs(7));
    let vault = place.0.join("pc.db");
    let before = files_of(&vault);
    assert!(!before.is_empty());
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(files_of(&vault), before, "an idle node writes nothing");

    let _nas = Node::start(&place, "nas");
    let ping = pc.call("nodes.ping", json!({ "id": id })).unwrap();
    assert_eq!(ping["state"], "online", "{ping}");
}
