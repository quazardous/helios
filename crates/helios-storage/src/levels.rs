//! Backup levels made of conditions per support class
//! (`docs/design/network-backup.md`, sections 3 and 4).
//!
//! - A support has a [`SupportClass`]: `unsafe` (never counts), `normal`
//!   or `protected` ([`class_of`]).
//! - A [`Level`] is a list of [`Alternative`]s, read as OR. Each asks for
//!   a number of verified copies per class, read as AND, and may ask for
//!   one of them on a support marked off site.
//! - A [`Rule`] is a Library query (the search grammar), a minimum and a
//!   target. The first rule whose query matches a photo wins; the last
//!   rule has no query and catches the rest.
//! - [`evaluate`] measures a photo's copies against its rule
//!   ([`LevelState`]); [`needs`] says which alternatives of a level are
//!   unmet and what each still needs, fewest new copies first: what
//!   placement uses.
//!
//! A photo's copies are its verified copies, the original included, each
//! counted once per physical drive under its support's class. A copy on
//! an `unsafe` support or a card never counts.

use std::collections::{BTreeMap, BTreeSet};

use helios_vault::rules::{Rule as Tree, RuleKind, parse_text};
use serde::{Deserialize, Serialize};

use crate::{Identity, Role, SupportClass, Volume, VolumeKind};

/// One way to meet a level: copies per class, all of them, and an
/// off-site one when `off_site` says so.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alternative {
    /// One of the copies is on a support marked off site.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off_site: bool,
    /// Its copies spread over at least this many distinct nodes
    /// (`docs/design/network-backup.md`, section 3, "Distinct nodes"):
    /// `{normal: 2, distinct_nodes: 2}` survives the loss of one whole
    /// machine. 0 (or 1): any supports, whatever node they are on.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub distinct_nodes: u8,
    /// Verified copies asked for, per class.
    #[serde(flatten)]
    pub counts: BTreeMap<SupportClass, u8>,
}

impl Alternative {
    /// An alternative asking for `counts`.
    pub fn of(counts: &[(SupportClass, u8)]) -> Self {
        Self {
            off_site: false,
            distinct_nodes: 0,
            counts: counts.iter().copied().filter(|(_, n)| *n > 0).collect(),
        }
    }

    /// The same, with an off-site copy asked for.
    pub fn off_site(mut self) -> Self {
        self.off_site = true;
        self
    }

    /// The same, its copies on at least `nodes` distinct nodes.
    pub fn on_nodes(mut self, nodes: u8) -> Self {
        self.distinct_nodes = nodes;
        self
    }

    /// Its copies in all.
    pub fn total(&self) -> u32 {
        self.counts.values().map(|n| u32::from(*n)).sum()
    }
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes the field by reference"
)]
const fn is_zero(n: &u8) -> bool {
    *n == 0
}

/// A level: its alternatives, read as OR.
pub type Level = Vec<Alternative>;

/// Which of a photo's files a level's copies hold
/// (`docs/design/raw-jpeg-pairs.md`, section 6.1): a RAW+JPEG pair is one
/// photo with two files, and a level may ask for both or one of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Contents {
    /// Every file of the photo.
    #[default]
    Full,
    /// The master only (a pair's RAW, a one-file photo's only file).
    RawOnly,
    /// The camera file (a pair's JPEG or HEIF); a photo with none, its
    /// master, its only original (decision 9 of the note).
    JpegOnly,
}

/// A file's place in its photo, as [`Contents`] reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Member {
    /// The photo's master; `camera`: the photo has a camera file too.
    Master { camera: bool },
    /// The photo's camera file (a pair's JPEG or HEIF).
    Camera,
    /// Another file of the photo (a variant, an attachment).
    Other,
}

impl Contents {
    /// Whether a level with these contents asks for copies of `member`.
    pub fn asks(self, member: Member) -> bool {
        match (self, member) {
            (Self::Full, _)
            | (Self::RawOnly, Member::Master { .. })
            | (Self::JpegOnly, Member::Camera | Member::Master { camera: false }) => true,
            (Self::RawOnly | Self::JpegOnly, _) => false,
        }
    }
}

/// A rule's contents, per level (decision 6 of the note): the minimum
/// and the target each say which files they ask for, `full` / `full` by
/// default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LevelContents {
    #[serde(default)]
    pub minimum: Contents,
    #[serde(default)]
    pub target: Contents,
}

