//! The Library's virtual folders over a vault (`docs/design/library.md`,
//! "Virtual folders"; the model is [`helios_vault::vfolders`]): where an
//! import places a photo, the tree a library made before them is given,
//! and the `library.vfolder.*` commands.
//!
//! - **At import**, a photo brought into the Library is linked to the
//!   virtual folder mirroring the folder it came from, relative to what
//!   was imported ([`import_names`]): a folder `Japan` holding
//!   `2019/Kyoto/a.nef` places it in `Japan/2019/Kyoto`; a card's files
//!   go by their folders under `DCIM`; a file imported alone goes to the
//!   root.
//! - **A library made before** gets the same tree once, when it opens
//!   ([`seed`]): each photo by its first copy's folder, relative to the
//!   library folder when it is in it, else to its volume, else from the
//!   disk's root.
//! - **Commands** ([`run`]): each change answers its [`Changes`], which
//!   the Library's history takes as one step, as an album's.

use std::path::{Component, Path, PathBuf};

use helios_vault::vfolders::{FolderId, ROOT, Tree};
use helios_vault::{Changes, ImageId, Store, Vault};
use serde_json::{Value, json};

/// Lists a folder's children with their counts.
pub const LIST: &str = "library.vfolder.list";
/// Makes a folder.
pub const CREATE: &str = "library.vfolder.create";
/// Renames a folder.
pub const RENAME: &str = "library.vfolder.rename";
/// Moves a folder under another.
pub const MOVE: &str = "library.vfolder.move";
/// Deletes a folder holding no folder.
pub const DELETE: &str = "library.vfolder.delete";
/// Links photos to a folder.
pub const ADD: &str = "library.vfolder.add";
/// Unlinks photos from a folder.
pub const REMOVE: &str = "library.vfolder.remove";
/// A folder's photos, paged.
pub const PHOTOS: &str = "library.vfolder.photos";

/// Every command, in the order a help lists them.
pub const COMMANDS: [&str; 8] = [LIST, CREATE, RENAME, MOVE, DELETE, ADD, REMOVE, PHOTOS];

/// How many photos [`PHOTOS`] answers when no `limit` is given.
pub const PAGE: usize = 200;

/// The names of a folder's path, as plain text (a name that is not
/// UTF-8 is read lossily).
fn names_of(dir: &Path) -> Vec<String> {
    dir.components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

/// The virtual folder an imported file goes to: its folder relative to
/// `base` (none: the root).
pub fn import_names(file: &Path, base: &Path) -> Vec<String> {
    file.parent()
        .and_then(|dir| dir.strip_prefix(base).ok())
        .map(names_of)
        .unwrap_or_default()
}

/// The folder a photo of an older library goes to, from its copies:
/// relative to the library folder when one is in it, else to its volume,
/// else from the disk's root. None without a copy.
pub fn place_of(
    locations: &[helios_vault::Location],
    library: Option<&Path>,
) -> Option<Vec<String>> {
    let mut sorted: Vec<&helios_vault::Location> = locations.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    if let Some(root) = library
        && let Some(l) = sorted.iter().find(|l| l.path.starts_with(root))
    {
        return Some(import_names(&l.path, root));
    }
    let first = sorted.first()?;
    if let Some(rel) = &first.rel_path {
        return Some(rel.parent().map(names_of).unwrap_or_default());
    }
    Some(first.path.parent().map(names_of).unwrap_or_default())
}

/// Builds the virtual tree of a library made before virtual folders,
/// once ([`Vault::seed_vfolders`]); run again, it does nothing. How many
/// photos it linked.
pub fn seed<S: Store>(vault: &Vault<S>) -> Result<usize, String> {
    let library: Option<PathBuf> = vault.library_folder()?;
    vault.seed_vfolders(|id| Ok(place_of(&vault.locations(id)?, library.as_deref())))
}

/// A folder named in `args[key]`: its id (a number) or its path (a
/// text); `default` when the key is not given.
fn folder(
    tree: &Tree,
    args: &Value,
    key: &str,
    default: Option<FolderId>,
) -> Result<FolderId, String> {
    match args.get(key) {
        None | Some(Value::Null) => default.ok_or_else(|| format!("`{key}`: which folder?")),
        Some(Value::Number(n)) => {
            let id = n
                .as_u64()
                .ok_or_else(|| format!("`{key}`: {n} is no folder id"))?;
            tree.folders
                .contains_key(&id)
                .then_some(id)
                .ok_or_else(|| format!("no virtual folder {id}"))
        }
        Some(Value::String(path)) => tree
            .at(path)
            .ok_or_else(|| format!("no virtual folder “{path}”")),
        Some(other) => Err(format!("`{key}`: {other} is no folder id nor path")),
    }
}

fn text<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("`{key}`: a text is wanted"))
}

