//! The Library's virtual folder commands in the window
//! (`docs/design/library.md`, "Virtual folders"): `library.vfolder.*`
//! run through the node's client, so the explorer, scripts and agents
//! call the same thing. A change is one step of the Library's history,
//! from the changes the node answers; a read leaves none. Each change
//! has the explorer read the tree again.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use egui_pop::api::history::Label;
use helios_core::Message;
use helios_inspect::client::{CallMeta, Client};
use helios_library::vfolders::{self, ADD, CREATE, DELETE, MOVE, RENAME};
use helios_shell::commands::{CommandSpec, Origin};
use helios_vault::Changes;
use serde_json::Value;

use crate::library_history::LibraryHistory;
use crate::shell::Shell;

/// How many virtual folder changes the window ran: the explorer reads
/// the tree again when it moved ([`changed_since`]).
static CHANGES: AtomicU64 = AtomicU64::new(0);

/// The changes count now, and whether it moved since `seen`.
pub fn changed_since(seen: &mut u64) -> bool {
    let now = CHANGES.load(Ordering::Relaxed);
    let moved = now != *seen;
    *seen = now;
    moved
}

/// The history step of command `id` (the folder `name`, or its id).
pub fn label(id: &str, name: &str) -> Label {
    let m = match id {
        CREATE => Message::new("gui-history-vfolder-create", "Make the folder “{ $name }”"),
        RENAME => Message::new(
            "gui-history-vfolder-rename",
            "Rename the folder to “{ $name }”",
        ),
        MOVE => Message::new("gui-history-vfolder-move", "Move the folder “{ $name }”"),
        DELETE => Message::new("gui-history-vfolder-delete", "Delete a folder"),
        ADD => Message::new(
            "gui-history-vfolder-add",
            "Add photos to the folder “{ $name }”",
        ),
        _ => Message::new(
            "gui-history-vfolder-remove",
            "Take photos out of the folder “{ $name }”",
        ),
    }
    .with("name", name);
    Label {
        text: m.english.clone(),
        key: Some(m.key),
        args: [("name".to_string(), name.to_string())].into(),
    }
}

/// Runs `id` through the node as `who`; a change's step recorded.
fn through_node(
    client: &Client,
    history: &LibraryHistory,
    id: &str,
    args: &Value,
    who: &str,
) -> Result<Value, String> {
    let mut answer = client
        .call_with(id, args.clone(), CallMeta::origin(who))
        .wait()
        .map_err(|e| e.message)?;
    if let Some(changes) = answer.as_object_mut().and_then(|a| a.remove("changes")) {
        match serde_json::from_value::<Changes>(changes) {
            Ok(changes) if !changes.is_empty() => {
                let name = answer["folder"]["name"].as_str().unwrap_or_default();
                history.record(label(id, name), changes, seconds());
            }
            Ok(_) => {}
            Err(e) => log::warn!(target: "helios", "{id}: its changes are not undoable: {e}"),
        }
    }
    if id != vfolders::LIST && id != vfolders::PHOTOS {
        CHANGES.fetch_add(1, Ordering::Relaxed);
    }
    Ok(answer)
}

fn seconds() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Registers `library.vfolder.*` on the shell, run through the node's
/// client `node` (none without a library), their changes recorded in
/// `history`. The specs are the node's.
///
/// # Errors
/// A command cannot be registered.
pub fn register(
    shell: &mut Shell,
    node: Option<Arc<Client>>,
    history: LibraryHistory,
) -> Result<(), String> {
    let specs = helios_node_core::library::specs();
    for id in vfolders::COMMANDS {
        let Some(node_spec) = specs.iter().find(|s| s.id == id) else {
            return Err(format!("{id}: the node declares no such command"));
        };
        let mut spec = CommandSpec::new(id, &node_spec.label, "Library");
        if id == vfolders::LIST || id == vfolders::PHOTOS {
            spec = spec.read_only();
        }
        let (node, history) = (node.clone(), history.clone());
        shell.register(spec, move |args, origin: &Origin| {
            let who = crate::persist::who(origin);
            match &node {
                Some(node) => through_node(node, &history, id, args, &who),
                None => Err("no library open: virtual folders live in one".into()),
            }
        })?;
    }
    Ok(())
}