impl LevelContents {
    /// Whether both levels ask for every file: the default, not written.
    pub fn is_full(&self) -> bool {
        *self == Self::default()
    }

    /// Which levels ask for copies of `member`.
    pub fn asked(&self, member: Member) -> Asked {
        Asked {
            minimum: self.minimum.asks(member),
            target: self.target.asks(member),
        }
    }
}

/// Which levels of its rule ask for copies of one file: a level that
/// does not ask for it is met for that file whatever its copies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Asked {
    pub minimum: bool,
    pub target: bool,
}

impl Asked {
    /// Asked by both levels: every file under `full` / `full`.
    pub const ALL: Self = Self {
        minimum: true,
        target: true,
    };
}

impl Default for Asked {
    fn default() -> Self {
        Self::ALL
    }
}

/// A backup rule: which photos (a Library query, empty for all), the
/// level below which they are at risk and the level worked toward.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub name: String,
    /// A search text (`rating:>=4`); empty: every photo.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub query: String,
    pub minimum: Level,
    pub target: Level,
    /// Which of a photo's files each level asks for; `full` / `full`
    /// when not written.
    #[serde(default, skip_serializing_if = "LevelContents::is_full")]
    pub contents: LevelContents,
}

impl Rule {
    /// The level `minimum` (else the target) as it applies to a file
    /// `asked` for: empty, met by any copies, when that level does not
    /// ask for the file.
    pub fn level_for(&self, minimum: bool, asked: Asked) -> &[Alternative] {
        match (minimum, asked.minimum, asked.target) {
            (true, true, _) => &self.minimum,
            (false, _, true) => &self.target,
            _ => &[],
        }
    }
}

impl Rule {
    /// Whether it catches every photo: the default rule.
    pub fn catches_all(&self) -> bool {
        self.query.trim().is_empty()
    }

    /// Its query as a rule tree; `None` for the default rule.
    pub fn tree(&self) -> Result<Option<Tree>, String> {
        if self.catches_all() {
            return Ok(None);
        }
        parse_text(&self.query)
            .map(Some)
            .map_err(|e| format!("rule {}: {}", self.name, e.message))
    }

