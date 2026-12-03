//! The Explore trees' shared model: paths split into segments, shared
//! prefixes merged, single-child chains compacted, counts deduplicated.
//!
//! The behaviour follows Visual Studio Code's explorer with its "compact
//! folders" setting
//! (<https://code.visualstudio.com/docs/getstarted/userinterface#_explorer>):
//! a chain of levels that each hold one level below and nothing of their
//! own is drawn as one row, `red_leader / nas / photo`; the chain splits
//! as soon as a level holds two, or holds photos of its own.
//!
//! Each view feeds [`build`] with its entries (a path as segments, its
//! count, what a click on it acts on) and draws the [`PathNode`]s it gets
//! back; the model knows no view.
//!
//! **Forms.** One place may reach the tree under several spellings (the
//! same NAS folder as `red_leader/…` and as `/red_leader/…`). The view
//! normalises them to the same segments and tags each entry with its
//! form: entries of one form count their photos as the source did (each
//! once); where forms meet, the node's count is rebuilt from its children
//! and its own photos, so a folder reached both ways is not counted twice.

use std::collections::BTreeMap;

/// What a view gives the tree: one level, by its segments from the root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathEntry<T> {
    /// Its path, one segment per level (`["red_leader", "nas"]`); empty:
    /// the root.
    pub segments: Vec<String>,
    /// Its spelling (see the module's "Forms"); 0 when there is one.
    pub form: u32,
    /// Its photos, those of the levels below included, each once.
    pub total: u64,
    /// What a click on it acts on; the first entry of a level keeps it.
    pub item: T,
}

/// One level drawn in a row: a row shows one, or several when a chain is
/// compacted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathLevel<T> {
    /// Its segment.
    pub name: String,
    /// Its path from the root.
    pub segments: Vec<String>,
    /// Its count, as the row would show it alone.
    pub total: u64,
    /// What a click on it acts on, when an entry named it.
    pub item: Option<T>,
}

/// A row of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathNode<T> {
    /// The levels the row draws, top first: one, or a compacted chain.
    /// The last is the row's own level, whose children are below it.
    pub chain: Vec<PathLevel<T>>,
    /// Its photos and those below, each once.
    pub total: u64,
    /// The rows below it, by name.
    pub children: Vec<PathNode<T>>,
}

impl<T> PathNode<T> {
    /// Its own level: the last of its chain.
    pub fn level(&self) -> &PathLevel<T> {
        self.chain.last().expect("a row draws a level")
    }

    /// Its path from the root.
    pub fn segments(&self) -> &[String] {
        &self.level().segments
    }

    /// What its row says: its chain's segments, joined by ` / ` as
    /// Visual Studio Code joins a compacted chain.
    pub fn label(&self) -> String {
        self.chain
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>()
            .join(SEPARATOR)
    }

    /// What a click on the row acts on: its own level's item.
    pub fn item(&self) -> Option<&T> {
        self.level().item.as_ref()
    }

    /// What its row says when a view names its levels itself (an album
    /// by its name, not its id): each level's name by `name`, joined as
    /// [`PathNode::label`] joins them.
    pub fn label_by(&self, name: impl Fn(&PathLevel<T>) -> String) -> String {
        self.chain
            .iter()
            .map(name)
            .collect::<Vec<_>>()
            .join(SEPARATOR)
    }

    /// How deep its first level lies: 1 for a row right under the root.
    pub fn depth(&self) -> usize {
        self.chain.first().map_or(0, |l| l.segments.len())
    }
}

/// Between a compacted chain's segments.
pub const SEPARATOR: &str = " / ";

/// The tree: the root's count (every photo, each once) and the rows
/// under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathTree<T> {
    pub total: u64,
    /// The root's own item, when an entry named it.
    pub item: Option<T>,
    pub children: Vec<PathNode<T>>,
}

impl<T> PathTree<T> {
    /// Its rows, at every depth, in the order of `cmp` in place of the
    /// segments' (the newest year first, the album sets before the
    /// albums).
    pub fn sort_by(
        &mut self,
        mut cmp: impl FnMut(&PathNode<T>, &PathNode<T>) -> std::cmp::Ordering,
    ) {
        sort_nodes(&mut self.children, &mut cmp);
    }
}

fn sort_nodes<T>(
    nodes: &mut [PathNode<T>],
    cmp: &mut impl FnMut(&PathNode<T>, &PathNode<T>) -> std::cmp::Ordering,
) {
    nodes.sort_by(|a, b| cmp(a, b));
    for n in nodes {
        sort_nodes(&mut n.children, cmp);
    }
}

/// A level while the tree is built.
struct Trie<T> {
    /// Each form's count here.
    forms: BTreeMap<u32, u64>,
    item: Option<T>,
    children: BTreeMap<String, Trie<T>>,
}

