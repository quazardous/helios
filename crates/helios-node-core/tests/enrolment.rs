//! Enrolment by a one-time file (`helios_node_core::enrol`): a NAS-like
//! node serving TLS on localhost writes the file, PCs in this process
//! enrol with it through `nodes.add {enrol}`, and each refusal says why.
#![cfg(unix)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use helios_node_core::{enrol, nodes, objects, shared, tls};
use helios_vault::{MemoryStore, Vault};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// A listening node: its vault and its TLS port.
struct Nas {
    dir: PathBuf,
    vault: Arc<Vault<MemoryStore>>,
    tls: tls::Server,
}

fn scratch(base: &Path, what: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = base.join(format!(
        "hl-enrol-{what}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

impl Nas {
    fn new() -> Self {
        let dir = scratch(&std::env::temp_dir(), "nas");
        let vault = Arc::new(Vault::new(MemoryStore::default()));
        let service = objects::service(
            vault.clone(),
            objects::Options {
                thumbs: None,
                volumes: Arc::new(Vec::<helios_storage::Volume>::new()),
                map_dirs: Vec::new(),
                catalogue_kept: helios_node_core::catalogue::KEPT_PER_SUPPORT,
            },
        );
        let tls = tls::serve(vault.clone(), service, "127.0.0.1:0".parse().unwrap()).unwrap();
        enrol::seed_listen(&vault, tls.addr()).unwrap();
        Nas { dir, vault, tls }
    }

    /// Writes an enrolment file for `uses` nodes in the NAS's folder.
    fn file(&self, uses: u64) -> (PathBuf, Value) {
        static N: AtomicU32 = AtomicU32::new(0);
        let out = self
            .dir
            .join(format!("nas-{}.enrol", N.fetch_add(1, Ordering::SeqCst)));
        let made = nodes::run(
            &self.vault,
            enrol::CREATE,
            &json!({ "out": out.to_string_lossy(), "uses": uses, "name": "nas" }),
        )
        .unwrap();
        (out, made)
    }
}

impl Drop for Nas {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The PC's copy of `file`, in `dir`, changed by `edit`.
fn copy_to(file: &Path, dir: &Path, edit: impl FnOnce(&mut Value)) -> PathBuf {
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    edit(&mut doc);
    let to = dir.join(file.file_name().unwrap());
    std::fs::write(&to, serde_json::to_vec(&doc).unwrap()).unwrap();
    to
}

fn add(pc: &Vault<MemoryStore>, file: &Path) -> Result<Value, String> {
    nodes::run(pc, nodes::ADD, &json!({ "enrol": file.to_string_lossy() }))
}

fn token_of(file: &Path) -> String {
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    doc["token"].as_str().unwrap().to_string()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

#[test]
fn a_pc_enrols_with_the_file_and_the_node_joins_its_library() {
    use std::os::unix::fs::PermissionsExt as _;
    let nas = Nas::new();
    let (file, made) = nas.file(1);
    // What the command answers, and the file: private, with the token.
    assert!(made.get("token").is_none(), "{made}");
    assert_eq!(made["fingerprint"], nas.tls.fingerprint());
    assert_eq!(
        made["addresses"],
        json!([format!("tls://{}", nas.tls.addr())])
    );
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let token = token_of(&file);
    assert!(token.len() >= 64);
    // The node keeps the token's hash alone.
    let hash = hex(&Sha256::digest(token.as_bytes()));
    let kept = nas.vault.enrolment(&hash).unwrap().unwrap();
    assert!(!kept.to_string().contains(&token), "{kept}");

    // The PC's copy, outside the temp folder: it is left, its path answered.
    let pc = Vault::new(MemoryStore::default());
    let pc_dir = scratch(Path::new(env!("CARGO_TARGET_TMPDIR")), "pc");
    let given = copy_to(&file, &pc_dir, |_| {});
    let added = add(&pc, &given).unwrap();
    assert_eq!(added["state"], "online", "{added}");
    assert_eq!(added["name"], "nas");
    assert_eq!(added["fingerprint"], nas.tls.fingerprint());
    assert_eq!(added["listen"], true);
    assert_eq!(added["file"]["deleted"], false);
    assert_eq!(added["file"]["left"], given.to_string_lossy().as_ref());
    assert!(!added.to_string().contains(&token), "{added}");
    // Joined: the NAS is in the PC's library, and the PC reaches it.
    assert_eq!(
        shared::library_id(&nas.vault).unwrap(),
        shared::library_id(&pc).unwrap()
    );
    let id = added["id"].as_str().unwrap();
    let ping = nodes::run(&pc, nodes::PING, &json!({ "id": id })).unwrap();
    assert_eq!(ping["state"], "online", "{ping}");
    // Consumed: the NAS's copy is gone, and the token cannot be used again.
    assert!(!file.exists(), "the listener's copy is deleted");
    assert_eq!(nas.vault.enrolment(&hash).unwrap().unwrap()["uses_left"], 0);
    let again = Vault::new(MemoryStore::default());
    let err = add(&again, &given).unwrap_err();
    assert!(err.contains("used already"), "{err}");
    assert!(again.known_nodes().unwrap().is_empty());

    // A copy in the temp folder is deleted once enrolled.
    let (file, _) = nas.file(1);
    let tmp = scratch(&std::env::temp_dir(), "pctmp");
    let given = copy_to(&file, &tmp, |_| {});
    let other = Vault::new(MemoryStore::default());
    shared::join(&other, &shared::library_id(&pc).unwrap()).unwrap();
    let added = add(&other, &given).unwrap();
    assert_eq!(added["file"]["deleted"], true, "{added}");
    assert!(!given.exists());
    let _ = std::fs::remove_dir_all(&pc_dir);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn each_refusal_says_why_and_records_nothing() {
    let nas = Nas::new();
    let (file, _) = nas.file(1);
    let pc = Vault::new(MemoryStore::default());
    let dir = scratch(Path::new(env!("CARGO_TARGET_TMPDIR")), "refusals");
    let refused = |edit: &dyn Fn(&mut Value), why: &str| {
        let given = copy_to(&file, &dir, |doc| edit(doc));
        let err = add(&pc, &given).unwrap_err();
        assert!(err.contains(why), "{why}: {err}");
        assert!(pc.known_nodes().unwrap().is_empty(), "{why}");
    };
    // An unknown format version.
    refused(
        &|doc| doc["version"] = json!(2),
        "format version 2 is unknown",
    );
    // Expired, as the file says.
    refused(&|doc| doc["expires_at"] = json!(1), "expired");
    // Another certificate than the file names: nothing is sent.
    refused(
        &|doc| doc["fingerprint"] = json!("0".repeat(64)),
        "does not match the enrolment file's fingerprint",
    );
    let hash = hex(&Sha256::digest(token_of(&file).as_bytes()));
    assert_eq!(
        nas.vault.enrolment(&hash).unwrap().unwrap()["uses_left"],
        1,
        "no use consumed"
    );
    // Expired, as the node keeps it.
    nas.vault
        .update_enrolment(&hash, |doc| {
            let mut doc = doc.unwrap();
            doc["expires_at"] = json!(1);
            Ok((Some(doc), ()))
        })
        .unwrap();
    refused(
        &|_| {},
        "refused the enrolment: this enrolment file expired",
    );
    // The node belongs to another library already, and so does the PC
    // (a PC of no library yet would join the node's instead).
    let (file, _) = nas.file(1);
    shared::join(&nas.vault, "another-library").unwrap();
    shared::join(&pc, "the-pc-library").unwrap();
    let given = copy_to(&file, &dir, |_| {});
    let err = add(&pc, &given).unwrap_err();
    assert!(err.contains("another library"), "{err}");
    assert!(file.exists(), "not consumed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn two_pcs_of_one_library_enrol_with_one_file_for_two() {
    let nas = Nas::new();
    let (file, _) = nas.file(2);
    let dir = scratch(Path::new(env!("CARGO_TARGET_TMPDIR")), "three");
    let given = copy_to(&file, &dir, |_| {});
    let pc1 = Vault::new(MemoryStore::default());
    let pc2 = Vault::new(MemoryStore::default());
    let library = shared::library_id(&pc1).unwrap();
    shared::join(&pc2, &library).unwrap();

    let first = add(&pc1, &given).unwrap();
    assert!(file.exists(), "one use left: the NAS keeps its copy");
    let second = add(&pc2, &given).unwrap();
    assert!(!file.exists(), "both uses taken: the NAS's copy is gone");
    assert_eq!(first["vault_id"], second["vault_id"]);
    assert_eq!(shared::library_id(&nas.vault).unwrap(), library);
    let hash = hex(&Sha256::digest(token_of(&given).as_bytes()));
    let kept = nas.vault.enrolment(&hash).unwrap().unwrap();
    let ids = |v: &Vault<MemoryStore>| {
        nodes::run(v, nodes::PAIRING, &json!({})).unwrap()["vault_id"].clone()
    };
    assert_eq!(kept["used_by"], json!([ids(&pc1), ids(&pc2)]));
    // A third use is refused.
    let pc3 = Vault::new(MemoryStore::default());
    shared::join(&pc3, &library).unwrap();
    assert!(add(&pc3, &given).unwrap_err().contains("used already"));

    // One library: pc1's photo reaches pc2 through the NAS.
    let photo = dir.join("a.cr3");
    std::fs::write(&photo, b"photo a on pc1").unwrap();
    pc1.import_file(&photo, 20).unwrap();
    let sync = |pc: &Vault<MemoryStore>, added: &Value| {
        let id = added["id"].as_str().unwrap();
        nodes::run(pc, nodes::SYNC, &json!({ "id": id })).unwrap()
    };
    let up = sync(&pc1, &first);
    assert!(up["sent"].as_u64().unwrap() >= 1, "{up}");
    let down = sync(&pc2, &second);
    assert!(down["received"].as_u64().unwrap() >= 1, "{down}");
    let seen = shared::summary(&pc2).unwrap();
    assert!(
        seen["seen"].get(ids(&pc1).as_str().unwrap()).is_some(),
        "{seen}"
    );
    assert!(seen["documents"]["photo"].as_u64().unwrap() >= 1, "{seen}");
    let _ = std::fs::remove_dir_all(&dir);
}