    /// Checks it: a query that parses and does not use `backup:` (it would
    /// depend on itself), and two levels each with an alternative, each
    /// alternative asking for at least one copy of a class that counts.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(tree) = self.tree()?
            && uses_backup(&tree)
        {
            return Err(format!(
                "rule {}: its query may not use backup: (it would depend on itself)",
                self.name
            ));
        }
        for (what, level) in [("minimum", &self.minimum), ("target", &self.target)] {
            if level.is_empty() {
                return Err(format!("rule {}: its {what} is empty", self.name));
            }
            for alt in level {
                if alt.counts.values().all(|n| *n == 0) {
                    return Err(format!(
                        "rule {}: an alternative of its {what} asks for no copy",
                        self.name
                    ));
                }
                if u32::from(alt.distinct_nodes) > alt.total() {
                    return Err(format!(
                        "rule {}: an alternative of its {what} asks for {} nodes but only {} copies",
                        self.name,
                        alt.distinct_nodes,
                        alt.total()
                    ));
                }
                for (class, said) in [
                    (SupportClass::Unsafe, "an unsafe"),
                    (SupportClass::Temporary, "a temporary"),
                ] {
                    if alt.counts.get(&class).is_some_and(|n| *n > 0) {
                        return Err(format!(
                            "rule {}: a copy on {said} support never counts",
                            self.name
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

/// The name of the catalogue snapshots' rule kind.
pub const CATALOGUE: &str = "catalogue";

/// The default rule of the catalogue's snapshots, a backup item of their
/// own kind (no query: it matches no photo): at least one copy on a
/// protected support, one more on a normal one worked toward.
pub fn catalogue_rule() -> Rule {
    Rule {
        name: CATALOGUE.into(),
        query: String::new(),
        minimum: vec![Alternative::of(&[(SupportClass::Protected, 1)])],
        target: vec![Alternative::of(&[
            (SupportClass::Protected, 1),
            (SupportClass::Normal, 1),
        ])],
        contents: LevelContents::default(),
    }
}

fn uses_backup(tree: &Tree) -> bool {
    match tree {
        Tree::Group { rules, .. } => rules.iter().any(uses_backup),
        Tree::Condition(c) => c.field.kind == RuleKind::Backup,
    }
}

/// Checks a rule list: each rule valid, and the last one the default
/// (no query), so that every photo has a rule.
pub fn validate(rules: &[Rule]) -> Result<(), String> {
    let last = rules
        .last()
        .ok_or("a strategy needs at least its default rule")?;
    for rule in rules {
        rule.validate()?;
    }
    if !last.catches_all() {
        return Err(format!(
            "the last rule ({}) must be the default one, with no query",
            last.name
        ));
    }
    Ok(())
}

/// The class a copy on `volume` counts under; `None` when it never counts
/// (a remote source, a volume known only by its label and size). A card,
/// an ingest volume and a scratch disk are `unsafe` whatever is set; else
/// the class the user set, else `protected` for a RAID, else `normal`.
pub fn class_of(volume: &Volume) -> Option<SupportClass> {
    if volume.kind == VolumeKind::Remote || volume.identified_by == Identity::Weak {
        return None;
    }
    if volume.is_card() || volume.has_dcim || volume.roles.contains(&Role::Ingest) {
        return Some(SupportClass::Unsafe);
    }
    if let Some(terms) = &volume.support {
        return Some(terms.class);
    }
    if volume.roles.contains(&Role::Scratch) && volume.roles.len() == 1 {
        return Some(SupportClass::Unsafe);
    }
    Some(if volume.raid {
        SupportClass::Protected
    } else {
        SupportClass::Normal
    })
}

/// One verified copy of a photo, as levels count it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Copy {
    /// Its support's physical drive: two copies on one drive count once.
    pub drive: String,
    pub class: SupportClass,
    pub off_site: bool,
    /// The node its support belongs to ([`node_of`]); empty: not known
    /// (a disk that moves), all such copies read as one node.
    pub node: String,
}

impl Copy {
    pub fn new(drive: &str, class: SupportClass, off_site: bool) -> Self {
        Self {
            drive: drive.to_string(),
            class,
            off_site,
            node: String::new(),
        }
    }

    /// The same, on `node`.
    pub fn on(mut self, node: &str) -> Self {
        self.node = node.to_string();
        self
    }
}

/// The node a copy on `volume` sits on, as distinct nodes count it: the
/// node a fixed disk belongs to; empty for one that moves (all such
/// copies read as one node, the safe side).
pub fn node_of(volume: &Volume) -> String {
    volume.node.clone().unwrap_or_default()
}

/// What counts of a photo's copies: per class, one per drive (the safest
/// class seen there), never an unsafe or a temporary one; whether one of
/// them is off site; and the nodes holding each class.
struct Counted<'a> {
    counts: BTreeMap<SupportClass, u8>,
    far: bool,
    nodes: BTreeMap<SupportClass, BTreeSet<&'a str>>,
}

impl Counted<'_> {
    /// The distinct nodes holding copies of the classes `alt` asks for.
    fn nodes_for(&self, alt: &Alternative) -> usize {
        alt.counts
            .keys()
            .filter_map(|c| self.nodes.get(c))
            .flatten()
            .collect::<BTreeSet<_>>()
            .len()
    }
}

fn counted(copies: &[Copy]) -> Counted<'_> {
    let mut by_drive: BTreeMap<&str, (SupportClass, bool, &str)> = BTreeMap::new();
    for c in copies.iter().filter(|c| c.class >= SupportClass::Normal) {
        let e = by_drive
            .entry(c.drive.as_str())
            .or_insert((c.class, c.off_site, c.node.as_str()));
        e.0 = e.0.max(c.class);
        e.1 |= c.off_site;
    }
    let mut out = Counted {
        counts: BTreeMap::new(),
        far: false,
        nodes: BTreeMap::new(),
    };
    for (class, far, node) in by_drive.into_values() {
        *out.counts.entry(class).or_insert(0u8) += 1;
        out.far |= far;
        out.nodes.entry(class).or_default().insert(node);
    }
    out
}

/// What an alternative still needs: new copies per class, and whether
/// one of them must go off site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Need {
    /// The alternative's index in its level.
    pub alternative: usize,
    /// New copies per class.
    pub missing: BTreeMap<SupportClass, u8>,
    /// One of the new copies must be on an off-site support.
    pub off_site: bool,
    /// New copies that must go to nodes holding none of the photo's
    /// copies yet (the alternative's `distinct_nodes`).
    pub other_nodes: u8,
}

impl Need {
    /// New copies in all.
    pub fn total(&self) -> u32 {
        self.missing.values().map(|n| u32::from(*n)).sum()
    }

    /// The class the next copy goes to: protected before normal.
    pub fn next_class(&self) -> Option<SupportClass> {
        self.missing
            .iter()
            .rev()
            .find(|(_, n)| **n > 0)
            .map(|(c, _)| *c)
    }
}

fn need_of(index: usize, alt: &Alternative, have: &Counted<'_>) -> Need {
    let (counts, far) = (&have.counts, have.far);
    let mut missing: BTreeMap<SupportClass, u8> = alt
        .counts
        .iter()
        .filter_map(|(class, want)| {
            let have = counts.get(class).copied().unwrap_or(0);
            (*want > have).then(|| (*class, want - have))
        })
        .collect();
    let off_site = alt.off_site && !far;
    if off_site && missing.is_empty() {
        // Met but for its off-site copy: one more, of the safest class
        // it asks for.
        if let Some(class) = alt.counts.keys().next_back() {
            missing.insert(*class, 1);
        }
    }
    // Spread over too few nodes: as many more copies, of the safest
    // class it asks for, each on a node not holding one yet.
    let nodes = u8::try_from(have.nodes_for(alt)).unwrap_or(u8::MAX);
    let other_nodes = alt.distinct_nodes.saturating_sub(nodes);
    let total: u32 = missing.values().map(|n| u32::from(*n)).sum();
    if u32::from(other_nodes) > total
        && let Some(class) = alt.counts.keys().next_back()
    {
        let more = u8::try_from(u32::from(other_nodes) - total).unwrap_or(u8::MAX);
        *missing.entry(*class).or_insert(0) += more;
    }
    Need {
        alternative: index,
        missing,
        off_site,
        other_nodes,
    }
}

/// Whether `copies` meet `level`: one of its alternatives holds.
pub fn meets(level: &[Alternative], copies: &[Copy]) -> bool {
    let have = counted(copies);
    level
        .iter()
        .enumerate()
        .any(|(i, a)| need_of(i, a, &have).total() == 0)
}

/// The unmet alternatives of `level` and what each needs, fewest new
/// copies first, then the one using more protected supports (copies go to
/// the NAS, not from it); empty when the level is met.
pub fn needs(level: &[Alternative], copies: &[Copy]) -> Vec<Need> {
    let have = counted(copies);
    let all: Vec<Need> = level
        .iter()
        .enumerate()
        .map(|(i, a)| need_of(i, a, &have))
        .collect();
    if all.iter().any(|n| n.total() == 0) {
        return Vec::new();
    }
    let mut all = all;
    all.sort_by_key(|n| {
        let protected = n
            .missing
            .get(&SupportClass::Protected)
            .copied()
            .unwrap_or(0);
        (n.total(), std::cmp::Reverse(protected), n.alternative)
    });
    all
}

/// Where a photo stands against its rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LevelState {
    /// At risk: its minimum is not met.
    BelowMinimum,
    /// Its minimum is met, not its target.
    AtMinimum,
    /// Its minimum and its target are met.
    AtTarget,
}

impl LevelState {
    pub fn name(self) -> &'static str {
        match self {
            Self::BelowMinimum => "below_minimum",
            Self::AtMinimum => "at_minimum",
            Self::AtTarget => "at_target",
        }
    }
}