fn photos(args: &Value) -> Result<Vec<ImageId>, String> {
    let list = args
        .get("images")
        .and_then(Value::as_array)
        .ok_or_else(|| "`images`: a list of photo ids is wanted".to_string())?;
    list.iter()
        .map(|v| {
            let hex = v
                .as_str()
                .ok_or_else(|| format!("`images`: {v} is no photo id"))?;
            ImageId::from_hex(hex).map_err(|e| format!("`images`: {hex}: {e}"))
        })
        .collect()
}

/// Runs a `library.vfolder.*` command: what it answers, and what it
/// changed (empty for a read), for the Library's history.
///
/// - `list` `{ parent?, all?, photos? }`: the folder (default the root)
///   and its children (`all`: every folder below it, each before its
///   own), each with `direct` and `recursive` photo counts (`photos`: and
///   its own photos by id, for their presence);
/// - `create` `{ parent?, name }`;
/// - `rename` `{ folder, name }`;
/// - `move` `{ folder, into }`: refused into itself or below it;
/// - `delete` `{ folder, photos? }`: a folder holding no folder, and no
///   photo unless `photos` is `"unlink"`;
/// - `add`, `remove` `{ folder, images }`: link photos as aliases, or
///   unlink them (no file is touched);
/// - `photos` `{ folder?, recursive?, offset?, limit? }`: its photos by id,
///   recursive by default, and their total.
///
/// A folder is named by its id or its path from the root.
pub fn run<S: Store>(
    vault: &Vault<S>,
    command: &str,
    args: &Value,
) -> Result<(Value, Changes), String> {
    let tree = vault.vfolder_tree()?;
    let none = Changes::default();
    match command {
        LIST => {
            let parent = folder(&tree, args, "parent", Some(ROOT))?;
            let flag = |key: &str| args.get(key).and_then(Value::as_bool).unwrap_or(false);
            let list = if flag("all") {
                vault.vfolder_list_all(parent)?
            } else {
                vault.vfolder_list(parent)?
            };
            let mut folders = serde_json::to_value(&list).map_err(|e| e.to_string())?;
            if flag("photos") {
                let links = vault.vfolder_links()?;
                for f in folders.as_array_mut().into_iter().flatten() {
                    let own: Vec<String> = f["id"]
                        .as_u64()
                        .and_then(|id| links.get(&id))
                        .into_iter()
                        .flatten()
                        .map(ImageId::hex)
                        .collect();
                    f["photos"] = json!(own);
                }
            }
            Ok((
                json!({ "folder": vault.vfolder_entry(parent)?, "folders": folders }),
                none,
            ))
        }
        CREATE => {
            let parent = folder(&tree, args, "parent", Some(ROOT))?;
            let (made, changes) = vault.create_vfolder(parent, text(args, "name")?)?;
            Ok((json!({ "folder": vault.vfolder_entry(made.id)? }), changes))
        }
        RENAME => {
            let id = folder(&tree, args, "folder", None)?;
            let changes = vault.rename_vfolder(id, text(args, "name")?)?;
            Ok((json!({ "folder": vault.vfolder_entry(id)? }), changes))
        }
        MOVE => {
            let id = folder(&tree, args, "folder", None)?;
            let into = folder(&tree, args, "into", Some(ROOT))?;
            let changes = vault.move_vfolder(id, into)?;
            Ok((json!({ "folder": vault.vfolder_entry(id)? }), changes))
        }
        DELETE => {
            let id = folder(&tree, args, "folder", None)?;
            let unlink = match args.get("photos") {
                None | Some(Value::Null) => false,
                Some(Value::String(s)) if s == "unlink" => true,
                Some(other) => return Err(format!("`photos`: {other} is not \"unlink\"")),
            };
            let changes = vault.delete_vfolder(id, unlink)?;
            Ok((json!({ "deleted": id }), changes))
        }
        ADD | REMOVE => {
            let id = folder(&tree, args, "folder", None)?;
            let list = photos(args)?;
            let changes = if command == ADD {
                vault.add_to_vfolder(id, &list)?
            } else {
                vault.remove_from_vfolder(id, &list)?
            };
            Ok((
                json!({ "folder": vault.vfolder_entry(id)?, "changed": changes.documents.len() }),
                changes,
            ))
        }
        PHOTOS => {
            let id = folder(&tree, args, "folder", Some(ROOT))?;
            let recursive = args
                .get("recursive")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let number = |key: &str, default: usize| {
                args.get(key)
                    .and_then(Value::as_u64)
                    .map_or(default, |n| usize::try_from(n).unwrap_or(usize::MAX))
            };
            let (page, total) =
                vault.vfolder_photos(id, recursive, number("offset", 0), number("limit", PAGE))?;
            let ids: Vec<String> = page.iter().map(ImageId::hex).collect();
            Ok((
                json!({ "folder": id, "recursive": recursive, "images": ids, "total": total }),
                none,
            ))
        }
        other => Err(format!("unknown command `{other}`")),
    }
}
