//! The Library's virtual folders (`docs/design/library.md`, "Virtual
//! folders"): a tree of its own, apart from the disks.
//!
//! The tree starts at one root ([`ROOT`]), the Library itself, which
//! holds every photo. Each folder has a parent, a name unique among its
//! siblings (whatever the case) and a position among them. A photo is
//! linked to any number of folders, as an alias: the link is many to
//! many, and no file is copied. Creating, renaming, moving or deleting a
//! folder, or linking photos to one, changes only the Library's rows,
//! never a file.
//!
//! At import, a photo is linked to the folder that mirrors the one it
//! came from ([`Vault::place_in_vfolder`]), so by default the tree looks
//! like the disk; [`Vault::seed_vfolders`] builds the same tree once for
//! the photos of a library made before virtual folders.
//!
//! Each change answers what it changed as [`Changes`], so the Library's
//! undo takes it back ([`crate::Vault::revert`]) and puts it again
//! ([`crate::Vault::replay`]). A folder's row and a link are carried as
//! [`DocumentChange`]s of two namespaces of their own ([`FOLDERS_NS`],
//! [`LINKS_NS`]), which the undo writes to the tables, never as
//! documents.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::undo::DocumentChange;
use crate::{Changes, ImageId, Store, Vault};

/// A virtual folder's id.
pub type FolderId = u64;

/// The root's id: the Library, holding every photo. It is always there,
/// has no parent and no name, and is never moved, renamed or deleted.
pub const ROOT: FolderId = 1;

/// The namespace a folder's row travels under in [`Changes`] (key: its
/// id; value: the [`VFolder`]).
pub const FOLDERS_NS: &str = "library/vfolders";
/// The namespace a link travels under in [`Changes`] (key:
/// `<folder>:<photo hex>`; value: `true` while linked).
pub const LINKS_NS: &str = "library/vfolders/links";

/// The document of the namespace [`MIGRATED_NS`] saying the tree was
/// built for the photos a library held before virtual folders.
pub const MIGRATED_NS: &str = "library/vfolders/state";
/// The key of that document.
pub const MIGRATED: &str = "seeded";

/// One virtual folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VFolder {
    pub id: FolderId,
    /// None for the root only.
    pub parent: Option<FolderId>,
    pub name: String,
    /// Its place among its siblings, smallest first.
    pub position: i64,
}

impl VFolder {
    /// The root's row.
    pub fn root() -> VFolder {
        VFolder {
            id: ROOT,
            parent: None,
            name: String::new(),
            position: 0,
        }
    }
}

/// A folder as `library.vfolder.list` shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FolderEntry {
    #[serde(flatten)]
    pub folder: VFolder,
    /// Its path from the root, `/`-separated (empty: the root).
    pub path: String,
    /// The photos linked to it.
    pub direct: usize,
    /// The photos linked to it or a folder below it, each once.
    pub recursive: usize,
    /// How many folders it holds.
    pub children: usize,
}

