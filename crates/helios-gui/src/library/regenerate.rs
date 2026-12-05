//! "Regenerate Thumbnails": photos' cached renditions dropped and made
//! again from their file, for a thumbnail made badly once (a phone's
//! Ultra HDR gain map read for its picture by an older reader).
//!
//! The command asks; the host's thumbnail pool does the work on its
//! threads (`helios_thumbs::Loader::regenerate`): the photo-access layer
//! drops its renditions of the photos on each tier (`photo.forget`), and
//! each thumbnail is asked again as a miss. Meanwhile the cells show their
//! loading state, never the old entry.

use super::Library;

/// Makes photos' thumbnails again (`ids`: photo ids, else the selection).
pub const REGENERATE_COMMAND: &str = "renditions.regenerate";

/// The category the command is declared in: the photo doctor's, which
/// gathers the commands that mend a photo's derived data (a toolbox of
/// them is to come).
pub const REGENERATE_CATEGORY: &str = "Doctor";

impl Library {
    /// Asks the thumbnails of `ids` (else the selection) made again: each
    /// photo's pictures held are dropped, its cell shows its loading
    /// state until the new thumbnail comes, and the host's pool is asked
    /// ([`Library::take_regenerate`]); how many photos.
    ///
    /// # Errors
    /// None of the photos named is in the library, or nothing selected.
    pub fn regenerate_thumbnails(&mut self, ids: Option<Vec<String>>) -> Result<usize, String> {
        let keys = self.named_or_targets(ids)?;
        for id in &keys {
            self.textures.forget(id);
            self.large_textures.remove(id);
            self.large_asked.remove(id);
            self.unavailable.remove(id);
            self.set_no_picture(id, None);
            self.regenerating.insert(id.clone());
            if !self.regenerate_asked.contains(id) {
                self.regenerate_asked.push(id.clone());
            }
        }
        Ok(keys.len())
    }

    /// The thumbnails asked made again since the last call, for the
    /// host's pool.
    pub fn take_regenerate(&mut self) -> Vec<String> {
        std::mem::take(&mut self.regenerate_asked)
    }

    /// Whether photo `id`'s thumbnail is being made again: its cell shows
    /// its loading state.
    pub fn regenerating(&self, id: &str) -> bool {
        self.regenerating.contains(id)
    }
}
