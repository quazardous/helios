//! The `folder:` key's readable forms: what a person types and reads in
//! place of a folder's stored key ([`helios_vault::Place`]), which on
//! another node is `helios-node:<vault id>/<volume>/<path>`.
//!
//! `folder:` takes several forms, all naming the same folder:
//!
//! - a node's name and a path on it: `cloudy:/red_leader/nas/photo/Japon`,
//!   or `cloudy:…/Japon/DCIM` (`...` too) for "a folder of cloudy ending
//!   with these";
//! - a path's end, `Japon/DCIM/112_PANA`, matched against the folders
//!   known: when several end so, the term takes them all and the
//!   completion list offers each, named with its node or disk;
//! - a path on this computer, `/media/card/DCIM` or `"~/My photos"`
//!   (quoted when it holds a space);
//! - the stored key itself, as saved scopes and agents hold it.
//!
//! The known folders are the tree service's ([`super::NodeTree`]): nothing
//! here reads the vault, so completion runs at each keystroke for free.
//! The query takes the stored keys ([`FolderPlaces::canonical_text`]);
//! Explore and the completion list write the shortest readable form that
//! names one folder ([`FolderPlaces::readable`]), and a chip says the
//! folder as its node and its path's last levels ([`FolderPlaces::chip`]),
//! never the node's key. A node renamed keeps working: its name is
//! looked up when a term is read and when one is written, and a form
//! whose node name is no longer known falls back to the path's end.

use std::collections::HashMap;

use helios_vault::Place;

use super::{FolderNode, NodeTree};

/// What a written form puts for "the folders above", in a node's path
/// (`cloudy:…/Japon/DCIM`). `...` reads the same.
pub const ELLIPSIS: &str = "…";

/// The key a `folder:` term no folder answers is read as: a node that
/// does not exist, so the term matches no photo (rather than the whole
/// search falling back to words).
const NO_FOLDER: &str = "helios-node:none/node:none/";

/// The stand-in a readable value takes while the vault's grammar reads
/// the text (it takes only stored keys and absolute paths), its index
/// after it ([`mask`]).
const MASK: &str = "/__helios_folder_";

/// A folder of the tree: its place, its keys (one folder may be counted
/// under several spellings) and its photos.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KnownFolder {
    /// Its stored keys, the tree's own first.
    pub keys: Vec<String>,
    /// The vault id of the node it is on; `None` for this computer.
    pub node: Option<String>,
    /// Its path's levels: absolute on its node or inside its volume.
    pub segments: Vec<String>,
    /// The disk it is on, by its name; empty when the tree names none.
    pub disk: String,
    /// The photos here or below.
    pub count: u64,
    /// The folder holding it, when the tree has one.
    pub parent: Option<usize>,
}

/// A completion the list offers for a `folder:` value being typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// The value it writes after `folder:` (unquoted).
    pub value: String,
    /// What the row shows: the place's levels, its node or disk first.
    pub levels: Vec<String>,
    /// The photos there.
    pub count: u64,
    /// More levels may follow it (a node or a folder written with a
    /// trailing `/`).
    pub open: bool,
}

/// The folders the tree service knows, with their nodes, read for the
/// `folder:` key's forms.
#[derive(Clone, Debug, Default)]
pub struct FolderPlaces {
    folders: Vec<KnownFolder>,
    /// The other nodes, by vault id: their names.
    nodes: Vec<(String, String)>,
    by_key: HashMap<String, usize>,
    by_place: HashMap<(Option<String>, Vec<String>), usize>,
}