/// A virtual path's names: `/`-separated, blanks trimmed, empty ones
/// dropped (empty: the root).
pub fn path_names(path: &str) -> Vec<String> {
    path.split(['/', '\\'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// A folder name, checked: not blank, no `/`.
fn folder_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a folder needs a name".into());
    }
    if name.contains(['/', '\\']) {
        return Err(format!("a folder name has no `/`: “{name}”"));
    }
    Ok(name.to_string())
}

/// The tree as read once: folders by id, children by parent.
pub struct Tree {
    pub folders: BTreeMap<FolderId, VFolder>,
    children: BTreeMap<FolderId, Vec<FolderId>>,
}

impl Tree {
    pub fn new(all: Vec<VFolder>) -> Tree {
        let mut folders: BTreeMap<FolderId, VFolder> = all.into_iter().map(|f| (f.id, f)).collect();
        folders.entry(ROOT).or_insert_with(VFolder::root);
        let mut children: BTreeMap<FolderId, Vec<FolderId>> = BTreeMap::new();
        for f in folders.values() {
            if let Some(p) = f.parent {
                children.entry(p).or_default().push(f.id);
            }
        }
        for list in children.values_mut() {
            list.sort_by(|a, b| {
                let (fa, fb) = (&folders[a], &folders[b]);
                (fa.position, crate::fields::fold_case(&fa.name), fa.id).cmp(&(
                    fb.position,
                    crate::fields::fold_case(&fb.name),
                    fb.id,
                ))
            });
        }
        Tree { folders, children }
    }

    /// A folder's children, in their order.
    pub fn children(&self, id: FolderId) -> &[FolderId] {
        self.children.get(&id).map_or(&[], Vec::as_slice)
    }

    /// The child of `parent` named `name`, whatever the case.
    pub fn child(&self, parent: FolderId, name: &str) -> Option<FolderId> {
        let folded = crate::fields::fold_case(name);
        self.children(parent)
            .iter()
            .copied()
            .find(|c| crate::fields::fold_case(&self.folders[c].name) == folded)
    }

    /// The folder at a virtual path, if it is there.
    pub fn at(&self, path: &str) -> Option<FolderId> {
        path_names(path)
            .iter()
            .try_fold(ROOT, |at, name| self.child(at, name))
    }

    /// A folder's path from the root.
    pub fn path(&self, id: FolderId) -> String {
        let mut names = Vec::new();
        let mut at = Some(id);
        while let Some(f) = at.and_then(|a| self.folders.get(&a)) {
            if f.parent.is_none() {
                break;
            }
            names.push(f.name.clone());
            at = f.parent;
        }
        names.reverse();
        names.join("/")
    }

    /// A folder and every folder below it.
    pub fn subtree(&self, id: FolderId) -> Vec<FolderId> {
        let mut out = vec![id];
        let mut i = 0;
        while i < out.len() {
            out.extend_from_slice(self.children(out[i]));
            i += 1;
        }
        out
    }

    /// The next free id.
    fn next_id(&self) -> FolderId {
        self.folders.keys().max().copied().unwrap_or(ROOT) + 1
    }

    /// The position after a parent's last child.
    fn next_position(&self, parent: FolderId) -> i64 {
        self.children(parent)
            .iter()
            .map(|c| self.folders[c].position)
            .max()
            .map_or(0, |p| p + 1)
    }
}

/// The photos linked to each folder.
fn links_by_folder(links: Vec<(FolderId, ImageId)>) -> BTreeMap<FolderId, BTreeSet<ImageId>> {
    let mut out: BTreeMap<FolderId, BTreeSet<ImageId>> = BTreeMap::new();
    for (f, p) in links {
        out.entry(f).or_default().insert(p);
    }
    out
}

/// The photos selected by a virtual folder condition: linked to the
/// folder at `path` (`recursive`: or to one below it). An unknown path
/// selects none. What both stores read a `vfolder` rule with.
pub fn photos_at<S: Store + ?Sized>(
    store: &S,
    path: &str,
    recursive: bool,
) -> Result<BTreeSet<ImageId>, String> {
    let tree = Tree::new(store.vfolders()?);
    let Some(at) = tree.at(path) else {
        return Ok(BTreeSet::new());
    };
    let wanted: BTreeSet<FolderId> = if recursive {
        tree.subtree(at).into_iter().collect()
    } else {
        BTreeSet::from([at])
    };
    Ok(store
        .vfolder_links()?
        .into_iter()
        .filter(|(f, _)| wanted.contains(f))
        .map(|(_, p)| p)
        .collect())
}

fn link_key(folder: FolderId, photo: &ImageId) -> String {
    format!("{folder}:{}", photo.hex())
}

fn parse_link_key(key: &str) -> Result<(FolderId, ImageId), String> {
    let (f, p) = key
        .split_once(':')
        .ok_or_else(|| format!("`{key}` is no link"))?;
    let f = f.parse().map_err(|_| format!("`{key}` is no link"))?;
    Ok((
        f,
        ImageId::from_hex(p).map_err(|e| format!("`{key}`: {e}"))?,
    ))
}

/// Whether a namespace of [`Changes`] is one of the tables', not a
/// document's.
pub fn is_table(ns: &str) -> bool {
    ns == FOLDERS_NS || ns == LINKS_NS
}

/// What a change of [`FOLDERS_NS`] or [`LINKS_NS`] reads now.
pub(crate) fn current<S: Store + ?Sized>(
    store: &S,
    ns: &str,
    key: &str,
) -> Result<Option<Value>, String> {
    if ns == FOLDERS_NS {
        let id: FolderId = key.parse().map_err(|_| format!("`{key}` is no folder"))?;
        return Ok(store
            .vfolders()?
            .into_iter()
            .find(|f| f.id == id)
            .map(|f| json!(f)));
    }
    let (f, p) = parse_link_key(key)?;
    Ok(store
        .vfolder_links()?
        .contains(&(f, p))
        .then_some(json!(true)))
}

/// Writes a change of [`FOLDERS_NS`] or [`LINKS_NS`].
pub(crate) fn write<S: Store + ?Sized>(
    store: &mut S,
    ns: &str,
    key: &str,
    value: Option<&Value>,
) -> Result<(), String> {
    if ns == FOLDERS_NS {
        let id: FolderId = key.parse().map_err(|_| format!("`{key}` is no folder"))?;
        return match value {
            Some(v) => {
                let f: VFolder = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
                store.put_vfolder(&f)?;
                // An undone deletion, not yet published: the same folder.
                crate::shared::restore_folder_key(store, f.id)
            }
            None => {
                crate::shared::retire_folder_key(store, id)?;
                store.remove_vfolder(id).map(|_| ())
            }
        };
    }
    let (f, p) = parse_link_key(key)?;
    match value {
        Some(_) => store.link_vfolder(f, &p).map(|_| ()),
        None => store.unlink_vfolder(f, &p).map(|_| ()),
    }
}

/// The order an undo writes table changes in, so a parent is there
/// before its child and a folder before its links: unlinks first (before
/// the images move), then, after the images, folders put (in the step's
/// order), links made, and folders removed (children first).
pub(crate) fn walk_order(
    documents: &[DocumentChange],
    forward: bool,
) -> (Vec<&DocumentChange>, Vec<&DocumentChange>) {
    let to = |d: &DocumentChange| {
        if forward {
            d.after.is_some()
        } else {
            d.before.is_some()
        }
    };
    let table = |d: &&DocumentChange| is_table(&d.ns);
    let unlinks: Vec<&DocumentChange> = documents
        .iter()
        .filter(table)
        .filter(|d| d.ns == LINKS_NS && !to(d))
        .collect();
    // A step records a parent before its child and a child's removal
    // before its parent's: undone, both go the other way round.
    let mut after: Vec<&DocumentChange> = documents
        .iter()
        .filter(table)
        .filter(|d| d.ns == FOLDERS_NS && to(d))
        .collect();
    if !forward {
        after.reverse();
    }
    after.extend(
        documents
            .iter()
            .filter(table)
            .filter(|d| d.ns == LINKS_NS && to(d)),
    );
    let mut removed: Vec<&DocumentChange> = documents
        .iter()
        .filter(table)
        .filter(|d| d.ns == FOLDERS_NS && !to(d))
        .collect();
    if !forward {
        removed.reverse();
    }
    after.extend(removed);
    (unlinks, after)
}

/// Writes a folder's row and records it.
fn put<S: Store + ?Sized>(
    store: &mut S,
    changes: &mut Changes,
    before: Option<VFolder>,
    after: Option<VFolder>,
) -> Result<(), String> {
    let id = before.as_ref().or(after.as_ref()).map_or(ROOT, |f| f.id);
    if before == after {
        return Ok(());
    }
    match &after {
        Some(f) => store.put_vfolder(f)?,
        None => {
            // A deleted folder's global key is never handed to another.
            crate::shared::retire_folder_key(store, id)?;
            store.remove_vfolder(id)?;
        }
    }
    changes.documents.push(DocumentChange {
        ns: FOLDERS_NS.into(),
        key: id.to_string(),
        before: before.map(|f| json!(f)),
        after: after.map(|f| json!(f)),
    });
    Ok(())
}

/// Links or unlinks a photo and records it, when it changes.
fn link<S: Store + ?Sized>(
    store: &mut S,
    changes: &mut Changes,
    folder: FolderId,
    photo: &ImageId,
    on: bool,
) -> Result<bool, String> {
    let changed = if on {
        store.link_vfolder(folder, photo)?
    } else {
        store.unlink_vfolder(folder, photo)?
    };
    if changed {
        changes.documents.push(DocumentChange {
            ns: LINKS_NS.into(),
            key: link_key(folder, photo),
            before: (!on).then_some(json!(true)),
            after: on.then_some(json!(true)),
        });
    }
    Ok(changed)
}

/// Creates the folders of `names` below `from` that are not there yet.
fn ensure_path<S: Store + ?Sized>(
    store: &mut S,
    tree: &mut Tree,
    names: &[String],
    changes: &mut Changes,
) -> Result<FolderId, String> {
    let mut at = ROOT;
    for name in names {
        at = if let Some(c) = tree.child(at, name) {
            c
        } else {
            let f = VFolder {
                id: tree.next_id(),
                parent: Some(at),
                name: folder_name(name)?,
                position: tree.next_position(at),
            };
            let id = f.id;
            put(store, changes, None, Some(f.clone()))?;
            let mut all: Vec<VFolder> = tree.folders.values().cloned().collect();
            all.push(f);
            *tree = Tree::new(all);
            id
        };
    }
    Ok(at)
}

fn folder_of(tree: &Tree, id: FolderId) -> Result<&VFolder, String> {
    tree.folders
        .get(&id)
        .ok_or_else(|| format!("no virtual folder {id}"))
}

impl<S: Store> Vault<S> {
    /// Every virtual folder, the root first, by id.
    pub fn vfolder_tree(&self) -> Result<Tree, String> {
        self.read(|store| Ok(Tree::new(store.vfolders()?)))
    }

    /// The folders in `parent`, in their order, each with its counts.
    pub fn vfolder_list(&self, parent: FolderId) -> Result<Vec<FolderEntry>, String> {
        self.read(|store| {
            let tree = Tree::new(store.vfolders()?);
            folder_of(&tree, parent)?;
            let links = links_by_folder(store.vfolder_links()?);
            Ok(tree
                .children(parent)
                .iter()
                .map(|&id| entry(&tree, &links, id))
                .collect())
        })
    }

    /// Every folder below `parent` (not itself), each before the folders
    /// it holds and after its elder siblings', with its counts: the whole
    /// tree in one read, as an explorer shows it.
    pub fn vfolder_list_all(&self, parent: FolderId) -> Result<Vec<FolderEntry>, String> {
        self.read(|store| {
            let tree = Tree::new(store.vfolders()?);
            folder_of(&tree, parent)?;
            let links = links_by_folder(store.vfolder_links()?);
            let mut out = Vec::new();
            let mut stack: Vec<FolderId> = tree.children(parent).iter().rev().copied().collect();
            while let Some(id) = stack.pop() {
                out.push(entry(&tree, &links, id));
                stack.extend(tree.children(id).iter().rev());
            }
            Ok(out)
        })
    }

    /// Every folder's own photos (not those of the folders below it), by
    /// folder id: what an explorer reads the photos' presence through.
    pub fn vfolder_links(&self) -> Result<BTreeMap<FolderId, BTreeSet<ImageId>>, String> {
        self.read(|store| Ok(links_by_folder(store.vfolder_links()?)))
    }

    /// One folder with its counts.
    pub fn vfolder_entry(&self, id: FolderId) -> Result<FolderEntry, String> {
        self.read(|store| {
            let tree = Tree::new(store.vfolders()?);
            folder_of(&tree, id)?;
            let links = links_by_folder(store.vfolder_links()?);
            Ok(entry(&tree, &links, id))
        })
    }

    /// The photos of a folder (`recursive`: and of the folders below it,
    /// each once), by id, from `offset`, at most `limit`; and how many
    /// there are in all.
    pub fn vfolder_photos(
        &self,
        id: FolderId,
        recursive: bool,
        offset: usize,
        limit: usize,
    ) -> Result<(Vec<ImageId>, usize), String> {
        self.read(|store| {
            let tree = Tree::new(store.vfolders()?);
            folder_of(&tree, id)?;
            let links = links_by_folder(store.vfolder_links()?);
            let all = photos_below(&tree, &links, id, recursive);
            let total = all.len();
            Ok((all.into_iter().skip(offset).take(limit).collect(), total))
        })
    }

    /// The folders a photo is linked to, by id.
    pub fn vfolders_of(&self, photo: &ImageId) -> Result<Vec<FolderId>, String> {
        self.read(|store| {
            Ok(store
                .vfolder_links()?
                .into_iter()
                .filter(|(_, p)| p == photo)
                .map(|(f, _)| f)
                .collect())
        })
    }

    /// Makes a folder named `name` in `parent`, after its last child. A
    /// name a sibling has (whatever the case) is refused.
    pub fn create_vfolder(
        &self,
        parent: FolderId,
        name: &str,
    ) -> Result<(VFolder, Changes), String> {
        let name = folder_name(name)?;
        self.transaction(|store| {
            let tree = Tree::new(store.vfolders()?);
            folder_of(&tree, parent)?;
            if tree.child(parent, &name).is_some() {
                return Err(format!("“{name}” is already in that folder"));
            }
            let f = VFolder {
                id: tree.next_id(),
                parent: Some(parent),
                name,
                position: tree.next_position(parent),
            };
            let mut changes = Changes::default();
            put(store, &mut changes, None, Some(f.clone()))?;
            Ok((f, changes))
        })
    }

    /// Renames a folder; the same name again changes nothing.
    pub fn rename_vfolder(&self, id: FolderId, name: &str) -> Result<Changes, String> {
        let name = folder_name(name)?;
        self.transaction(|store| {
            let tree = Tree::new(store.vfolders()?);
            if id == ROOT {
                return Err("the Library's root is not renamed".into());
            }
            let before = folder_of(&tree, id)?.clone();
            let parent = before.parent.unwrap_or(ROOT);
            if tree.child(parent, &name).is_some_and(|c| c != id) {
                return Err(format!("“{name}” is already in that folder"));
            }
            let mut after = before.clone();
            after.name = name;
            let mut changes = Changes::default();
            put(store, &mut changes, Some(before), Some(after))?;
            Ok(changes)
        })
    }

    /// Moves a folder, with what it holds, into `parent`, after its last
    /// child. Refused for the root, into itself or a folder below it (a
    /// cycle), or where a sibling has its name. The same place again
    /// changes nothing.
    pub fn move_vfolder(&self, id: FolderId, parent: FolderId) -> Result<Changes, String> {
        self.transaction(|store| {
            let tree = Tree::new(store.vfolders()?);
            if id == ROOT {
                return Err("the Library's root is not moved".into());
            }
            let before = folder_of(&tree, id)?.clone();
            folder_of(&tree, parent)?;
            if tree.subtree(id).contains(&parent) {
                return Err(format!(
                    "“{}” cannot go into itself or a folder below it",
                    tree.path(id)
                ));
            }
            let mut changes = Changes::default();
            if before.parent == Some(parent) {
                return Ok(changes);
            }
            if tree.child(parent, &before.name).is_some() {
                return Err(format!("“{}” is already in that folder", before.name));
            }
            let mut after = before.clone();
            after.parent = Some(parent);
            after.position = tree.next_position(parent);
            put(store, &mut changes, Some(before), Some(after))?;
            Ok(changes)
        })
    }

    /// Deletes a folder holding no folder. Its photos are only unlinked,
    /// and only with `unlink`: else a folder holding photos is refused.
    /// No file is touched; a photo stays in the Library.
    pub fn delete_vfolder(&self, id: FolderId, unlink: bool) -> Result<Changes, String> {
        self.transaction(|store| {
            let tree = Tree::new(store.vfolders()?);
            if id == ROOT {
                return Err("the Library's root is not deleted".into());
            }
            let before = folder_of(&tree, id)?.clone();
            if !tree.children(id).is_empty() {
                return Err(format!("“{}” holds folders", tree.path(id)));
            }
            let photos: Vec<ImageId> = store
                .vfolder_links()?
                .into_iter()
                .filter(|(f, _)| *f == id)
                .map(|(_, p)| p)
                .collect();
            if !photos.is_empty() && !unlink {
                return Err(format!(
                    "“{}” holds {} photos: unlink them to delete it",
                    tree.path(id),
                    photos.len()
                ));
            }
            let mut changes = Changes::default();
            for p in &photos {
                link(store, &mut changes, id, p, false)?;
            }
            put(store, &mut changes, Some(before), None)?;
            Ok(changes)
        })
    }

    /// Links photos to a folder, as aliases: a photo already there stays.
    pub fn add_to_vfolder(&self, id: FolderId, photos: &[ImageId]) -> Result<Changes, String> {
        self.change_links(id, photos, true)
    }

    /// Unlinks photos from a folder (they stay in the Library and in the
    /// other folders they are linked to).
    pub fn remove_from_vfolder(&self, id: FolderId, photos: &[ImageId]) -> Result<Changes, String> {
        self.change_links(id, photos, false)
    }

    fn change_links(&self, id: FolderId, photos: &[ImageId], on: bool) -> Result<Changes, String> {
        self.transaction(|store| {
            let tree = Tree::new(store.vfolders()?);
            folder_of(&tree, id)?;
            let mut changes = Changes::default();
            for p in photos {
                link(store, &mut changes, id, p, on)?;
            }
            Ok(changes)
        })
    }

    /// Links photos to the folder at `names` below the root, making the
    /// folders missing on the way: what an import does with the folder a
    /// photo came from.
    pub fn place_in_vfolder(
        &self,
        names: &[String],
        photos: &[ImageId],
    ) -> Result<Changes, String> {
        self.transaction(|store| {
            let mut tree = Tree::new(store.vfolders()?);
            let mut changes = Changes::default();
            let at = ensure_path(store, &mut tree, names, &mut changes)?;
            for p in photos {
                link(store, &mut changes, at, p, true)?;
            }
            Ok(changes)
        })
    }

    /// Builds the tree for the photos of a library made before virtual
    /// folders, once: each photo with no link yet is linked to the
    /// folder `place` names for it (none: the root), the folders
    /// made as needed. Marked done in [`MIGRATED_NS`]; run again, it does
    /// nothing. How many photos it linked.
    pub fn seed_vfolders(
        &self,
        place: impl Fn(&ImageId) -> Result<Option<Vec<String>>, String>,
    ) -> Result<usize, String> {
        if self
            .read(|store| store.document(MIGRATED_NS, MIGRATED))?
            .is_some()
        {
            return Ok(0);
        }
        let linked: BTreeSet<ImageId> = self
            .read(super::Store::vfolder_links)?
            .into_iter()
            .map(|(_, p)| p)
            .collect();
        let mut by_path: BTreeMap<Vec<String>, Vec<ImageId>> = BTreeMap::new();
        for image in self.images()? {
            if linked.contains(&image.id) {
                continue;
            }
            let names = place(&image.id)?.unwrap_or_default();
            by_path.entry(names).or_default().push(image.id);
        }
        let mut count = 0;
        self.transaction(|store| {
            let mut tree = Tree::new(store.vfolders()?);
            let mut changes = Changes::default();
            for (names, photos) in &by_path {
                let at = ensure_path(store, &mut tree, names, &mut changes)?;
                for p in photos {
                    if link(store, &mut changes, at, p, true)? {
                        count += 1;
                    }
                }
            }
            store.set_document(MIGRATED_NS, MIGRATED, Some(&json!({ "linked": count })))
        })?;
        Ok(count)
    }
}

fn photos_below(
    tree: &Tree,
    links: &BTreeMap<FolderId, BTreeSet<ImageId>>,
    id: FolderId,
    recursive: bool,
) -> BTreeSet<ImageId> {
    let folders = if recursive {
        tree.subtree(id)
    } else {
        vec![id]
    };
    folders
        .iter()
        .filter_map(|f| links.get(f))
        .flatten()
        .copied()
        .collect()
}

fn entry(tree: &Tree, links: &BTreeMap<FolderId, BTreeSet<ImageId>>, id: FolderId) -> FolderEntry {
    FolderEntry {
        folder: tree.folders[&id].clone(),
        path: tree.path(id),
        direct: links.get(&id).map_or(0, BTreeSet::len),
        recursive: photos_below(tree, links, id, true).len(),
        children: tree.children(id).len(),
    }
}
