//! Hierarchical keywords (`docs/design/library.md`, L12 and L-C7 A): a
//! photo's [`TAGS`] written as paths with [`SEPARATOR`] (`Animals|Dog`,
//! as darktable writes them and as imports read them). A branch is a
//! path and every keyword below it.
//!
//! [`Vault::rename_keyword`] and [`Vault::merge_keyword`] move a branch
//! in one transaction: every photo of the Library carrying a keyword of
//! it has that keyword moved, with an audit row, and the step
//! ([`Changes`]) that [`Vault::revert`] undoes. The photos are found by
//! the stores' own query ([`crate::Query::keywords`]), not tested apart.
//!
//! **Synonyms** (L12's "B extras", L-C7 C): a keyword's other names, kept
//! as library documents beside the path tags, one per keyword
//! ([`SYNONYMS_NS`], keyed by the path, `{ "synonyms": ["hound"] }`),
//! never on the photos. A photo is found under its keywords' synonyms:
//! each store widens a query's `tag`, `keyword` and word terms through
//! them when it resolves the query ([`with_synonyms`]), so the search,
//! the smart albums and the facets agree in both stores.
//! [`Vault::set_keyword_synonyms`] is one step [`Vault::revert`] undoes,
//! and a rename or a merge carries a branch's synonyms along.
//!
//! **References follow a move** (L12, a keyword keeps its identity
//! through a rename): a keyword stays a path, and a rename or a merge
//! rewrites, in the same step, every place the Library names the branch
//! besides the photos ([`move_references`]): the synonyms, the smart
//! albums' `tag` and `keyword` conditions (nested groups too), the
//! metadata templates' keywords and the pinned and recent filters
//! ([`FILTERS_NS`]). Undo puts them all back.
//!
//! Not yet: writing the synonyms to XMP sidecars (flat in `dc:subject`,
//! never in `lr:hierarchicalSubject`, as Lightroom does). It comes with
//! the metadata write-back; [`Vault::keyword_synonyms`] is what that
//! writer reads.

use std::borrow::Cow;
use std::collections::BTreeMap;

use serde_json::Value;

use crate::AuditEntry;
use crate::catalog::FieldChanged;
use crate::fields::{self, Query};
use crate::rules::{Match, Rule, RuleKind};
use crate::undo::{Change, Changes, DocumentChange, rows_of};
use crate::{Store, Vault};

pub use crate::fields::TAGS;

/// The separator of a keyword's path.
pub const SEPARATOR: char = '|';

/// A keyword's path in its canonical form: each level trimmed, joined
/// with [`SEPARATOR`].
///
/// # Errors
/// An empty path, or an empty level (`Animals||Dog`, `|Dog`).
pub fn path(text: &str) -> Result<String, String> {
    let levels: Vec<&str> = text.split(SEPARATOR).map(str::trim).collect();
    if levels.iter().any(|l| l.is_empty()) {
        return Err(format!("`{text}` is not a keyword path (an empty level)"));
    }
    Ok(levels.join(&SEPARATOR.to_string()))
}

/// Whether `keyword` is in `branch`: the branch itself or below it.
pub fn in_branch(keyword: &str, branch: &str) -> bool {
    keyword
        .strip_prefix(branch)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(SEPARATOR))
}

/// `keyword` with the branch `from` moved to `to` (`Animals|Dog` from
/// `Animals` to `Pets` is `Pets|Dog`); none when it is not in `from`.
pub fn moved(keyword: &str, from: &str, to: &str) -> Option<String> {
    in_branch(keyword, from).then(|| format!("{to}{}", &keyword[from.len()..]))
}

/// The parent of a path (`Animals` for `Animals|Dog`); none at the top.
pub fn parent(path: &str) -> Option<&str> {
    path.rfind(SEPARATOR).map(|at| &path[..at])
}

/// The last level of a path (`Dog` for `Animals|Dog`).
pub fn leaf(path: &str) -> &str {
    path.rfind(SEPARATOR).map_or(path, |at| &path[at + 1..])
}

