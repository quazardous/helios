//! Rename…, Move to Folder… and Find Missing Folder… (L15): the only
//! commands that move photos' files on disk (a drop on a physical folder
//! never does). Each asks the host (`library.write`): Rename and Move
//! are previewed by the node first (the new names and their collisions)
//! and asked before anything moves; confirmed, the node runs them as a
//! journaled job (`helios_library::files`), its progress in the
//! activity, its end said in the bell. Find Missing Folder relinks the
//! photos of a folder gone missing to its new place.

use crate::library::Library;
use crate::library_write::WriteAsk;

/// Renames photos' files by a pattern of the import's (`images`, else the
/// selection; `pattern`, else asked), their sidecars along: previewed and
/// asked first unless `confirmed`.
pub const RENAME_FILES_COMMAND: &str = "library.renameFiles";

/// Moves photos' files to a folder of this computer (`images`, else the
/// selection; `folder`, else asked), their sidecars along: previewed and
/// asked first unless `confirmed`.
pub const MOVE_TO_FOLDER_COMMAND: &str = "library.moveToFolder";

/// Points the photos of a missing folder (`from`) at its new place
/// (`to`, else asked), then looks for the rest there by content.
pub const FIND_MISSING_FOLDER_COMMAND: &str = "library.findMissingFolder";

/// The pattern Rename… offers first: the capture date and a sequence.
pub const DEFAULT_PATTERN: &str = "{date}-{seq}";

/// What a file command does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilesAction {
    Rename(String),
    Move(String),
    /// A missing folder (`from`) found at `to`.
    Relink {
        from: String,
        to: String,
    },
}

/// Photos whose files the user asked renamed, moved or relinked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilesAsk {
    /// None for a relink.
    pub images: Vec<String>,
    pub action: FilesAction,
    /// Answered yes already: run it; else preview and ask first.
    pub confirmed: bool,
}

impl Library {
    /// Queues `images` (those shown), else the selection, to have their
    /// files renamed or moved by the host; how many photos.
    ///
    /// # Errors
    /// No photo, or an empty pattern or folder.
    pub fn ask_files(
        &mut self,
        images: Option<Vec<String>>,
        action: FilesAction,
        confirmed: bool,
    ) -> Result<usize, String> {
        match &action {
            FilesAction::Rename(t) | FilesAction::Move(t) if t.trim().is_empty() => {
                return Err("an empty pattern or folder".into());
            }
            FilesAction::Relink { from, to } => {
                if from.trim().is_empty() || to.trim().is_empty() {
                    return Err("`from` and `to` are both needed".into());
                }
                self.ask_write(WriteAsk::Files(FilesAsk {
                    images: Vec::new(),
                    action,
                    confirmed: true,
                }));
                return Ok(0);
            }
            _ => {}
        }
        let keys = match images {
            Some(ids) => {
                let keys: Vec<String> = ids.into_iter().filter(|i| self.holds(i)).collect();
                if keys.is_empty() {
                    return Err("none of the `images` is in the library".into());
                }
                keys
            }
            None => self.targets()?,
        };
        let count = keys.len();
        self.ask_write(WriteAsk::Files(FilesAsk {
            images: keys,
            action,
            confirmed,
        }));
        Ok(count)
    }

    #[cfg(test)]
    pub(crate) fn asked_files(&mut self) -> Vec<FilesAsk> {
        self.asked(|w| match w {
            WriteAsk::Files(a) => Some(a.clone()),
            _ => None,
        })
    }
}
