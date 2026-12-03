//! The library's thumbnails: the cache beside the catalogue and the pool
//! that fills the library from it (see `helios_thumbs`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use helios_thumbs::{Job, Loader, Outcome, ThumbCache};

use crate::shell::Shell;

/// The setting that limits the cache's size, in MiB.
pub const CACHE_LIMIT: &str = "system.cache.thumbnails";

/// The cache's size limit, in bytes, from the resolved settings (a
/// machine setting: the machine's layer, or `--set`).
pub fn cache_limit(settings: &crate::config::Settings) -> u64 {
    settings.mib(CACHE_LIMIT)
}

/// Opens the cache of the library whose catalogue is `vault_file`
/// (`.cache/helios/thumbs` beside it, by the library's cache owner),
/// without listing its folder: the pool's
/// threads list it, so the interface thread never waits for it. It is
/// attached to the process's cache service.
///
/// # Errors
/// Its folder cannot be made.
pub fn open_cache(vault_file: &Path, limit: u64) -> Result<Arc<ThumbCache>, String> {
    let file = std::path::absolute(vault_file).unwrap_or_else(|_| vault_file.to_path_buf());
    let cache = ThumbCache::open_unlisted(
        &helios_node_core::photo_access::cache::Caches::of(&file).thumbs(),
        limit,
    )
    .map(Arc::new)?;
    // Counted on the Caches page, cleared by "Clear caches".
    cache.attach();
    Ok(cache)
}

/// Where the pool reads photo `id`'s thumbnail from on a cache miss: its
/// file (`path`), unless that is on another node or unknown; then the
/// thumbnail fetched from that node into `nodes` (the cache's `nodes/`
/// folder, `helios_node_core::shared::thumbs_dir`), when there is one.
pub fn source(nodes: Option<&Path>, id: &str, path: Option<&PathBuf>) -> Option<PathBuf> {
    match path {
        Some(p) if !helios_vault::is_remote(p) => Some(p.clone()),
        _ => nodes
            .map(|dir| helios_node_core::shared::remote_thumb(dir, id))
            .filter(|f| f.is_file()),
    }
}

/// Starts filling the library's thumbnails: every image without one, the
/// cache first (an offline photo shows its cached thumbnail), its file
/// read on a miss (`files`: where each image's file is), the cells in
/// view first. Cells whose textures were freed (beyond the textures'
/// budget) are read again from the cache when they come back in view;
/// Compare asks the cache's large entries for its first paint. The pool
/// stops when the returned loader is dropped.
pub fn start(shell: &Shell, cache: Option<Arc<ThumbCache>>, files: &[(String, PathBuf)]) -> Loader {
    let sink = shell.library_thumbnails();
    let cache_for_frames = cache.clone();
    // The thumbnails fetched from other nodes, for their photos.
    let nodes = cache
        .as_ref()
        .map(|c| helios_node_core::shared::thumbs_dir_of(c.dir()));
    let loader = Loader::start(
        cache,
        helios_thumbs::workers(),
        move |id, outcome| match outcome {
            Outcome::Thumb(rgb) => sink.send_srgb(id.to_string(), rgb),
            Outcome::Large(rgb) => sink.send_large(id.to_string(), rgb),
            Outcome::NoPreview => sink.send_no_preview(id.to_string()),
            // Said over the placeholder and logged once by the library
            // (`crate::no_picture`).
            Outcome::Unavailable => sink.send_unavailable(id.to_string()),
            Outcome::Failed(e) => sink.send_failed(id.to_string(), e),
        },
    );
    let mut library = shell.library_mut();
    // The cells drawn without a thumbnail are read from the cache on the
    // frame that drew them; the pool reads the rest.
    library.set_thumb_cache(cache_for_frames);
    let paths: std::collections::HashMap<&str, &PathBuf> =
        files.iter().map(|(id, p)| (id.as_str(), p)).collect();
    // A placeholder shown for a photo whose thumbnail came from its node
    // since (an exchange while the pool was away) is read again.
    let came: Vec<String> = match nodes.as_deref() {
        Some(dir) => library
            .entries
            .iter()
            .filter(|e| library.has_placeholder(&e.id))
            .filter(|e| helios_node_core::shared::remote_thumb(dir, &e.id).is_file())
            .map(|e| e.id.clone())
            .collect(),
        None => Vec::new(),
    };
    for id in &came {
        library.forget_placeholder(id);
    }
    let jobs: Vec<Job> = library
        .entries
        .iter()
        .filter(|e| !library.has_thumbnail(&e.id))
        .map(|e| Job {
            id: e.id.clone(),
            path: source(nodes.as_deref(), &e.id, paths.get(e.id.as_str()).copied()),
        })
        .collect();
    loader.load(jobs);
    // The cells already in view, then each change of them.
    loader.prefer(&library.in_view());
    library.set_on_view(loader.preferrer());
    library.set_on_large(loader.larger());
    loader
}

/// Reads again the thumbnails of the photos `ids`, fetched from other
/// nodes into `nodes` (the link watch's `helios.node.thumbs.arrived`):
/// a cell that shows its placeholder, or nothing yet, gets the
/// thumbnail, with no restart. How many were asked.
pub fn arrived(shell: &mut Shell, loader: &Loader, nodes: &Path, ids: &[String]) -> usize {
    let mut library = shell.library_mut();
    let jobs: Vec<Job> = ids
        .iter()
        .filter(|id| library.entry(id).is_some())
        .filter_map(|id| {
            let file = helios_node_core::shared::remote_thumb(nodes, id);
            file.is_file().then(|| Job {
                id: id.clone(),
                path: Some(file),
            })
        })
        .collect();
    for job in &jobs {
        library.forget_placeholder(&job.id);
    }
    let jobs: Vec<Job> = jobs
        .into_iter()
        .filter(|j| !library.has_thumbnail(&j.id))
        .collect();
    let asked = jobs.len();
    loader.load(jobs);
    asked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_photo_on_another_node_reads_the_thumbnail_fetched_from_it() {
        let dir = std::env::temp_dir().join(format!("hl-thumb-src-{}", std::process::id()));
        let nodes = dir.join("nodes");
        std::fs::create_dir_all(&nodes).unwrap();
        let id = "ab".repeat(32);
        let remote = PathBuf::from(format!("helios-node:nas/uuid:p/2026/{id}.cr3"));
        // Not fetched yet: nothing to read.
        assert_eq!(source(Some(&nodes), &id, Some(&remote)), None);
        let fetched = helios_node_core::shared::remote_thumb(&nodes, &id);
        std::fs::write(&fetched, b"\xFF\xD8").unwrap();
        assert_eq!(
            source(Some(&nodes), &id, Some(&remote)),
            Some(fetched.clone())
        );
        // Offline (no file at hand): the fetched thumbnail still.
        assert_eq!(source(Some(&nodes), &id, None), Some(fetched));
        // A file here is read itself.
        let local = PathBuf::from("/photos/a.cr3");
        assert_eq!(source(Some(&nodes), &id, Some(&local)), Some(local));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