impl<T> Default for Trie<T> {
    fn default() -> Self {
        Self {
            forms: BTreeMap::new(),
            item: None,
            children: BTreeMap::new(),
        }
    }
}

/// A level's counts, once its children's are known.
struct Counted {
    /// Its photos and those below, each once.
    total: u64,
    /// Its photos of its own: in it, none of the levels below.
    own: u64,
    /// The forms met in it and below.
    forms: Vec<u32>,
}

impl<T> Trie<T> {
    fn count(&self, kids: &[Counted]) -> Counted {
        let mut forms: Vec<u32> = self.forms.keys().copied().collect();
        for k in kids {
            forms.extend(&k.forms);
        }
        forms.sort_unstable();
        forms.dedup();
        // Each form's own photos: its count less its children's in the
        // same form. A level named by no entry holds none.
        let own = self
            .forms
            .iter()
            .map(|(form, n)| {
                let below: u64 = self
                    .children
                    .values()
                    .filter_map(|c| c.forms.get(form))
                    .sum();
                n.saturating_sub(below)
            })
            .max()
            .unwrap_or(0);
        let total = match (forms.as_slice(), self.forms.values().next()) {
            // One spelling here and below: the source's count, exact.
            ([_], Some(n)) if self.forms.len() == 1 => *n,
            _ => {
                let rebuilt = kids.iter().map(|k| k.total).sum::<u64>() + own;
                rebuilt.max(self.forms.values().copied().max().unwrap_or(0))
            }
        };
        Counted { total, own, forms }
    }
}

/// The tree of `entries`, its chains compacted when `compact` is set.
/// Levels no entry names (the folders above the first one counted) are
/// made on the way.
pub fn build<T: Clone>(
    entries: impl IntoIterator<Item = PathEntry<T>>,
    compact: bool,
) -> PathTree<T> {
    let mut root: Trie<T> = Trie::default();
    for e in entries {
        let mut at = &mut root;
        for s in &e.segments {
            at = at.children.entry(s.clone()).or_default();
        }
        // Two entries of one form on one level (not expected): the larger.
        let n = at.forms.entry(e.form).or_insert(0);
        *n = (*n).max(e.total);
        if at.item.is_none() {
            at.item = Some(e.item);
        }
    }
    let mut path = Vec::new();
    let (children, counted) = rows(&root, &mut path, compact);
    PathTree {
        total: root.count(&counted).total,
        item: root.item.clone(),
        children,
    }
}