/// How many photos carry a keyword of each branch, from each photo's
/// keywords: a photo with `Animals|Dog` and `Animals|Cat` counts once
/// under `Animals`. Every level of every path is a branch.
pub fn counts<'a>(photos: impl IntoIterator<Item = &'a [String]>) -> BTreeMap<String, u64> {
    let mut counts = BTreeMap::new();
    let mut branches = std::collections::BTreeSet::new();
    for keywords in photos {
        branches.clear();
        for k in keywords {
            let mut end = 0;
            for (at, c) in k.char_indices() {
                if c == SEPARATOR {
                    branches.insert(&k[..at]);
                }
                end = at + c.len_utf8();
            }
            branches.insert(&k[..end]);
        }
        for b in &branches {
            *counts.entry((*b).to_string()).or_insert(0) += 1;
        }
    }
    counts
}

/// The keywords' synonyms: one library document per keyword that has
/// some, keyed by its path, `{ "synonyms": [..] }`.
pub const SYNONYMS_NS: &str = "library/keywords/synonyms";

/// The synonyms of every keyword that has some, by path.
pub type Synonyms = BTreeMap<String, Vec<String>>;

/// A synonym list as kept: each trimmed, the empty ones dropped, one of
/// each whatever its case, in the order given.
///
/// # Errors
/// A synonym holding [`SEPARATOR`]: a synonym is one word or phrase,
/// not a path.
pub fn clean_synonyms<'a>(list: impl IntoIterator<Item = &'a str>) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for s in list {
        let s = s.trim();
        if s.is_empty() {
            continue;
        }
        if s.contains(SEPARATOR) {
            return Err(format!(
                "“{s}” is not a synonym: a synonym holds no “{SEPARATOR}”"
            ));
        }
        if !out
            .iter()
            .any(|o| fields::fold_case(o) == fields::fold_case(s))
        {
            out.push(s.to_string());
        }
    }
    Ok(out)
}

/// The synonyms a document holds (none when it is not one).
fn synonyms_in(doc: &Value) -> Vec<String> {
    doc.get("synonyms")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect()
}

/// The document a synonym list is kept as; none for no synonym.
fn synonyms_doc(list: &[String]) -> Option<Value> {
    (!list.is_empty()).then(|| serde_json::json!({ "synonyms": list }))
}

/// Every keyword's synonyms from the documents of [`SYNONYMS_NS`].
pub fn synonyms_of(docs: Vec<(String, Value)>) -> Synonyms {
    docs.into_iter()
        .map(|(path, doc)| (path, synonyms_in(&doc)))
        .filter(|(_, list)| !list.is_empty())
        .collect()
}

/// Whether a query names a term synonyms may widen: a tag, a keyword
/// branch or a word.
fn names_keywords(query: &Query) -> bool {
    fn in_rule(rule: &Rule) -> bool {
        match rule {
            Rule::Group { rules, .. } => rules.iter().any(in_rule),
            Rule::Condition(c) => matches!(c.field.name, "tag" | "keyword" | "text"),
        }
    }
    !query.tags.is_empty()
        || !query.keywords.is_empty()
        || !query.words.is_empty()
        || query.rules.as_ref().is_some_and(in_rule)
}

/// The keywords a term is a synonym of: `exact`, a synonym equal to it
/// whatever its case; else one holding it (a word).
fn meant(synonyms: &Synonyms, term: &str, exact: bool) -> Vec<String> {
    let term = fields::fold_case(term);
    synonyms
        .iter()
        .filter(|(_, list)| {
            list.iter().any(|s| {
                let s = fields::fold_case(s);
                if exact { s == term } else { s.contains(&term) }
            })
        })
        .map(|(path, _)| path.clone())
        .collect()
}

/// A rule tree with each `tag`, `keyword` and `text` condition widened
/// to the keywords its value is a synonym of: `tag:hound` also takes the
/// photos tagged `Animals|Dog` when `hound` is one of its synonyms,
/// `keyword:hound` the branch, a word any keyword with a synonym holding
/// it; `lacks` keeps out those too.
fn widen(rule: &Rule, synonyms: &Synonyms) -> Rule {
    match rule {
        Rule::Group { mode, rules } => Rule::Group {
            mode: *mode,
            rules: rules.iter().map(|r| widen(r, synonyms)).collect(),
        },
        Rule::Condition(c) => {
            let (field, exact) = match c.field.kind {
                RuleKind::Set if c.field.name == "tag" => ("tag", true),
                RuleKind::Keyword => ("keyword", true),
                RuleKind::Words => ("keyword", false),
                _ => return rule.clone(),
            };
            let paths = meant(synonyms, c.text(), exact);
            if paths.is_empty() {
                return rule.clone();
            }
            let op = if c.op == "lacks" { "lacks" } else { "has" };
            let mut rules = vec![rule.clone()];
            rules.extend(
                paths
                    .into_iter()
                    .filter_map(|p| Rule::condition(field, op, Value::from(p)).ok()),
            );
            Rule::group(
                if op == "lacks" {
                    Match::All
                } else {
                    Match::Any
                },
                rules,
            )
        }
    }
}