/// A path's levels, cut at `/` (and `\` on this computer's Windows
/// paths), the empty ones dropped.
fn levels(path: &str) -> Vec<String> {
    path.split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// `~` and `~/…` made this user's home folder.
fn expand_home(path: &str) -> String {
    let home = || std::env::home_dir().map(|h| h.to_string_lossy().into_owned());
    match path.strip_prefix('~') {
        Some("") => home().unwrap_or_else(|| path.to_string()),
        Some(rest) if rest.starts_with(['/', '\\']) => {
            home().map_or_else(|| path.to_string(), |h| format!("{h}{rest}"))
        }
        _ => path.to_string(),
    }
}

/// Whether a value is a path of this computer: absolute, or from `~`.
fn is_local_path(value: &str) -> bool {
    value.starts_with('/') || value.starts_with('~') || std::path::Path::new(value).is_absolute()
}

/// A path's end after `…/` or `.../`, when it starts so.
fn after_ellipsis(path: &str) -> Option<&str> {
    path.strip_prefix(ELLIPSIS)
        .or_else(|| path.strip_prefix("..."))
        .map(|rest| rest.trim_start_matches('/'))
}

impl FolderPlaces {
    /// The folders of the tree service's tree, with the nodes' names
    /// (`nodes`: those the library knows, a node with no folder
    /// included).
    pub fn of(tree: &[NodeTree], nodes: &HashMap<String, super::NodeNote>) -> Self {
        let mut out = FolderPlaces::default();
        for node in tree {
            if let Some(id) = &node.node {
                let name = nodes
                    .get(id)
                    .map_or(node.name.as_str(), |n| n.name.as_str());
                out.add_node(id, name);
            }
            for volume in &node.volumes {
                for folder in &volume.folders {
                    out.walk(node.node.as_ref(), &volume.name, folder, None);
                }
            }
        }
        for (id, note) in nodes {
            out.add_node(id, &note.name);
        }
        out
    }

    fn add_node(&mut self, id: &str, name: &str) {
        if !name.is_empty() && !self.nodes.iter().any(|(n, _)| n == id) {
            self.nodes.push((id.to_string(), name.to_string()));
        }
    }

    /// A folder and the levels its row draws, then those below it.
    fn walk(&mut self, node: Option<&String>, disk: &str, f: &FolderNode, parent: Option<usize>) {
        let mut chain: Vec<&str> = f.chain.iter().map(|(_, k)| k.as_str()).collect();
        if chain.last() != Some(&f.path.as_str()) {
            chain.push(&f.path);
        }
        let mut parent = parent;
        for key in chain {
            parent = Some(self.add(node, disk, key, f.count, parent));
        }
        for child in &f.children {
            self.walk(node, disk, child, parent);
        }
    }

    fn add(
        &mut self,
        node: Option<&String>,
        disk: &str,
        key: &str,
        count: u64,
        parent: Option<usize>,
    ) -> usize {
        if let Some(&i) = self.by_key.get(key) {
            return i;
        }
        let segments = levels(&Place::parse(key).path);
        let place = (node.cloned(), segments.clone());
        let i = if let Some(&i) = self.by_place.get(&place) {
            let f = &mut self.folders[i];
            f.keys.push(key.to_string());
            f.count = f.count.max(count);
            i
        } else {
            self.folders.push(KnownFolder {
                keys: vec![key.to_string()],
                node: node.cloned(),
                segments,
                disk: disk.to_string(),
                count,
                parent,
            });
            let i = self.folders.len() - 1;
            self.by_place.insert(place, i);
            i
        };
        self.by_key.insert(key.to_string(), i);
        i
    }

    /// Every folder known.
    pub fn folders(&self) -> &[KnownFolder] {
        &self.folders
    }

    /// The name of node `id`, when known.
    pub fn node_name(&self, id: &str) -> Option<&str> {
        self.nodes
            .iter()
            .find(|(n, _)| n == id)
            .map(|(_, name)| name.as_str())
    }

    /// The vault id of the node named `name` (case ignored).
    fn node_named(&self, name: &str) -> Option<&str> {
        self.nodes
            .iter()
            .find(|(_, n)| n.to_lowercase() == name.to_lowercase())
            .map(|(id, _)| id.as_str())
    }

    /// The folders of node `node` (`None`: this computer).
    fn on(&self, node: Option<&str>) -> Vec<usize> {
        self.folders
            .iter()
            .enumerate()
            .filter(|(_, f)| f.node.as_deref() == node)
            .map(|(i, _)| i)
            .collect()
    }

    /// Those of `within` whose path ends with `end`; case ignored when
    /// none matches it exactly.
    fn ending(&self, end: &[String], within: &[usize]) -> Vec<usize> {
        if end.is_empty() {
            return Vec::new();
        }
        let exact: Vec<usize> = within
            .iter()
            .copied()
            .filter(|&i| self.folders[i].segments.ends_with(end))
            .collect();
        if !exact.is_empty() {
            return exact;
        }
        let lower: Vec<String> = end.iter().map(|s| s.to_lowercase()).collect();
        within
            .iter()
            .copied()
            .filter(|&i| {
                let s = &self.folders[i].segments;
                s.len() >= lower.len()
                    && s[s.len() - lower.len()..]
                        .iter()
                        .zip(&lower)
                        .all(|(a, b)| a.to_lowercase() == *b)
            })
            .collect()
    }

    /// Those of `within` at exactly `path` (its levels).
    fn at(&self, path: &[String], within: &[usize]) -> Vec<usize> {
        within
            .iter()
            .copied()
            .filter(|&i| self.folders[i].segments == path)
            .collect()
    }

    /// The folders known a `folder:` value names, in the tree's order:
    /// one for a value naming one, several for a path's end several
    /// folders share, none for a value naming none known (a stored key
    /// or a path of this computer not in the tree included).
    pub fn matches(&self, value: &str) -> Vec<usize> {
        let value = value.trim();
        let value = if value.len() > 1 {
            value.trim_end_matches(['/', '\\'])
        } else {
            value
        };
        if value.is_empty() {
            return Vec::new();
        }
        if value.starts_with(helios_core::place::REMOTE) {
            return self.by_key.get(value).copied().into_iter().collect();
        }
        if is_local_path(value) {
            let local = self.on(None);
            return self.at(&levels(&expand_home(value)), &local);
        }
        if let Some((name, path)) = value.split_once(':') {
            if let Some(id) = self.node_named(name) {
                let within = self.on(Some(id));
                return self.on_node(path, &within);
            }
            // A node renamed since the term was written, or not known
            // yet: its path's end, on any other node.
            let remote: Vec<usize> = (0..self.folders.len())
                .filter(|&i| self.folders[i].node.is_some())
                .collect();
            let path = after_ellipsis(path).unwrap_or(path);
            return self.ending(&levels(path), &remote);
        }
        let all: Vec<usize> = (0..self.folders.len()).collect();
        self.ending(&levels(after_ellipsis(value).unwrap_or(value)), &all)
    }

    /// The folders of a node a path names there: `…/end` any one ending
    /// so, `/a/b` the one at that path, `a/b` the one there, else those
    /// ending so.
    fn on_node(&self, path: &str, within: &[usize]) -> Vec<usize> {
        if let Some(end) = after_ellipsis(path) {
            return self.ending(&levels(end), within);
        }
        let at = self.at(&levels(path), within);
        if at.is_empty() && !path.starts_with('/') {
            return self.ending(&levels(path), within);
        }
        at
    }

    /// The stored keys a `folder:` value stands for: itself when it is
    /// one (or a path of this computer, `~` made the home folder), else
    /// every key of the folders it names; none when it names none.
    pub fn resolve(&self, value: &str) -> Vec<String> {
        let value = value.trim();
        if value.starts_with(helios_core::place::REMOTE) {
            return vec![value.to_string()];
        }
        if is_local_path(value) {
            return vec![expand_home(value)];
        }
        let mut keys: Vec<String> = Vec::new();
        let found = self.matches(value);
        if found.is_empty()
            && let Some((name, path)) = value.split_once(':')
            && let Some(id) = self.node_named(name)
            && path.starts_with('/')
        {
            // A folder of a node's own disk the tree does not hold (yet).
            let path = format!("/{}", levels(path).join("/"));
            return vec![Place::remote(id, None, path).key()];
        }
        for i in found {
            for k in &self.folders[i].keys {
                if !keys.contains(k) {
                    keys.push(k.clone());
                }
            }
        }
        keys
    }

    /// The one stored key a `folder:` value stands for: the first of
    /// [`Self::resolve`]'s.
    pub fn key_of(&self, value: &str) -> Option<String> {
        self.resolve(value).into_iter().next()
    }

    /// The shortest readable form naming the folder of `key` alone: on
    /// this computer its path; on another node its name and the fewest
    /// last levels no other folder of that node ends with
    /// (`cloudy:…/DCIM/112_PANA`), else its whole path
    /// (`cloudy:/red_leader/nas`). The key itself when its node has no
    /// name known, or when no form names it alone.
    pub fn readable(&self, key: &str) -> String {
        let place = Place::parse(key);
        let Some(node) = &place.node else {
            return key.to_string();
        };
        let Some(name) = self.node_name(node) else {
            return key.to_string();
        };
        let segments = levels(&place.path);
        let Some(&i) = self.by_key.get(key) else {
            // Not in the tree yet: on the node's own disk, its name and
            // the path there (read back as this key, [`Self::resolve`]);
            // on a volume, the key until the tree names the volume's
            // folders.
            return if place.volume.is_none() && place.path.starts_with('/') {
                format!("{name}:/{}", segments.join("/"))
            } else {
                key.to_string()
            };
        };
        let own = &self.folders[i].segments;
        for k in 1..own.len() {
            let form = format!("{name}:{ELLIPSIS}/{}", own[own.len() - k..].join("/"));
            if self.matches(&form) == [i] {
                return form;
            }
        }
        let whole = format!("{name}:/{}", own.join("/"));
        if self.matches(&whole) == [i] {
            whole
        } else {
            key.to_string()
        }
    }

    /// What a chip says of a `folder:` value: its node's name (`unnamed`
    /// for a node of no known name), then the levels its readable form
    /// shows (`cloudy › Japon › DCIM › 112_PANA`); on this computer its
    /// path. Never a node's key.
    pub fn chip(&self, value: &str, unnamed: &str) -> Vec<String> {
        let key = self.key_of(value).unwrap_or_else(|| value.to_string());
        let place = Place::parse(&key);
        let Some(node) = &place.node else {
            // This computer's folder: its path, as readable as it is; a
            // value no folder answers: as typed.
            return vec![if is_local_path(&key) {
                key
            } else {
                value.to_string()
            }];
        };
        let name = self.node_name(node).unwrap_or(unnamed).to_string();
        let readable = self.readable(&key);
        let path = match readable.split_once(':') {
            Some((_, rest)) if !readable.starts_with(helios_core::place::REMOTE) => {
                after_ellipsis(rest).unwrap_or(rest).to_string()
            }
            _ => place.path.clone(),
        };
        std::iter::once(name).chain(levels(&path)).collect()
    }

    /// The levels a completion row names a folder by: its node's name or
    /// its disk's, then its path.
    fn named(&self, i: usize, unnamed: &str) -> Vec<String> {
        let f = &self.folders[i];
        let head = match &f.node {
            Some(id) => self.node_name(id).unwrap_or(unnamed).to_string(),
            None => f.disk.clone(),
        };
        std::iter::once(head)
            .filter(|h| !h.is_empty())
            .chain(f.segments.iter().cloned())
            .collect()
    }

    /// The folders directly below folder `parent` (`None`: the top ones
    /// of `node`).
    fn children(&self, parent: Option<usize>, node: Option<&str>) -> Vec<usize> {
        (0..self.folders.len())
            .filter(|&i| {
                let f = &self.folders[i];
                f.parent == parent && (parent.is_some() || f.node.as_deref() == node)
            })
            .collect()
    }

    /// What the completion list offers for the `folder:` value being
    /// typed, at most `limit`, completing by path level as a shell does:
    ///
    /// - nothing typed: the other nodes (`cloudy:/`) and this computer's
    ///   top folders;
    /// - a value ending with `/` (or a node's `cloudy:`): the folders
    ///   directly below it, each with its photos; with the start of a
    ///   name after the last `/`, those whose name starts so;
    /// - a value several folders end with: each of them, named with its
    ///   node or disk, written in its readable form;
    /// - else the nodes and the folders whose name starts with it.
    pub fn complete(&self, value: &str, unnamed: &str, limit: usize) -> Vec<Offer> {
        let value = value.trim_start_matches('"');
        let mut out: Vec<Offer> = Vec::new();
        let named_offer = |i: usize| Offer {
            value: self.readable(&self.folders[i].keys[0]),
            levels: self.named(i, unnamed),
            count: self.folders[i].count,
            open: false,
        };
        let node_offer = |id: &str, name: &str| Offer {
            value: format!("{name}:/"),
            levels: vec![name.to_string()],
            count: self
                .children(None, Some(id))
                .iter()
                .map(|&i| self.folders[i].count)
                .sum(),
            open: true,
        };
        if value.is_empty() {
            for (id, name) in &self.nodes {
                out.push(node_offer(id, name));
            }
            for i in self.children(None, None) {
                out.push(Offer {
                    value: format!("{}/", self.folders[i].keys[0]),
                    open: true,
                    ..named_offer(i)
                });
            }
            out.truncate(limit);
            return out;
        }
        let several = self.matches(value);
        if several.len() > 1 {
            out.extend(several.into_iter().map(named_offer));
            out.truncate(limit);
            return out;
        }
        // The level above what is typed, and the start of a name in it.
        let (parent, start) = match value.rfind(['/', '\\']) {
            Some(at) => (Some(&value[..=at]), &value[at + 1..]),
            None => match value.strip_suffix(':') {
                Some(name) if self.node_named(name).is_some() => (Some(value), ""),
                _ => (None, value),
            },
        };
        if let Some(parent) = parent {
            let bare = parent.trim_end_matches(['/', '\\']);
            let below: Option<Vec<usize>> = if bare.is_empty() {
                Some(self.children(None, None))
            } else if let Some(id) = bare.strip_suffix(':').and_then(|n| self.node_named(n)) {
                Some(self.children(None, Some(id)))
            } else {
                match self.matches(bare)[..] {
                    [one] => Some(self.children(Some(one), None)),
                    _ => None,
                }
            };
            if let Some(below) = below {
                let start = start.to_lowercase();
                // A level's name: its path below the parent's.
                let parent_len = |i: usize| {
                    self.folders[i]
                        .parent
                        .map_or(0, |p| self.folders[p].segments.len())
                };
                for i in below {
                    let f = &self.folders[i];
                    let name = f.segments[parent_len(i).min(f.segments.len())..].join("/");
                    if !name.to_lowercase().starts_with(&start) {
                        continue;
                    }
                    let head = if bare.is_empty() || bare.ends_with(':') {
                        parent.trim_end_matches(['/', '\\']).to_string() + "/"
                    } else {
                        parent.to_string()
                    };
                    out.push(Offer {
                        value: format!("{head}{name}/"),
                        levels: vec![name],
                        count: f.count,
                        open: true,
                    });
                }
                out.truncate(limit);
                return out;
            }
        }
        let start = start.to_lowercase();
        for (id, name) in &self.nodes {
            if name.to_lowercase().starts_with(&start) {
                out.push(node_offer(id, name));
            }
        }
        for (i, f) in self.folders.iter().enumerate() {
            if f.segments
                .last()
                .is_some_and(|l| l.to_lowercase().starts_with(&start))
            {
                out.push(named_offer(i));
            }
        }
        out.truncate(limit);
        out
    }

    /// `text` with each `folder:` term's value made the stored keys it
    /// stands for, as the vault's query takes them: one key as is,
    /// several as `(folder:a OR folder:b)`, none as a folder no photo is
    /// in. Stored keys and paths of this computer stay as written.
    pub fn canonical_text(&self, text: &str) -> String {
        rewrite(text, |sign, value| {
            if Place::parse(value).is_folder() && !value.starts_with('~') {
                return None;
            }
            let keys = self.resolve(value);
            let term = |k: &str| format!("folder:{}", super::quoted(k));
            Some(match &keys[..] {
                [] => format!("{sign}{}", term(&format!("{NO_FOLDER}{value}"))),
                [one] => format!("{sign}{}", term(one)),
                many => format!(
                    "{sign}({})",
                    many.iter()
                        .map(|k| term(k))
                        .collect::<Vec<_>>()
                        .join(" OR ")
                ),
            })
        })
    }
}

/// The `folder:` value being typed at the end of `typed`: where it
/// starts and what it is so far (an opening quote kept). `None` when the
/// text ends with no `folder:` term (or with a space after it).
pub fn typed_value(typed: &str) -> Option<(usize, &str)> {
    let term = *helios_vault::rules::split_terms(typed).last()?;
    let start = term.as_ptr() as usize - typed.as_ptr() as usize;
    if start + term.len() != typed.len() {
        return None;
    }
    let sign = term.len() - term.trim_start_matches(['-', '+']).len();
    let key = term.get(sign..sign + 7)?;
    key.eq_ignore_ascii_case("folder:")
        .then(|| (start + sign + 7, &term[sign + 7..]))
}

/// An offer's value as the term writes it: quoted when it must be, the
/// quote left open on a value more levels may follow (the next `/`
/// typed goes inside it).
pub fn written(offer: &Offer) -> String {
    let quoted = super::quoted(&offer.value);
    if quoted == offer.value || !offer.open {
        quoted
    } else {
        quoted.trim_end_matches('"').to_string()
    }
}

/// Each `folder:` condition of `rule` given the words `shown` says of
/// its value: what a chip shows in place of a key.
pub fn show_folders(rule: &mut helios_vault::rules::Rule, shown: &dyn Fn(&str) -> String) {
    use helios_vault::rules::Rule;
    match rule {
        Rule::Condition(c) if c.field.name == "folder" => {
            if let Some(v) = c.value.as_str() {
                c.value = serde_json::Value::from(shown(v));
            }
        }
        Rule::Condition(_) => {}
        Rule::Group { rules, .. } => {
            for r in rules {
                show_folders(r, shown);
            }
        }
    }
}

/// The `folder:` key's terms in `text` (a `-` or `+` before kept), each
/// replaced by what `with(sign, value)` gives, or kept when it gives
/// none; the rest of the text kept as it is.
fn rewrite(text: &str, mut with: impl FnMut(&str, &str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for term in helios_vault::rules::split_terms(text) {
        let start = term.as_ptr() as usize - text.as_ptr() as usize;
        let sign_len = term.len() - term.trim_start_matches(['-', '+']).len();
        let (sign, rest) = term.split_at(sign_len);
        let Some(raw) = rest
            .get(..7)
            .filter(|k| k.eq_ignore_ascii_case("folder:"))
            .map(|_| &rest[7..])
        else {
            continue;
        };
        let value = super::unquoted(raw);
        if value.is_empty() {
            continue;
        }
        if let Some(new) = with(sign, &value) {
            out.push_str(&text[at..start]);
            out.push_str(&new);
            at = start + term.len();
        }
    }
    out.push_str(&text[at..]);
    out
}

/// `text` with each `folder:` value the vault's grammar would refuse (a
/// readable form) put aside: a stand-in path takes its place, so the
/// text parses; the values put aside, in order. [`unmask`] puts them
/// back.
pub fn mask(text: &str) -> (String, Vec<String>) {
    let mut aside = Vec::new();
    let masked = rewrite(text, |sign, value| {
        if Place::parse(value).is_folder() {
            return None;
        }
        aside.push(value.to_string());
        Some(format!("{sign}folder:{MASK}{}__", aside.len() - 1))
    });
    (masked, aside)
}

/// The value a stand-in of [`mask`] holds, when `value` is one.
pub fn masked_value<'a>(value: &str, aside: &'a [String]) -> Option<&'a str> {
    let n: usize = value.strip_prefix(MASK)?.strip_suffix("__")?.parse().ok()?;
    aside.get(n).map(String::as_str)
}

