//! A photo turned by the user (`docs/design/library.md`, L9): the
//! [`ROTATION`] field, quarter turns clockwise on top of the file's EXIF
//! orientation, as Lightroom's and darktable's "rotate" in the library.
//!
//! [`Vault::rotate`] turns photos left, right or back to the file's
//! orientation in one transaction, with an audit row per photo, and
//! returns the step ([`Changes`]) that [`Vault::revert`] undoes. No file
//! is touched and no pixel decoded: the views turn what they show.

use crate::AuditEntry;
use crate::catalog::FieldChanged;
use crate::undo::{Change, Changes, rows_of};
use crate::{ImageId, Store, Vault};

pub use crate::fields::ROTATION;

/// How photos are turned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// A quarter turn counter-clockwise (Lightroom's "Rotate Left").
    Left,
    /// A quarter turn clockwise (Lightroom's "Rotate Right").
    Right,
    /// Back to the file's own orientation (darktable's "reset rotation").
    Reset,
}

impl Turn {
    /// `left`, `right` or `reset`.
    ///
    /// # Errors
    /// Any other word.
    pub fn parse(word: &str) -> Result<Self, String> {
        match word {
            "left" => Ok(Self::Left),
            "right" => Ok(Self::Right),
            "reset" => Ok(Self::Reset),
            other => Err(format!("`turn`: `{other}` is not left, right or reset")),
        }
    }

    /// The quarter turns clockwise after this turn, from `now` (0 to 3).
    pub fn from(self, now: u8) -> u8 {
        match self {
            Self::Left => (now + 3) % 4,
            Self::Right => (now + 1) % 4,
            Self::Reset => 0,
        }
    }
}

/// A photo's quarter turns clockwise, as the field holds them (0 when
/// none).
pub fn quarter_turns(value: Option<&serde_json::Value>) -> u8 {
    value
        .and_then(serde_json::Value::as_i64)
        .map_or(0, |n| u8::try_from(n.rem_euclid(4)).unwrap_or(0))
}

/// How each EXIF orientation tag (1 to 8) turns the stored picture into
/// the one seen: a matrix on (x, y), y pointing down, by tag.
const SEEN: [[[i8; 2]; 2]; 8] = [
    [[1, 0], [0, 1]],   // 1: as stored
    [[-1, 0], [0, 1]],  // 2: mirrored left to right
    [[-1, 0], [0, -1]], // 3: turned 180 degrees
    [[1, 0], [0, -1]],  // 4: mirrored top to bottom
    [[0, 1], [1, 0]],   // 5: transposed
    [[0, -1], [1, 0]],  // 6: turned 90 degrees clockwise
    [[0, -1], [-1, 0]], // 7: transversed
    [[0, 1], [-1, 0]],  // 8: turned 90 degrees counter-clockwise
];

/// The EXIF orientation tag (1 to 8) of a picture whose file says
/// `exif` once the user turned it `turns` quarters clockwise in the
/// library: what a `flip` step at its default is given, so the darkroom
/// and an export show the photo turned as the library does. A tag out of
/// range counts as 1 (as stored).
pub fn compose(exif: u8, turns: u8) -> u8 {
    const QUARTER: [[i8; 2]; 2] = [[0, -1], [1, 0]];
    let mul = |a: [[i8; 2]; 2], b: [[i8; 2]; 2]| {
        [
            [
                a[0][0] * b[0][0] + a[0][1] * b[1][0],
                a[0][0] * b[0][1] + a[0][1] * b[1][1],
            ],
            [
                a[1][0] * b[0][0] + a[1][1] * b[1][0],
                a[1][0] * b[0][1] + a[1][1] * b[1][1],
            ],
        ]
    };
    let start = if (1..=8).contains(&exif) { exif } else { 1 };
    let mut seen = SEEN[usize::from(start - 1)];
    for _ in 0..turns % 4 {
        seen = mul(QUARTER, seen);
    }
    SEEN.iter()
        .position(|m| *m == seen)
        .and_then(|i| u8::try_from(i + 1).ok())
        .expect("the eight orientations are closed under quarter turns")
}

impl<S: Store> Vault<S> {
    /// Turns photos, by `who` at `now`, in one transaction: each photo's
    /// [`ROTATION`] moves by `turn` (none left at 0: the field is
    /// cleared), with its audit row; a photo named twice turns once.
    /// Returns the step; photos already so (a reset of an unturned
    /// photo) are left out. An unknown image fails the whole step.
    pub fn rotate(
        &self,
        ids: &[ImageId],
        turn: Turn,
        who: &str,
        now: u64,
    ) -> Result<Changes, String> {
        let (changes, events) = self.transaction(|store| {
            let mut images = Vec::new();
            let mut events = Vec::new();
            let mut seen = std::collections::BTreeSet::new();
            for id in ids.iter().filter(|id| seen.insert(**id)) {
                let before =
                    rows_of(&*store, id)?.ok_or_else(|| format!("no image {}", id.hex()))?;
                let old = store.field(id, ROTATION)?;
                let turns = turn.from(quarter_turns(old.as_ref()));
                let new = (turns > 0).then(|| serde_json::Value::from(turns));
                if old == new {
                    continue;
                }
                store.set_field(id, ROTATION, new.as_ref())?;
                let audit = store.add_audit(&AuditEntry {
                    seq: 0,
                    at: now,
                    who: who.into(),
                    job: None,
                    image: *id,
                    field: ROTATION.into(),
                    old: old.clone(),
                    new: new.clone(),
                })?;
                events.push(FieldChanged {
                    image: id.hex(),
                    field: ROTATION.into(),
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
            Ok((
                Changes {
                    images,
                    ..Changes::default()
                },
                events,
            ))
        })?;
        if let Some(bus) = &self.bus {
            for event in &events {
                bus.publish("vault", None, event);
            }
        }
        if !changes.is_empty() {
            self.catalog.lock().expect("catalog lock").version += 1;
        }
        Ok(changes)
    }
}

#[cfg(test)]
mod tests {
    use super::compose;

    #[test]
    fn quarter_turns_compose_with_every_exif_orientation() {
        // An upright picture turned right, upside down, left.
        assert_eq!(
            [0, 1, 2, 3].map(|t| compose(1, t)),
            [1, 6, 3, 8],
            "an upright picture"
        );
        // A camera held on its side (6) turned right: upside down.
        assert_eq!(compose(6, 1), 3);
        assert_eq!(compose(8, 1), 1);
        // A mirrored picture stays mirrored: mirrored then turned right
        // is transversed.
        assert_eq!(compose(2, 1), 7);
        assert_eq!(compose(5, 2), 7);
        for exif in 1..=8 {
            assert_eq!(compose(exif, 0), exif, "{exif} unturned");
            assert_eq!(compose(exif, 4), exif, "{exif} turned a full circle");
            for turns in 0..4 {
                let turned = compose(exif, turns);
                assert!((1..=8).contains(&turned));
                // Turned back, the file's own orientation again.
                assert_eq!(compose(turned, 4 - turns), exif, "{exif} by {turns}");
                // Two turns are one of their sum.
                assert_eq!(compose(compose(exif, turns), 1), compose(exif, turns + 1));
            }
        }
        // Out of range: as stored.
        assert_eq!(compose(0, 1), 6);
        assert_eq!(compose(9, 0), 1);
    }
}
