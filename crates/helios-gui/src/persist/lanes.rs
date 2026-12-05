//! Which library write runs next: two lanes, so a quick catalogue write
//! (a turn, a mark, a removal) never waits behind a slow one (sidecars
//! written, files renamed or moved, a duplicate, stacks suggested, an
//! edit saved).
//!
//! Each lane runs one write at a time and takes its writes in the order
//! they were made. A write may start before an older write only when the
//! two share nothing ([`Touches`]): two writes to the same photo (or to
//! the stacks, the albums, one document) never trade places, and a write
//! whose reach is not known ([`Touches::every`]) lets nothing pass it and
//! passes nothing. So a turn of a photo whose sidecars are being written
//! waits for them, and a mark on another photo asked after it does not.
//! The library's history keeps its steps in the order asked whatever the
//! order they end in (`LibraryHistory::record_in`).
//!
//! The lanes only reorder the queue. The node runs each call on a thread
//! of its own, and the vault still writes through its one writer
//! connection, one transaction at a time: two writes in flight never
//! write SQLite at once, they take their turn at the writer's lock.

use std::collections::BTreeSet;

/// A lane of the library's writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lane {
    /// Catalogue fields and small rows: done in a few milliseconds.
    Quick,
    /// Files touched, many rows written, or an edit or document saved.
    Slow,
}

impl Lane {
    /// Every lane, each started in turn.
    pub(super) const ALL: [Self; 2] = [Self::Quick, Self::Slow];

    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Quick => "quick",
            Self::Slow => "slow",
        }
    }
}

/// What a write changes, for its order with the others: the photos it
/// writes (`image:<id>`) and the shared things it writes (`stacks`,
/// `albums`, `keywords`, `doc:<ns>/<key>`, `session:<id>`), or
/// everything.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Touches {
    every: bool,
    keys: BTreeSet<String>,
}

impl Touches {
    /// A write whose reach is not known: it keeps its place.
    pub(super) fn every() -> Self {
        Self {
            every: true,
            keys: BTreeSet::new(),
        }
    }

    /// The photos `images` and the shared things `shared`.
    pub(super) fn of<'a>(
        images: impl IntoIterator<Item = &'a str>,
        shared: impl IntoIterator<Item = String>,
    ) -> Self {
        Self {
            every: false,
            keys: images
                .into_iter()
                .map(|i| format!("image:{i}"))
                .chain(shared)
                .collect(),
        }
    }

    /// Whether the two writes share something: then they keep their order.
    pub(super) fn meets(&self, other: &Self) -> bool {
        self.every || other.every || !self.keys.is_disjoint(&other.keys)
    }
}

/// The place in the queue of the write `lane` starts now, if any: the
/// first of its lane that shares nothing with the writes `running` nor
/// with any write queued before it.
pub(super) fn next(
    lane: Lane,
    running: &[Touches],
    queue: impl IntoIterator<Item = (Lane, Touches)>,
) -> Option<usize> {
    let mut ahead: Vec<Touches> = Vec::new();
    for (at, (of, touches)) in queue.into_iter().enumerate() {
        if of == lane && !running.iter().chain(&ahead).any(|t| t.meets(&touches)) {
            return Some(at);
        }
        if touches.every {
            // Nothing passes it.
            return None;
        }
        ahead.push(touches);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photos(ids: &[&str]) -> Touches {
        Touches::of(ids.iter().copied(), [])
    }

    #[test]
    fn a_quick_write_passes_a_slow_one_on_other_photos() {
        let queue = [(Lane::Slow, photos(&["a"])), (Lane::Quick, photos(&["b"]))];
        assert_eq!(next(Lane::Quick, &[], queue.clone()), Some(1));
        // The slow one already running: still free.
        assert_eq!(
            next(Lane::Quick, &[photos(&["a"])], [queue[1].clone()]),
            Some(0)
        );
    }

    #[test]
    fn writes_to_the_same_photo_keep_their_order() {
        let queue = [
            (Lane::Slow, photos(&["a", "b"])),
            (Lane::Quick, photos(&["b"])),
        ];
        assert_eq!(next(Lane::Quick, &[], queue.clone()), None, "queued ahead");
        assert_eq!(
            next(Lane::Quick, &[photos(&["a", "b"])], [queue[1].clone()]),
            None,
            "running"
        );
        // A slow write never passes a quick one on its photo either.
        let queue = [(Lane::Quick, photos(&["a"])), (Lane::Slow, photos(&["a"]))];
        assert_eq!(next(Lane::Slow, &[], queue), None);
    }

    #[test]
    fn a_write_waiting_on_its_photo_holds_back_only_that_photo() {
        // The first quick write waits on the slow one: the second, on
        // another photo, goes; a third on the waiting one's photo waits.
        let queue = [
            (Lane::Slow, photos(&["a"])),
            (Lane::Quick, photos(&["a"])),
            (Lane::Quick, photos(&["c"])),
        ];
        assert_eq!(next(Lane::Quick, &[], queue.clone()), Some(2));
        assert_eq!(
            next(
                Lane::Quick,
                &[photos(&["a"])],
                [queue[1].clone(), queue[2].clone()]
            ),
            Some(1)
        );
        let queue = [
            (Lane::Slow, photos(&["a"])),
            (Lane::Quick, photos(&["a", "c"])),
            (Lane::Quick, photos(&["c"])),
        ];
        assert_eq!(next(Lane::Quick, &[], queue), None);
        // A lane free takes its first write.
        let queue = [(Lane::Slow, photos(&["a"])), (Lane::Slow, photos(&["a"]))];
        assert_eq!(next(Lane::Slow, &[], queue), Some(0));
    }

    #[test]
    fn a_write_of_unknown_reach_lets_nothing_pass() {
        let queue = [
            (Lane::Slow, Touches::every()),
            (Lane::Quick, photos(&["b"])),
        ];
        assert_eq!(next(Lane::Quick, &[], queue), None);
        assert_eq!(
            next(
                Lane::Quick,
                &[Touches::every()],
                [(Lane::Quick, photos(&["b"]))]
            ),
            None
        );
        // Nor passes anything.
        let queue = [
            (Lane::Slow, photos(&["a"])),
            (Lane::Quick, Touches::every()),
        ];
        assert_eq!(next(Lane::Quick, &[], queue), None);
    }

    #[test]
    fn shared_things_order_writes_as_photos_do() {
        let stacks = Touches::of([], ["stacks".to_string()]);
        let queue = [
            (Lane::Slow, stacks.clone()),
            (Lane::Quick, Touches::of(["a"], ["stacks".to_string()])),
        ];
        assert_eq!(next(Lane::Quick, &[], queue), None);
        assert!(!stacks.meets(&photos(&["a"])));
    }
}
