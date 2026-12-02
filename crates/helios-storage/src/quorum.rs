//! The copy quorum: whether one copy of a photo may go
//! (`docs/design/network-backup.md`, section 5, "The copy quorum").
//!
//! Every copy has the same weight, wherever it is: no storage place
//! protects a copy by itself (owner, 2026-12-02). What protects a photo
//! is its **copy quorum**, the minimum of its rule: an OR of
//! alternatives, each asking for verified copies per class, maybe off
//! site, maybe on distinct nodes ([`levels`]). One check, [`check`],
//! answers for the trash and for the strategy's own freeing:
//!
//! - only **verified** copies count (read back by hash, or hashed when
//!   seen); a copy on an **offline node** counts only if verified within
//!   `backup.offline_copy.max_age_days` (30 days by default);
//! - removing the **last verified copy**, or a copy whose removal breaks
//!   the minimum, is [`Verdict::Refused`], with the counts;
//! - a removal the minimum survives only through an offline node's copy
//!   is [`Verdict::Ask`]: offline means ask, even when deletes are
//!   automatic;
//! - else [`Verdict::Allowed`].

use std::collections::BTreeMap;

use crate::SupportClass;
use crate::levels::{self, Alternative, Copy};

/// One copy of a photo as the quorum reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    /// The copy as levels count it; `None`: it never counts (a card, an
    /// unsafe or temporary support, a volume not identified).
    pub copy: Option<Copy>,
    /// When it was last verified (seconds since the epoch); `None`:
    /// never, it does not count.
    pub verified: Option<u64>,
    /// The offline node holding it, by name; `None`: a node reached now
    /// (or this machine).
    pub offline_node: Option<String>,
}

/// What a removal may do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The quorum holds without it.
    Allowed,
    /// It holds only through an offline node's copy: the user answers.
    Ask(String),
    /// It would break: the last verified copy, or the minimum.
    Refused(String),
}

impl Verdict {
    /// Whether it may go without asking.
    pub fn allowed(&self) -> bool {
        matches!(self, Self::Allowed)
    }

    /// Its reason, if any.
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Allowed => None,
            Self::Ask(r) | Self::Refused(r) => Some(r),
        }
    }
}

/// How fresh a verification must be for an offline node's copy to count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    /// Now, in seconds since the epoch.
    pub now: u64,
    /// Seconds an offline node's copy keeps counting after its last
    /// verification (`backup.offline_copy.max_age_days`).
    pub max_age: u64,
}

impl Default for Window {
    /// 30 days (`backup.offline_copy.max_age_days`'s default), from 0.
    fn default() -> Self {
        Self::days(0, 30)
    }
}

impl Window {
    /// `max_age_days` days back from `now`.
    pub fn days(now: u64, max_age_days: u64) -> Self {
        Self {
            now,
            max_age: max_age_days.saturating_mul(86_400),
        }
    }
}

/// Whether `held` counts toward the quorum: it counts as a copy, it is
/// verified, and on an offline node within `window`.
pub fn counts(held: &Held, window: Window) -> bool {
    let Some(at) = held.verified else {
        return false;
    };
    held.copy
        .as_ref()
        .is_some_and(|c| c.class >= SupportClass::Normal)
        && (held.offline_node.is_none() || window.now.saturating_sub(at) <= window.max_age)
}