/// A photo's state from its verified copies (the original included)
/// against its rule.
pub fn evaluate(rule: &Rule, copies: &[Copy]) -> LevelState {
    evaluate_asked(rule, copies, Asked::ALL)
}

/// One file's state from its verified copies against its photo's rule,
/// counting only the levels that ask for it (`asked`): a level that does
/// not ask for the file is met for it.
pub fn evaluate_asked(rule: &Rule, copies: &[Copy], asked: Asked) -> LevelState {
    if asked.minimum && !meets(&rule.minimum, copies) {
        LevelState::BelowMinimum
    } else if !asked.target || meets(&rule.target, copies) {
        LevelState::AtTarget
    } else {
        LevelState::AtMinimum
    }
}

/// The first of `rules` whose query matches: `matches(i)` says whether
/// rule `i`'s query takes the photo (never asked for the default rule).
/// `None` only for a list without a default rule.
pub fn first_match(rules: &[Rule], mut matches: impl FnMut(usize) -> bool) -> Option<&Rule> {
    rules
        .iter()
        .enumerate()
        .find(|(i, r)| r.catches_all() || matches(*i))
        .map(|(_, r)| r)
}

/// The distinct drives among `copies`: a new copy on one of them would
/// not count.
pub fn drives(copies: &[Copy]) -> BTreeSet<&str> {
    copies.iter().map(|c| c.drive.as_str()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use SupportClass::{Normal, Protected, Unsafe};

    fn n(drive: &str) -> Copy {
        Copy::new(drive, Normal, false)
    }
    fn p(drive: &str) -> Copy {
        Copy::new(drive, Protected, false)
    }

    /// The default rule of the design note: `2 × normal` OR
    /// `1 × protected`, then `1 × normal + 1 × protected` OR
    /// `2 × protected`.
    fn default_rule() -> Rule {
        Rule {
            name: "Default".into(),
            query: String::new(),
            minimum: vec![
                Alternative::of(&[(Normal, 2)]),
                Alternative::of(&[(Protected, 1)]),
            ],
            target: vec![
                Alternative::of(&[(Normal, 1), (Protected, 1)]),
                Alternative::of(&[(Protected, 2)]),
            ],
            contents: LevelContents::default(),
        }
    }

    fn examples() -> Vec<Rule> {
        let d = default_rule();
        vec![
            Rule {
                name: "Favourites".into(),
                query: "rating:>=4".into(),
                minimum: d.minimum.clone(),
                target: vec![Alternative::of(&[(Normal, 2), (Protected, 1)])],
                contents: LevelContents::default(),
            },
            Rule {
                name: "Old".into(),
                query: "captured:<2015".into(),
                minimum: vec![
                    Alternative::of(&[(Protected, 1)]),
                    Alternative::of(&[(Normal, 2)]),
                ],
                target: vec![
                    Alternative::of(&[(Protected, 1)]),
                    Alternative::of(&[(Normal, 2)]),
                ],
                contents: LevelContents::default(),
            },
            Rule {
                name: "Rejected".into(),
                query: "flag:reject".into(),
                minimum: vec![Alternative::of(&[(Normal, 1)])],
                target: vec![Alternative::of(&[(Normal, 1)])],
                contents: LevelContents::default(),
            },
            d,
        ]
    }

    #[test]
    fn the_design_note_examples_validate() {
        validate(&examples()).unwrap();
    }

    #[test]
    fn the_default_rule_measures_each_case() {
        use LevelState::*;
        let r = default_rule();
        assert_eq!(evaluate(&r, &[]), BelowMinimum);
        assert_eq!(evaluate(&r, &[n("d1")]), BelowMinimum, "the original alone");
        assert_eq!(evaluate(&r, &[n("d1"), n("d2")]), AtMinimum);
        assert_eq!(evaluate(&r, &[p("nas")]), AtMinimum, "one NAS copy");
        assert_eq!(evaluate(&r, &[n("d1"), p("nas")]), AtTarget);
        assert_eq!(evaluate(&r, &[p("nas"), p("nas2")]), AtTarget);
        // Two copies on one drive count once.
        assert_eq!(evaluate(&r, &[n("d1"), n("d1")]), BelowMinimum);
        // An unsafe copy never counts.
        let stick = Copy::new("usb", Unsafe, false);
        assert_eq!(evaluate(&r, &[n("d1"), stick]), BelowMinimum);
        // Nor does a copy waiting on a temporary support.
        let spool = Copy::new("spool", SupportClass::Temporary, false);
        assert_eq!(evaluate(&r, &[n("d1"), spool]), BelowMinimum);
    }

    #[test]
    fn the_other_example_rules_measure_each_case() {
        use LevelState::*;
        let rules = examples();
        let (fav, old, rejected) = (&rules[0], &rules[1], &rules[2]);
        assert_eq!(evaluate(fav, &[n("d1"), p("nas")]), AtMinimum);
        assert_eq!(evaluate(fav, &[n("d1"), n("d2"), p("nas")]), AtTarget);
        assert_eq!(evaluate(old, &[p("nas")]), AtTarget, "the NAS alone");
        assert_eq!(evaluate(old, &[n("d1"), n("d2")]), AtTarget);
        assert_eq!(evaluate(old, &[n("d1")]), BelowMinimum);
        assert_eq!(
            evaluate(rejected, &[n("d1")]),
            AtTarget,
            "the original alone"
        );
        assert_eq!(evaluate(rejected, &[]), BelowMinimum);
    }

    #[test]
    fn an_off_site_condition_needs_a_far_copy() {
        let r = Rule {
            name: "Far".into(),
            query: String::new(),
            minimum: vec![Alternative::of(&[(Normal, 2)]).off_site()],
            target: vec![Alternative::of(&[(Normal, 2)]).off_site()],
            contents: LevelContents::default(),
        };
        assert_eq!(evaluate(&r, &[n("d1"), n("d2")]), LevelState::BelowMinimum);
        let far = Copy::new("far", Normal, true);
        assert_eq!(evaluate(&r, &[n("d1"), far]), LevelState::AtTarget);
        let need = &needs(&r.minimum, &[n("d1"), n("d2")])[0];
        assert!(need.off_site);
        assert_eq!(need.total(), 1);
    }

    #[test]
    fn placement_needs_fewest_new_copies_then_protected() {
        let r = default_rule();
        // The worked example: P1 has one normal copy. Both minimum
        // alternatives need one copy; the protected one comes first.
        let n1 = needs(&r.minimum, &[n("d1")]);
        assert_eq!(n1.len(), 2);
        assert_eq!(n1[0].alternative, 1);
        assert_eq!(n1[0].next_class(), Some(Protected));
        assert_eq!(n1[1].next_class(), Some(Normal));
        // Toward the target from one normal copy: one protected copy.
        let t = needs(&r.target, &[n("d1")]);
        assert_eq!((t[0].alternative, t[0].total()), (0, 1));
        assert_eq!(t[0].next_class(), Some(Protected));
        // Nothing at all: one protected copy beats two normal ones.
        let none = needs(&r.minimum, &[]);
        assert_eq!((none[0].alternative, none[0].total()), (1, 1));
        // A met level needs nothing.
        assert!(needs(&r.minimum, &[p("nas")]).is_empty());
    }

    #[test]
    fn the_first_rule_whose_query_matches_wins() {
        let rules = examples();
        // A favourite that is also rejected: the first match wins.
        let got = first_match(&rules, |i| i == 0 || i == 2).unwrap();
        assert_eq!(got.name, "Favourites");
        let got = first_match(&rules, |i| i == 2).unwrap();
        assert_eq!(got.name, "Rejected");
        // Nothing matches: the default rule.
        let got = first_match(&rules, |_| false).unwrap();
        assert_eq!(got.name, "Default");
    }

    #[test]
    fn validation_refuses_bad_rules() {
        let mut bad = default_rule();
        bad.minimum.clear();
        assert!(validate(&[bad]).unwrap_err().contains("minimum is empty"));
        let mut bad = default_rule();
        bad.target.clear();
        assert!(validate(&[bad]).unwrap_err().contains("target is empty"));
        let self_ref = Rule {
            name: "Loop".into(),
            query: "backup:met".into(),
            ..default_rule()
        };
        assert!(
            validate(&[self_ref, default_rule()])
                .unwrap_err()
                .contains("backup:")
        );
        let nested = Rule {
            name: "Loop".into(),
            query: "rating:>=4 (label:red OR backup:short)".into(),
            ..default_rule()
        };
        assert!(validate(&[nested, default_rule()]).is_err());
        let no_default = Rule {
            name: "Fav".into(),
            query: "rating:>=4".into(),
            ..default_rule()
        };
        assert!(validate(&[no_default]).unwrap_err().contains("default"));
        assert!(validate(&[]).is_err());
        let mut empty_alt = default_rule();
        empty_alt.minimum.push(Alternative::default());
        assert!(validate(&[empty_alt]).unwrap_err().contains("no copy"));
        let mut unsafe_alt = default_rule();
        unsafe_alt.target = vec![Alternative::of(&[(Unsafe, 1)])];
        assert!(validate(&[unsafe_alt]).unwrap_err().contains("unsafe"));
        let mut temp_alt = default_rule();
        temp_alt.target = vec![Alternative::of(&[(SupportClass::Temporary, 1)])];
        assert!(validate(&[temp_alt]).unwrap_err().contains("temporary"));
    }

    #[test]
    fn rules_read_and_write_as_json() {
        let rule = Rule {
            minimum: vec![Alternative::of(&[(Normal, 1), (Protected, 1)]).off_site()],
            ..default_rule()
        };
        let json = serde_json::to_value(&rule).unwrap();
        assert_eq!(
            json["minimum"],
            serde_json::json!([{ "off_site": true, "normal": 1, "protected": 1 }])
        );
        let back: Rule = serde_json::from_value(json).unwrap();
        assert_eq!(back, rule);
    }

    /// Which files each contents asks for (`docs/design/raw-jpeg-pairs.md`,
    /// section 6.1): `raw_only` the master, `jpeg_only` the camera file or,
    /// for a photo without one, its master (its only original).
    #[test]
    fn contents_ask_for_the_files_of_a_photo_by_role() {
        let pair_raw = Member::Master { camera: true };
        let lone = Member::Master { camera: false };
        let table = [
            (Contents::Full, [true, true, true, true]),
            (Contents::RawOnly, [true, false, true, false]),
            (Contents::JpegOnly, [false, true, true, false]),
        ];
        for (contents, want) in table {
            let got = [pair_raw, Member::Camera, lone, Member::Other].map(|m| contents.asks(m));
            assert_eq!(got, want, "{contents:?}");
        }
        let per_level = LevelContents {
            minimum: Contents::RawOnly,
            target: Contents::Full,
        };
        assert_eq!(
            per_level.asked(Member::Camera),
            Asked {
                minimum: false,
                target: true
            }
        );
        assert_eq!(per_level.asked(pair_raw), Asked::ALL);
    }

    /// A level that does not ask for a file is met for it: a JPEG under
    /// `raw_only` / `full` with no copy is at its minimum, and with no
    /// level asking for it, at its target.
    #[test]
    fn a_file_is_measured_only_by_the_levels_that_ask_for_it() {
        let rule = default_rule();
        let none: Vec<Copy> = Vec::new();
        assert_eq!(evaluate(&rule, &none), LevelState::BelowMinimum);
        let target_only = Asked {
            minimum: false,
            target: true,
        };
        assert_eq!(
            evaluate_asked(&rule, &none, target_only),
            LevelState::AtMinimum
        );
        let neither = Asked {
            minimum: false,
            target: false,
        };
        assert_eq!(evaluate_asked(&rule, &none, neither), LevelState::AtTarget);
        assert!(rule.level_for(true, target_only).is_empty());
        assert_eq!(rule.level_for(false, target_only), rule.target.as_slice());
        assert!(needs(rule.level_for(true, neither), &none).is_empty());
    }

    /// Contents are written per level, and left out when `full` / `full`:
    /// a strategy kept before them reads as `full`.
    #[test]
    fn contents_read_and_write_per_level() {
        let full = serde_json::to_value(default_rule()).unwrap();
        assert!(full.get("contents").is_none(), "{full}");
        let rule = Rule {
            contents: LevelContents {
                minimum: Contents::RawOnly,
                target: Contents::Full,
            },
            ..default_rule()
        };
        let json = serde_json::to_value(&rule).unwrap();
        assert_eq!(
            json["contents"],
            serde_json::json!({ "minimum": "raw_only", "target": "full" })
        );
        let back: Rule = serde_json::from_value(json).unwrap();
        assert_eq!(back, rule);
        let partial: LevelContents =
            serde_json::from_value(serde_json::json!({ "minimum": "jpeg_only" })).unwrap();
        assert_eq!(partial.target, Contents::Full);
    }

    #[test]
    fn distinct_nodes_ask_for_copies_on_other_machines() {
        let level = vec![Alternative::of(&[(Normal, 2)]).on_nodes(2)];
        let one_pc = [n("d1").on("pc"), n("d2").on("pc")];
        assert!(!meets(&level, &one_pc), "two disks of one PC");
        let need = &needs(&level, &one_pc)[0];
        assert_eq!((need.total(), need.other_nodes), (1, 1));
        assert!(meets(&level, &[n("d1").on("pc"), n("d2").on("nas")]));
        // Kept and read back.
        let json = serde_json::to_value(&level[0]).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "normal": 2, "distinct_nodes": 2 })
        );
        let back: Alternative = serde_json::from_value(json).unwrap();
        assert_eq!(back, level[0]);
        // More nodes than copies: not a valid rule.
        let mut rule = default_rule();
        rule.minimum = vec![Alternative::of(&[(Normal, 1)]).on_nodes(2)];
        assert!(rule.validate().is_err());
    }
}
