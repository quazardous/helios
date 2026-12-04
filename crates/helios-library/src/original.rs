//! Where a photo's original is read from, for the library's own readers
//! (the culling and capture backfills): never picked here. The caller
//! passes an [`Original`], which asks the node's photo-access layer
//! (`docs/design/photo-access.md`): it ranks the copies by the read order,
//! reaches a card's copy when it is plugged in, and says why a photo
//! cannot be read now in its own words ("On Ann's card, unplugged").

use std::collections::BTreeMap;
use std::path::PathBuf;

use helios_vault::ImageId;

/// The file to read photo `id`'s original from, or why it cannot be read
/// now: the photo-access layer's reason, in its words.
pub type Original<'a> = dyn Fn(&ImageId) -> Result<PathBuf, String> + 'a;

/// The photos a run passed over, counted by the layer's reason, so each
/// reason is said once per run ("On cloudy, offline: 1841 photos"), not
/// once per photo.
#[derive(Debug, Default)]
pub struct Passed(BTreeMap<String, u64>);

impl Passed {
    /// One more photo passed over, for `why`.
    pub fn add(&mut self, why: String) {
        *self.0.entry(why).or_default() += 1;
    }

    /// One line per reason, the most frequent first.
    pub fn lines(&self) -> Vec<String> {
        let mut counted: Vec<(&String, &u64)> = self.0.iter().collect();
        counted.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        counted
            .into_iter()
            .map(|(why, n)| format!("{why}: {n} photo{}", if *n == 1 { "" } else { "s" }))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasons_are_said_once_each_most_frequent_first() {
        let mut passed = Passed::default();
        passed.add("On cloudy, offline".into());
        passed.add("On EOS_DIGITAL, unplugged".into());
        passed.add("On cloudy, offline".into());
        assert_eq!(
            passed.lines(),
            [
                "On cloudy, offline: 2 photos",
                "On EOS_DIGITAL, unplugged: 1 photo"
            ]
        );
    }
}