/// Whether the copies `removed` (indexes in `held`) of a photo may go,
/// against `minimum`, its rule's minimum (with `None`, no rule: one
/// verified copy is the quorum).
pub fn check(
    minimum: Option<&[Alternative]>,
    held: &[Held],
    removed: &[usize],
    window: Window,
) -> Verdict {
    let kept = |i: usize| !removed.contains(&i);
    let remaining: Vec<&Held> = (0..held.len())
        .filter(|&i| kept(i) && counts(&held[i], window))
        .map(|i| &held[i])
        .collect();
    if remaining.is_empty() {
        let gone_verified = removed
            .iter()
            .any(|&i| held.get(i).is_some_and(|h| counts(h, window)));
        return Verdict::Refused(if gone_verified {
            "This is the last verified copy.".into()
        } else {
            "No verified copy of this photo would remain.".into()
        });
    }
    let copies =
        |all: &[&Held]| -> Vec<Copy> { all.iter().filter_map(|h| h.copy.clone()).collect() };
    let one = [Alternative::of(&[(SupportClass::Normal, 1)])];
    let minimum = minimum.filter(|m| !m.is_empty()).unwrap_or(&one);
    let left = copies(&remaining);
    if !levels::meets(minimum, &left) {
        return Verdict::Refused(format!(
            "The rule needs {}; {} would remain.",
            describe_level(minimum),
            describe_copies(&left)
        ));
    }
    let here: Vec<&Held> = remaining
        .iter()
        .copied()
        .filter(|h| h.offline_node.is_none())
        .collect();
    if levels::meets(minimum, &copies(&here)) {
        return Verdict::Allowed;
    }
    let mut nodes: Vec<&str> = remaining
        .iter()
        .filter_map(|h| h.offline_node.as_deref())
        .collect();
    nodes.sort_unstable();
    nodes.dedup();
    Verdict::Ask(format!(
        "The rule is met only through a copy on {}, offline now.",
        nodes.join(", ")
    ))
}

/// A level in plain words: "2 normal or 1 protected copies"; an
/// alternative with a condition says its own copies: "2 normal copies on
/// 2 nodes or 1 protected copy".
pub fn describe_level(level: &[Alternative]) -> String {
    if level.is_empty() {
        return "nothing".into();
    }
    let plain = level.iter().all(|a| a.distinct_nodes < 2 && !a.off_site);
    if plain {
        let alts: Vec<String> = level.iter().map(counts_of).collect();
        let total = level.last().map_or(0, Alternative::total);
        return format!("{} {}", alts.join(" or "), copies_word(total));
    }
    level
        .iter()
        .map(|alt| {
            let mut text = format!("{} {}", counts_of(alt), copies_word(alt.total()));
            if alt.distinct_nodes > 1 {
                text = format!("{text} on {} nodes", alt.distinct_nodes);
            }
            if alt.off_site {
                text = format!("{text}, one off site");
            }
            text
        })
        .collect::<Vec<_>>()
        .join(" or ")
}

fn copies_word(n: u32) -> &'static str {
    if n == 1 { "copy" } else { "copies" }
}

fn counts_of(alt: &Alternative) -> String {
    alt.counts
        .iter()
        .rev()
        .map(|(class, n)| format!("{n} {}", class_name(*class)))
        .collect::<Vec<_>>()
        .join(" and ")
}

/// Copies in plain words: "1 normal", "1 protected and 1 normal".
pub fn describe_copies(copies: &[Copy]) -> String {
    let mut by_drive: BTreeMap<&str, SupportClass> = BTreeMap::new();
    for c in copies.iter().filter(|c| c.class >= SupportClass::Normal) {
        let e = by_drive.entry(c.drive.as_str()).or_insert(c.class);
        *e = (*e).max(c.class);
    }
    let mut counts: BTreeMap<SupportClass, u32> = BTreeMap::new();
    for class in by_drive.into_values() {
        *counts.entry(class).or_insert(0) += 1;
    }
    if counts.is_empty() {
        return "none".into();
    }
    counts
        .iter()
        .rev()
        .map(|(class, n)| format!("{n} {}", class_name(*class)))
        .collect::<Vec<_>>()
        .join(" and ")
}