/// A query as a store runs it once synonyms count: its `tags`,
/// `keywords`, `words` and rule conditions widened ([`widen`]), the
/// plain terms written as rules where a synonym widens them. `docs`
/// reads [`SYNONYMS_NS`], only when the query names a term it may widen.
///
/// # Errors
/// The documents cannot be read.
pub fn with_synonyms(
    query: Cow<'_, Query>,
    docs: impl FnOnce() -> Result<Vec<(String, Value)>, String>,
) -> Result<Cow<'_, Query>, String> {
    if !names_keywords(&query) {
        return Ok(query);
    }
    let synonyms = synonyms_of(docs()?);
    if synonyms.is_empty() {
        return Ok(query);
    }
    let mut q = query.into_owned();
    let mut extra = Vec::new();
    let mut lift = |terms: &mut Vec<String>, field: &str, exact: bool| {
        terms.retain(|t| {
            if meant(&synonyms, t, exact).is_empty() {
                return true;
            }
            match Rule::condition(
                field,
                if field == "text" { "contains" } else { "has" },
                Value::from(t.as_str()),
            ) {
                Ok(rule) => {
                    extra.push(rule);
                    false
                }
                Err(_) => true,
            }
        });
    };
    lift(&mut q.tags, "tag", true);
    lift(&mut q.keywords, "keyword", true);
    lift(&mut q.words, "text", false);
    let own = q.rules.take();
    let tree = match (own, extra.is_empty()) {
        (own, true) => own,
        (None, false) => Some(Rule::group(Match::All, extra)),
        (Some(own), false) => {
            extra.insert(0, own);
            Some(Rule::group(Match::All, extra))
        }
    };
    q.rules = tree.map(|t| widen(&t, &synonyms));
    Ok(Cow::Owned(q))
}

/// What a branch move did: the step, and how many photos it changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Moved {
    pub changes: Changes,
    pub photos: usize,
}

impl<S: Store> Vault<S> {
    /// Renames the branch `from` to `to` (Lightroom's "Rename" on a
    /// keyword): every keyword of it moves, on every photo of the
    /// Library, in one step.
    ///
    /// # Errors
    /// A path that is not one, no photo with `from`, `to` carried already
    /// (that is a merge: [`Vault::merge_keyword`]), or `to` inside `from`.
    pub fn rename_keyword(
        &self,
        from: &str,
        to: &str,
        who: &str,
        now: u64,
    ) -> Result<Moved, String> {
        self.move_branch(from, to, false, who, now)
    }

    /// Merges the branch `from` into `into` (Lightroom's "Merge"): every
    /// keyword of `from` moves under `into`, those both have becoming one,
    /// on every photo of the Library, in one step.
    ///
    /// # Errors
    /// A path that is not one, no photo with `from` or with `into`, or
    /// `into` inside `from`.
    pub fn merge_keyword(
        &self,
        from: &str,
        into: &str,
        who: &str,
        now: u64,
    ) -> Result<Moved, String> {
        self.move_branch(from, into, true, who, now)
    }