/// `text` with [`mask`]'s stand-ins made the values put aside again.
pub fn unmask(text: &str, aside: &[String]) -> String {
    if aside.is_empty() {
        return text.to_string();
    }
    rewrite(text, |sign, value| {
        masked_value(value, aside).map(|v| format!("{sign}folder:{}", super::quoted(v)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{FolderNode, NodeNote, NodeTree, VolumeNode};

    const NAS: &str = "26c3ae0d";

    fn folder(key: &str, name: &str, count: u64, children: Vec<FolderNode>) -> FolderNode {
        FolderNode {
            path: key.into(),
            name: name.into(),
            full: Place::parse(key).path,
            chain: Vec::new(),
            count,
            children,
        }
    }

    fn nas(path: &str) -> String {
        Place::remote(NAS, None, path).key()
    }

    /// cloudy's `/red_leader/nas/photo` with `Japon/DCIM/112_PANA` and
    /// `Corse/DCIM/112_PANA`; this computer's `/home/me/Photos/2024`.
    fn places() -> FolderPlaces {
        let japon = folder(
            &nas("/red_leader/nas/photo/Japon"),
            "Japon",
            3,
            vec![folder(
                &nas("/red_leader/nas/photo/Japon/DCIM"),
                "DCIM",
                3,
                vec![folder(
                    &nas("/red_leader/nas/photo/Japon/DCIM/112_PANA"),
                    "112_PANA",
                    3,
                    vec![],
                )],
            )],
        );
        let corse = folder(
            &nas("/red_leader/nas/photo/Corse"),
            "Corse",
            2,
            vec![folder(
                &nas("/red_leader/nas/photo/Corse/DCIM"),
                "DCIM",
                2,
                vec![folder(
                    &nas("/red_leader/nas/photo/Corse/DCIM/112_PANA"),
                    "112_PANA",
                    2,
                    vec![],
                )],
            )],
        );
        let mut photo = folder(
            &nas("/red_leader/nas/photo"),
            "red_leader / nas / photo",
            5,
            vec![japon, corse],
        );
        photo.chain = vec![
            ("red_leader".into(), nas("/red_leader")),
            ("nas".into(), nas("/red_leader/nas")),
            ("photo".into(), nas("/red_leader/nas/photo")),
        ];
        let volume = |name: &str, folders| VolumeNode {
            id: None,
            name: name.into(),
            count: 0,
            online: true,
            last_seen: None,
            mount: None,
            icon: None,
            folders,
        };
        let tree = vec![
            NodeTree {
                node: None,
                name: String::new(),
                online: true,
                last_seen: None,
                volumes: vec![volume(
                    "System",
                    vec![folder(
                        "/home/me/Photos/2024",
                        "home / me / Photos / 2024",
                        4,
                        vec![],
                    )],
                )],
            },
            NodeTree {
                node: Some(NAS.into()),
                name: "cloudy".into(),
                online: true,
                last_seen: None,
                volumes: vec![volume("", vec![photo])],
            },
        ];
        let nodes = HashMap::from([(
            NAS.to_string(),
            NodeNote {
                name: "cloudy".into(),
                last_seen: None,
                online: true,
            },
        )]);
        FolderPlaces::of(&tree, &nodes)
    }

    #[test]
    fn every_form_names_the_same_folder() {
        let p = places();
        let key = nas("/red_leader/nas/photo/Japon/DCIM/112_PANA");
        for form in [
            key.as_str(),
            "cloudy:/red_leader/nas/photo/Japon/DCIM/112_PANA",
            "Cloudy:/red_leader/nas/photo/Japon/DCIM/112_PANA/",
            "cloudy:…/Japon/DCIM/112_PANA",
            "cloudy:.../Japon/DCIM/112_PANA",
            "Japon/DCIM/112_PANA",
            "japon/dcim/112_pana",
            "renamed:…/Japon/DCIM/112_PANA",
        ] {
            assert_eq!(p.resolve(form), std::slice::from_ref(&key), "{form}");
        }
        assert_eq!(p.resolve("/home/me/Photos/2024"), ["/home/me/Photos/2024"]);
        assert!(p.resolve("Nowhere/At/All").is_empty());
    }

    #[test]
    fn an_ambiguous_end_takes_every_folder_and_offers_each_by_its_node() {
        let p = places();
        assert_eq!(
            p.resolve("DCIM/112_PANA"),
            [
                nas("/red_leader/nas/photo/Japon/DCIM/112_PANA"),
                nas("/red_leader/nas/photo/Corse/DCIM/112_PANA"),
            ]
        );
        let offers = p.complete("DCIM/112_PANA", "?", 10);
        let values: Vec<&str> = offers.iter().map(|o| o.value.as_str()).collect();
        assert_eq!(
            values,
            [
                "cloudy:…/Japon/DCIM/112_PANA",
                "cloudy:…/Corse/DCIM/112_PANA"
            ]
        );
        assert_eq!(offers[0].levels[0], "cloudy", "named with its node");
        assert_eq!(offers[0].count, 3);
    }

    #[test]
    fn the_readable_form_is_the_shortest_naming_one_folder_and_never_a_key() {
        let p = places();
        let japon = nas("/red_leader/nas/photo/Japon/DCIM/112_PANA");
        assert_eq!(p.readable(&japon), "cloudy:…/Japon/DCIM/112_PANA");
        assert_eq!(
            p.readable(&nas("/red_leader/nas/photo/Japon")),
            "cloudy:…/Japon"
        );
        assert_eq!(p.readable(&nas("/red_leader")), "cloudy:/red_leader");
        assert_eq!(p.readable("/home/me/Photos/2024"), "/home/me/Photos/2024");
        assert_eq!(p.chip(&japon, "?"), ["cloudy", "Japon", "DCIM", "112_PANA"]);
        assert_eq!(
            p.chip("cloudy:/red_leader/nas/photo/Japon/DCIM/112_PANA", "?"),
            ["cloudy", "Japon", "DCIM", "112_PANA"]
        );
        // Its node renamed: the key stays the truth, the name follows.
        let mut renamed = p.clone();
        renamed.nodes[0].1 = "nas".into();
        assert_eq!(renamed.readable(&japon), "nas:…/Japon/DCIM/112_PANA");
    }

    #[test]
    fn each_slash_completes_the_next_level_with_its_photos() {
        let p = places();
        let top: Vec<(String, u64)> = p
            .complete("", "?", 10)
            .into_iter()
            .map(|o| (o.value, o.count))
            .collect();
        assert_eq!(
            top,
            [
                ("cloudy:/".to_string(), 5),
                ("/home/me/Photos/2024/".to_string(), 4)
            ]
        );
        let below = |v: &str| -> Vec<String> {
            p.complete(v, "?", 10)
                .into_iter()
                .map(|o| o.value)
                .collect()
        };
        assert_eq!(below("cloudy:"), ["cloudy:/red_leader/"]);
        assert_eq!(below("cloudy:/"), ["cloudy:/red_leader/"]);
        assert_eq!(
            below("cloudy:/red_leader/nas/photo/"),
            [
                "cloudy:/red_leader/nas/photo/Japon/",
                "cloudy:/red_leader/nas/photo/Corse/"
            ]
        );
        assert_eq!(
            below("cloudy:/red_leader/nas/photo/J"),
            ["cloudy:/red_leader/nas/photo/Japon/"]
        );
        assert_eq!(below("Japon/"), ["Japon/DCIM/"]);
        let offers = p.complete("cloudy:/red_leader/nas/photo/", "?", 10);
        assert_eq!(
            (offers[0].levels.clone(), offers[0].count),
            (vec!["Japon".to_string()], 3)
        );
        assert_eq!(below("clo"), ["cloudy:/"]);
    }

    #[test]
    fn the_query_takes_the_keys_and_the_grammar_reads_any_form() {
        let p = places();
        let key = nas("/red_leader/nas/photo/Japon/DCIM/112_PANA");
        let text = "rating>=2 folder:cloudy:…/Japon/DCIM/112_PANA type:jpg";
        assert_eq!(
            p.canonical_text(text),
            format!("rating>=2 folder:{key} type:jpg")
        );
        let both = p.canonical_text("-folder:DCIM/112_PANA");
        assert!(
            both.starts_with("-(folder:") && both.contains(" OR "),
            "{both}"
        );
        assert!(helios_vault::rules::parse_text(&both).is_ok(), "{both}");
        let none = p.canonical_text("folder:Nowhere");
        assert!(helios_vault::rules::parse_text(&none).is_ok(), "{none}");
        // The grammar reads the text with each readable value set aside.
        let (masked, aside) = mask(text);
        assert!(helios_vault::rules::parse_text(&masked).is_ok(), "{masked}");
        assert_eq!(unmask(&masked, &aside), text);
        assert_eq!(mask("folder:/a/b").1, Vec::<String>::new(), "a path parses");
    }
}