fn class_name(class: SupportClass) -> &'static str {
    match class {
        SupportClass::Protected => "protected",
        SupportClass::Normal => "normal",
        SupportClass::Temporary => "temporary",
        SupportClass::Unsafe => "unsafe",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SupportClass::{Normal, Protected};

    const DAY: u64 = 86_400;

    fn window() -> Window {
        Window::days(100 * DAY, 30)
    }

    fn held(drive: &str, node: &str, class: SupportClass) -> Held {
        Held {
            copy: Some(Copy::new(drive, class, false).on(node)),
            verified: Some(99 * DAY),
            offline_node: None,
        }
    }

    fn offline(mut h: Held, node: &str, verified_days_ago: u64) -> Held {
        h.offline_node = Some(node.into());
        h.verified = Some(100 * DAY - verified_days_ago * DAY);
        h
    }

    /// `2 × normal` OR `1 × protected`.
    fn default_minimum() -> Vec<Alternative> {
        vec![
            Alternative::of(&[(Normal, 2)]),
            Alternative::of(&[(Protected, 1)]),
        ]
    }

    #[test]
    fn allowed_while_the_quorum_holds() {
        let copies = [
            held("d1", "pc", Normal),
            held("d2", "pc", Normal),
            held("nas", "nas", Protected),
        ];
        let min = default_minimum();
        assert_eq!(check(Some(&min), &copies, &[0], window()), Verdict::Allowed);
        assert_eq!(
            check(Some(&min), &copies, &[0, 1], window()),
            Verdict::Allowed
        );
    }

    #[test]
    fn the_last_verified_copy_is_refused() {
        let copies = [held("d1", "pc", Normal)];
        assert_eq!(
            check(None, &copies, &[0], window()),
            Verdict::Refused("This is the last verified copy.".into())
        );
        // Its other copy never verified: it is still the last.
        let mut other = held("d2", "pc", Normal);
        other.verified = None;
        let copies = [held("d1", "pc", Normal), other];
        assert_eq!(
            check(None, &copies, &[0], window()),
            Verdict::Refused("This is the last verified copy.".into())
        );
    }

    #[test]
    fn a_removal_that_breaks_the_minimum_is_refused_with_the_counts() {
        let copies = [held("d1", "pc", Normal), held("d2", "pc", Normal)];
        assert_eq!(
            check(Some(&default_minimum()), &copies, &[1], window()),
            Verdict::Refused(
                "The rule needs 2 normal or 1 protected copy; 1 normal would remain.".into()
            )
        );
    }

    #[test]
    fn distinct_nodes_are_part_of_the_minimum() {
        // `2 × normal on 2 nodes`: two disks of one PC never meet it.
        let min = vec![Alternative::of(&[(Normal, 2)]).on_nodes(2)];
        let copies = [
            held("d1", "pc", Normal),
            held("d2", "pc", Normal),
            held("n1", "laptop", Normal),
        ];
        assert_eq!(check(Some(&min), &copies, &[0], window()), Verdict::Allowed);
        assert!(matches!(
            check(Some(&min), &copies, &[2], window()),
            Verdict::Refused(r) if r == "The rule needs 2 normal copies on 2 nodes; 2 normal would remain."
        ));
    }

    #[test]
    fn an_offline_copy_counts_only_within_the_window_and_then_asks() {
        let min = default_minimum();
        // Within 30 days: the NAS keeps the minimum met, so it asks.
        let copies = [
            held("d1", "pc", Normal),
            offline(held("nas", "nas", Protected), "NAS", 10),
        ];
        assert_eq!(
            check(Some(&min), &copies, &[0], window()),
            Verdict::Ask("The rule is met only through a copy on NAS, offline now.".into())
        );
        // Verified 40 days ago: it no longer counts.
        let copies = [
            held("d1", "pc", Normal),
            offline(held("nas", "nas", Protected), "NAS", 40),
        ];
        assert_eq!(
            check(Some(&min), &copies, &[0], window()),
            Verdict::Refused("This is the last verified copy.".into())
        );
        // Met here too: no need to ask.
        let copies = [
            held("d1", "pc", Normal),
            held("d2", "pc", Normal),
            held("d3", "pc", Normal),
            offline(held("nas", "nas", Protected), "NAS", 10),
        ];
        assert_eq!(check(Some(&min), &copies, &[0], window()), Verdict::Allowed);
    }

    #[test]
    fn an_unverified_or_uncounted_copy_does_not_count() {
        let mut card = held("card", "pc", Normal);
        card.copy = None;
        let copies = [held("d1", "pc", Normal), card];
        assert!(matches!(
            check(None, &copies, &[0], window()),
            Verdict::Refused(_)
        ));
        // Removing a copy that never counted leaves the quorum as it was.
        assert_eq!(check(None, &copies, &[1], window()), Verdict::Allowed);
    }
}