    fn move_branch(
        &self,
        from: &str,
        to: &str,
        merge: bool,
        who: &str,
        now: u64,
    ) -> Result<Moved, String> {
        let (from, to) = (path(from)?, path(to)?);
        if in_branch(&to, &from) {
            return Err(format!(
                "“{to}” is in “{from}”: a branch cannot go inside itself"
            ));
        }
        let carrying = |store: &S, branch: &str| {
            store.select(&Query {
                keywords: vec![branch.to_string()],
                ..Query::default()
            })
        };
        let (moved_step, events) = self.transaction(|store| {
            let ids = carrying(&*store, &from)?;
            if ids.is_empty() {
                return Err(format!("no photo has the keyword “{from}”"));
            }
            let target = !carrying(&*store, &to)?.is_empty();
            if merge && !target {
                return Err(format!("no photo has the keyword “{to}”: rename instead"));
            }
            if !merge && target {
                return Err(format!(
                    "“{to}” is a keyword already: merge into it instead"
                ));
            }
            let mut images = Vec::new();
            let mut events = Vec::new();
            for id in &ids {
                let mut before =
                    rows_of(&*store, id)?.ok_or_else(|| format!("no image {}", id.hex()))?;
                let old = store.field(id, TAGS)?;
                // Tags no command wrote (an import's, a sidecar's) have
                // no audit row yet: the step keeps them all the same.
                if let Some(old) = &old {
                    before.fields.insert(TAGS.to_string(), old.clone());
                }
                let tags: Vec<Value> = old
                    .as_ref()
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|t| Value::from(moved(t, &from, &to).unwrap_or_else(|| t.to_string())))
                    .collect();
                let new = Some(fields::normalize(TAGS, &Value::Array(tags))?);
                if old == new {
                    continue;
                }
                store.set_field(id, TAGS, new.as_ref())?;
                let audit = store.add_audit(&AuditEntry {
                    seq: 0,
                    at: now,
                    who: who.into(),
                    job: None,
                    image: *id,
                    field: TAGS.into(),
                    old: old.clone(),
                    new: new.clone(),
                })?;
                events.push(FieldChanged {
                    image: id.hex(),
                    field: TAGS.into(),
                    old,
                    new,
                    who: who.into(),
                    job: None,
                    audit,
                });
                images.push(Change {
                    image: *id,
                    before: Some(before),
                    after: rows_of(&*store, id)?,
                });
            }
            let photos = images.len();
            let mut documents = move_synonyms(store, &from, &to)?;
            documents.extend(move_references(store, &from, &to)?);
            Ok((
                Moved {
                    changes: Changes { images, documents },
                    photos,
                },
                events,
            ))
        })?;
        if let Some(bus) = &self.bus {
            for event in &events {
                bus.publish("vault", None, event);
            }
        }
        if !moved_step.changes.is_empty() {
            self.catalog.lock().expect("catalog lock").version += 1;
        }
        Ok(moved_step)
    }

    /// Every keyword's synonyms, by path ([`SYNONYMS_NS`]).
    pub fn keyword_synonyms(&self) -> Result<Synonyms, String> {
        self.read(|s| s.documents(SYNONYMS_NS)).map(synonyms_of)
    }

    /// Sets a keyword's synonyms (none: it has none left), cleaned
    /// ([`clean_synonyms`]); answers them and the step [`Vault::revert`]
    /// undoes (empty when they were so already). The keyword need not be
    /// on a photo yet.
    ///
    /// # Errors
    /// A path that is not one, a synonym holding the separator, or one
    /// that is the keyword's own name.
    pub fn set_keyword_synonyms(
        &self,
        keyword: &str,
        synonyms: &[String],
    ) -> Result<(Vec<String>, Changes), String> {
        let keyword = path(keyword)?;
        let list = clean_synonyms(synonyms.iter().map(String::as_str))?;
        let own = fields::fold_case(leaf(&keyword));
        if let Some(s) = list.iter().find(|s| fields::fold_case(s) == own) {
            return Err(format!("“{s}” is the keyword's own name, not a synonym"));
        }
        let after = synonyms_doc(&list);
        let changes = self.transaction(|store| {
            let before = store.document(SYNONYMS_NS, &keyword)?;
            if before == after {
                return Ok(Changes::default());
            }
            store.set_document(SYNONYMS_NS, &keyword, after.as_ref())?;
            Ok(Changes {
                documents: vec![DocumentChange {
                    ns: SYNONYMS_NS.into(),
                    key: keyword.clone(),
                    before,
                    after: after.clone(),
                }],
                ..Changes::default()
            })
        })?;
        Ok((list, changes))
    }

    /// Adds synonyms to keywords, as an import brings them: each
    /// keyword keeps those it has and takes the new ones after them, one
    /// of each whatever its case ([`clean_synonyms`]); nothing is
    /// removed. A synonym that cannot be one (it holds the separator, or
    /// it is the keyword's own name) and a keyword that is no path are
    /// left out and said. Answers the step [`Vault::revert`] undoes
    /// (empty when every keyword had them all already) and what was left
    /// out.
    pub fn add_keyword_synonyms(&self, added: &Synonyms) -> Result<(Changes, Vec<String>), String> {
        let mut left_out = Vec::new();
        let mut wanted: Vec<(String, Vec<String>)> = Vec::new();
        for (keyword, list) in added {
            let Ok(keyword) = path(keyword) else {
                left_out.push(format!("“{keyword}” is not a keyword"));
                continue;
            };
            let own = fields::fold_case(leaf(&keyword));
            let mut kept = Vec::new();
            for s in list.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                if s.contains(SEPARATOR) {
                    left_out.push(format!("{keyword}: “{s}” holds a “{SEPARATOR}”"));
                } else if fields::fold_case(s) == own {
                    left_out.push(format!("{keyword}: “{s}” is its own name"));
                } else {
                    kept.push(s.to_string());
                }
            }
            if !kept.is_empty() {
                wanted.push((keyword, kept));
            }
        }
        let changes = self.transaction(|store| {
            let mut documents = Vec::new();
            for (keyword, new) in &wanted {
                let before = store.document(SYNONYMS_NS, keyword)?;
                let mut list = before.as_ref().map(synonyms_in).unwrap_or_default();
                list.extend(new.iter().cloned());
                let list = clean_synonyms(list.iter().map(String::as_str))?;
                let after = synonyms_doc(&list);
                if before == after {
                    continue;
                }
                store.set_document(SYNONYMS_NS, keyword, after.as_ref())?;
                documents.push(DocumentChange {
                    ns: SYNONYMS_NS.into(),
                    key: keyword.clone(),
                    before,
                    after,
                });
            }
            Ok(Changes {
                documents,
                ..Changes::default()
            })
        })?;
        Ok((changes, left_out))
    }
}