/// The rows under `trie` (at `path`), and each child's counts.
fn rows<T: Clone>(
    trie: &Trie<T>,
    path: &mut Vec<String>,
    compact: bool,
) -> (Vec<PathNode<T>>, Vec<Counted>) {
    let mut out = Vec::new();
    let mut counts = Vec::new();
    for (name, child) in &trie.children {
        path.push(name.clone());
        let (below, below_counts) = rows(child, path, compact);
        let c = child.count(&below_counts);
        let level = PathLevel {
            name: name.clone(),
            segments: path.clone(),
            total: c.total,
            item: child.item.clone(),
        };
        let node = match below.as_slice() {
            // One level below and nothing of its own: one row.
            [_] if compact && c.own == 0 => {
                let mut only = below.into_iter().next().expect("one");
                only.chain.insert(0, level);
                only
            }
            _ => PathNode {
                chain: vec![level],
                total: c.total,
                children: below,
            },
        };
        out.push(node);
        counts.push(c);
        path.pop();
    }
    (out, counts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, form: u32, total: u64) -> PathEntry<String> {
        PathEntry {
            segments: path
                .split('/')
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect(),
            form,
            total,
            item: path.to_string(),
        }
    }

    /// The owner's NAS, as the vault counts it: every folder holding a
    /// photo and the folders above it, `n` photos per `_PANA` folder.
    fn nas(form: u32, prefix: &str, panas: &[(&str, u64)]) -> Vec<PathEntry<String>> {
        let all: u64 = panas.iter().map(|(_, n)| n).sum();
        let mut out: Vec<_> = ["red_leader", "red_leader/nas", "red_leader/nas/photo"]
            .iter()
            .chain(&[
                "red_leader/nas/photo/Japon",
                "red_leader/nas/photo/Japon/DCIM",
            ])
            .map(|p| entry(&format!("{prefix}{p}"), form, all))
            .collect();
        out.extend(panas.iter().map(|(name, n)| {
            entry(
                &format!("{prefix}red_leader/nas/photo/Japon/DCIM/{name}"),
                form,
                *n,
            )
        }));
        out
    }

    fn labels<T>(nodes: &[PathNode<T>]) -> Vec<(String, u64)> {
        nodes.iter().map(|n| (n.label(), n.total)).collect()
    }

    #[test]
    fn one_spelling_merges_prefixes_and_compacts_the_chain_down_to_dcim() {
        let tree = build(
            nas(0, "/", &[("112_PANA", 3), ("113_PANA", 4), ("114_PANA", 5)]),
            true,
        );
        assert_eq!(tree.total, 12);
        assert_eq!(
            labels(&tree.children),
            [("red_leader / nas / photo / Japon / DCIM".to_string(), 12)]
        );
        let dcim = &tree.children[0];
        assert_eq!(dcim.segments().last().map(String::as_str), Some("DCIM"));
        assert_eq!(
            dcim.item().map(String::as_str),
            Some("/red_leader/nas/photo/Japon/DCIM"),
            "a click acts on the chain's last level"
        );
        // Each level of the chain keeps its own path and item.
        assert_eq!(dcim.chain.len(), 5);
        assert_eq!(dcim.chain[2].segments, ["red_leader", "nas", "photo"]);
        assert_eq!(dcim.chain[2].item.as_deref(), Some("/red_leader/nas/photo"));
        assert_eq!(
            labels(&dcim.children),
            [
                ("112_PANA".to_string(), 3),
                ("113_PANA".to_string(), 4),
                ("114_PANA".to_string(), 5)
            ]
        );
    }

    #[test]
    fn the_owner_paths_with_and_without_the_leading_slash_make_one_dcim() {
        // As seen on 2026-12-03: 112 to 115_PANA under one spelling, 115
        // and 116_PANA under the other, 115_PANA's 6 photos in both.
        let mut entries = nas(
            0,
            "",
            &[
                ("112_PANA", 3),
                ("113_PANA", 4),
                ("114_PANA", 5),
                ("115_PANA", 6),
            ],
        );
        entries.extend(nas(1, "/", &[("115_PANA", 6), ("116_PANA", 7)]));
        // Normalised the same way the Physical view does: segments alone.
        let tree = build(entries, true);
        assert_eq!(tree.children.len(), 1, "one red_leader: {tree:#?}");
        let dcim = &tree.children[0];
        assert_eq!(dcim.label(), "red_leader / nas / photo / Japon / DCIM");
        let kids = labels(&dcim.children);
        assert_eq!(
            kids,
            [
                ("112_PANA".to_string(), 3),
                ("113_PANA".to_string(), 4),
                ("114_PANA".to_string(), 5),
                ("115_PANA".to_string(), 6),
                ("116_PANA".to_string(), 7)
            ],
            "one DCIM, five children, 115_PANA once"
        );
        assert_eq!(dcim.total, 25, "3 + 4 + 5 + 6 + 7: 115_PANA counted once");
        assert_eq!(tree.total, 25);
    }

    #[test]
    fn a_chain_splits_at_two_children_or_at_photos_of_its_own() {
        let tree = build(
            [
                entry("/home", 0, 9),
                entry("/home/me", 0, 9),
                // Two photos of its own: the chain stops here.
                entry("/home/me/Pictures", 0, 9),
                entry("/home/me/Pictures/Google Photos", 0, 7),
                entry("/home/me/Pictures/Google Photos/takeout", 0, 7),
                entry("/home/me/Pictures/Google Photos/takeout/2019", 0, 3),
                entry("/home/me/Pictures/Google Photos/takeout/2020", 0, 4),
            ],
            true,
        );
        assert_eq!(
            labels(&tree.children),
            [("home / me / Pictures".to_string(), 9)]
        );
        let pictures = &tree.children[0];
        assert_eq!(
            labels(&pictures.children),
            [("Google Photos / takeout".to_string(), 7)]
        );
        assert_eq!(
            labels(&pictures.children[0].children),
            [("2019".to_string(), 3), ("2020".to_string(), 4)]
        );
    }

    #[test]
    fn uncompacted_each_level_is_a_row() {
        let tree = build([entry("a", 0, 2), entry("a/b", 0, 2)], false);
        assert_eq!(labels(&tree.children), [("a".to_string(), 2)]);
        assert_eq!(labels(&tree.children[0].children), [("b".to_string(), 2)]);
    }

    #[test]
    fn levels_no_entry_names_are_made_and_counted_from_below() {
        let tree = build([entry("a/b/c", 0, 2), entry("a/d", 0, 3)], true);
        assert_eq!(labels(&tree.children), [("a".to_string(), 5)]);
        let a = &tree.children[0];
        assert_eq!(a.item(), None, "no entry named it: no click target");
        assert_eq!(
            labels(&a.children),
            [("b / c".to_string(), 2), ("d".to_string(), 3)]
        );
    }
}