/// Moves the synonyms of the branch `from` to `to` with its keywords
/// (merged with those `to` has already): the document changes, for the
/// step.
fn move_synonyms<S: Store>(
    store: &mut S,
    from: &str,
    to: &str,
) -> Result<Vec<DocumentChange>, String> {
    let mut changes = Vec::new();
    for (key, doc) in store.documents(SYNONYMS_NS)? {
        let Some(target) = moved(&key, from, to) else {
            continue;
        };
        let there = store.document(SYNONYMS_NS, &target)?;
        let mut list = there.as_ref().map(synonyms_in).unwrap_or_default();
        list.extend(synonyms_in(&doc));
        let list = clean_synonyms(list.iter().map(String::as_str))?;
        let after = synonyms_doc(&list);
        store.set_document(SYNONYMS_NS, &key, None)?;
        store.set_document(SYNONYMS_NS, &target, after.as_ref())?;
        changes.push(DocumentChange {
            ns: SYNONYMS_NS.into(),
            key,
            before: Some(doc),
            after: None,
        });
        changes.push(DocumentChange {
            ns: SYNONYMS_NS.into(),
            key: target,
            before: there,
            after,
        });
    }
    Ok(changes)
}

/// The namespace and key of the Library's pinned and recent filters
/// (the desktop's `recent_filters`): `{ "recent": [..], "pinned": [..] }`,
/// each filter's `tags` and `text` (the search field's grammar) naming
/// keywords.
pub const FILTERS_NS: &str = "library/filters";
pub const FILTERS_KEY: &str = "history";

/// A rule tree with each `tag` and `keyword` condition naming a keyword
/// of the branch `from` moved to `to`; the same tree when none does.
pub fn moved_rule(rule: &Rule, from: &str, to: &str) -> Rule {
    match rule {
        Rule::Group { mode, rules } => Rule::Group {
            mode: *mode,
            rules: rules.iter().map(|r| moved_rule(r, from, to)).collect(),
        },
        Rule::Condition(c) => {
            let names_keyword = c.field.kind == RuleKind::Keyword
                || (c.field.kind == RuleKind::Set && c.field.name == "tag");
            match c.value.as_str().filter(|_| names_keyword) {
                Some(value) => match moved(value, from, to) {
                    Some(new) => {
                        let mut c = c.clone();
                        c.value = Value::from(new);
                        Rule::Condition(c)
                    }
                    None => rule.clone(),
                },
                None => rule.clone(),
            }
        }
    }
}

/// A list of keywords (JSON texts) with those of the branch `from`
/// moved to `to`, one of each kept; whether it changed.
fn move_list(list: &mut Vec<Value>, from: &str, to: &str) -> bool {
    let mut changed = false;
    let mut out: Vec<Value> = Vec::with_capacity(list.len());
    for v in list.drain(..) {
        let v = match v.as_str().and_then(|t| path(t).ok()) {
            Some(p) => match moved(&p, from, to) {
                Some(new) => {
                    changed = true;
                    Value::from(new)
                }
                None => v,
            },
            None => v,
        };
        if !out.contains(&v) {
            out.push(v);
        }
    }
    *list = out;
    changed
}

/// A filter's search text with its `tag:` and `keyword:` terms of the
/// branch `from` moved to `to`; none when it names none (or is not the
/// search field's grammar).
fn moved_text(text: &str, from: &str, to: &str) -> Option<String> {
    let rule = crate::rules::parse_text(text).ok()?;
    let new = moved_rule(&rule, from, to);
    (new != rule).then(|| crate::rules::to_text(&new))
}

/// Rewrites every reference to the branch `from` outside the photos and
/// the synonyms so it names `to` ([`moved`]): the smart albums' rules,
/// the metadata templates' keywords, the pinned and recent filters'
/// tags and search text. The document changes, for the step; documents
/// it cannot read are left as they are.
pub fn move_references<S: Store>(
    store: &mut S,
    from: &str,
    to: &str,
) -> Result<Vec<DocumentChange>, String> {
    use crate::collections::COLLECTIONS;
    use crate::meta::{TEMPLATES_KEY, TEMPLATES_NS};
    let mut changes = Vec::new();
    let mut put = |store: &mut S, ns: &str, key: &str, before: Value, after: Value| {
        if before == after {
            return Ok::<(), String>(());
        }
        store.set_document(ns, key, Some(&after))?;
        changes.push(DocumentChange {
            ns: ns.into(),
            key: key.into(),
            before: Some(before),
            after: Some(after),
        });
        Ok(())
    };

    // The smart albums' rules.
    for (key, doc) in store.documents(COLLECTIONS)? {
        let Some(rule) = doc.get("rules").and_then(|r| Rule::parse(r).ok()) else {
            continue;
        };
        let new = moved_rule(&rule, from, to);
        if new == rule {
            continue;
        }
        let mut after = doc.clone();
        after["rules"] = new.to_json();
        put(store, COLLECTIONS, &key, doc, after)?;
    }

    // The metadata templates' keywords.
    let templates = format!("library/{TEMPLATES_NS}");
    if let Some(doc) = store.document(&templates, TEMPLATES_KEY)? {
        let mut after = doc.clone();
        for t in after
            .get_mut("templates")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(list) = t.get_mut("keywords").and_then(Value::as_array_mut) {
                move_list(list, from, to);
            }
        }
        put(store, &templates, TEMPLATES_KEY, doc, after)?;
    }

    // The pinned and recent filters.
    if let Some(doc) = store.document(FILTERS_NS, FILTERS_KEY)? {
        let mut after = doc.clone();
        for part in ["recent", "pinned"] {
            for filter in after
                .get_mut(part)
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                if let Some(list) = filter.get_mut("tags").and_then(Value::as_array_mut) {
                    move_list(list, from, to);
                }
                let text = filter.get("text").and_then(Value::as_str);
                if let Some(new) = text.and_then(|t| moved_text(t, from, to)) {
                    filter["text"] = Value::from(new);
                }
            }
        }
        put(store, FILTERS_NS, FILTERS_KEY, doc, after)?;
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_branches_and_moves() {
        assert_eq!(path(" Animals | Dog ").unwrap(), "Animals|Dog");
        assert!(path("Animals||Dog").is_err());
        assert!(path("").is_err());
        assert!(in_branch("Animals|Dog", "Animals"));
        assert!(in_branch("Animals", "Animals"));
        assert!(!in_branch("Animalsx|Dog", "Animals"), "a whole level only");
        assert_eq!(moved("Animals|Dog", "Animals", "Pets").unwrap(), "Pets|Dog");
        assert_eq!(moved("Animals", "Animals", "Pets|All").unwrap(), "Pets|All");
        assert_eq!(moved("Places", "Animals", "Pets"), None);
        assert_eq!(parent("Animals|Dog"), Some("Animals"));
        assert_eq!(parent("Animals"), None);
        assert_eq!(leaf("Animals|Dog"), "Dog");
    }

    #[test]
    fn rules_lists_and_texts_follow_a_move() {
        let rule = Rule::parse(&serde_json::json!({ "match": "all", "rules": [
            { "field": "tag", "op": "has", "value": "Animals|Dog" },
            { "match": "any", "rules": [
                { "field": "keyword", "op": "lacks", "value": "Animals" },
                { "field": "label", "op": "has", "value": "red" },
            ] },
            { "field": "tag", "op": "has", "value": "Animalsx" },
        ] }))
        .unwrap();
        let moved = moved_rule(&rule, "Animals", "Fauna").to_json();
        assert_eq!(moved["rules"][0]["value"], "Fauna|Dog");
        assert_eq!(moved["rules"][1]["rules"][0]["value"], "Fauna", "nested");
        assert_eq!(moved["rules"][1]["rules"][1]["value"], "red");
        assert_eq!(moved["rules"][2]["value"], "Animalsx", "a whole level only");
        assert_eq!(moved_rule(&rule, "Places", "Spots"), rule);

        let mut list = vec![
            Value::from("Animals|Dog"),
            Value::from("Fauna|Dog"),
            Value::from("sea"),
        ];
        assert!(move_list(&mut list, "Animals", "Fauna"));
        assert_eq!(list, vec![Value::from("Fauna|Dog"), Value::from("sea")]);
        assert!(!move_list(&mut list, "Animals", "Fauna"));

        let text = moved_text("rating:>=3 tag:\"Animals|Dog\"", "Animals", "Fauna").unwrap();
        assert!(text.contains("Fauna|Dog"), "{text}");
        assert!(!text.contains("Animals"), "{text}");
        assert_eq!(moved_text("sea rating:>=3", "Animals", "Fauna"), None);
    }

    #[test]
    fn a_photo_counts_once_per_branch() {
        let a = vec!["Animals|Dog".to_string(), "Animals|Cat".to_string()];
        let b = vec!["Animals".to_string(), "Été".to_string()];
        let counts = counts([a.as_slice(), b.as_slice()]);
        assert_eq!(counts["Animals"], 2);
        assert_eq!(counts["Animals|Dog"], 1);
        assert_eq!(counts["Animals|Cat"], 1);
        assert_eq!(counts["Été"], 1);
        assert_eq!(counts.len(), 4);
    }

    #[test]
    fn imported_synonyms_are_added_once_and_undone() {
        let v = Vault::new(crate::MemoryStore::default());
        v.set_keyword_synonyms("Animals|Dog", &["hound".into()])
            .unwrap();
        let brought: Synonyms = [
            (
                "Animals|Dog".to_string(),
                vec![
                    "Hound".to_string(),
                    "doggy".to_string(),
                    "dog".to_string(),
                    "a|b".to_string(),
                ],
            ),
            ("Places|Lyon".to_string(), vec!["Lugdunum".to_string()]),
            ("Bad||Path".to_string(), vec!["x".to_string()]),
        ]
        .into();
        let (step, left_out) = v.add_keyword_synonyms(&brought).unwrap();
        assert_eq!(left_out.len(), 3, "{left_out:?}");
        let expected: Synonyms = [
            (
                "Animals|Dog".to_string(),
                vec!["hound".to_string(), "doggy".to_string()],
            ),
            ("Places|Lyon".to_string(), vec!["Lugdunum".to_string()]),
        ]
        .into();
        assert_eq!(v.keyword_synonyms().unwrap(), expected, "kept, then added");

        let (again, _) = v.add_keyword_synonyms(&brought).unwrap();
        assert!(again.is_empty(), "a second import adds nothing");
        assert_eq!(v.keyword_synonyms().unwrap(), expected, "no duplicate");

        v.revert(&step).unwrap();
        assert_eq!(
            v.keyword_synonyms().unwrap(),
            [("Animals|Dog".to_string(), vec!["hound".to_string()])].into(),
            "the undo keeps what was set before"
        );
    }
}
