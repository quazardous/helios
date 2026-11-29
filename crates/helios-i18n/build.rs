//! Embeds the repository's catalogues (`i18n/<locale>/*.ftl`), so a build
//! carries them wherever it is installed.
//!
//! It watches the catalogue files themselves, not their directories: cargo
//! counts a directory's own time, and the bench box's fresh checkout gives
//! every directory a new one, which reran this script and rebuilt every
//! crate above on each job. Editing or removing a catalogue builds again;
//! a new catalogue file or locale directory is embedded once this file or a
//! watched catalogue changes (`touch crates/helios-i18n/build.rs`).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn sorted(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    paths.sort();
    paths
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let root = manifest.join("../../i18n");
    println!("cargo:rerun-if-changed=build.rs");
    let mut out = String::from("pub(crate) static BUILTIN: &[egui_pop_i18n::Catalogue] = &[\n");
    for dir in sorted(&root).into_iter().filter(|p| p.is_dir()) {
        let locale = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        for file in sorted(&dir) {
            if file.extension().is_some_and(|e| e == "ftl") {
                let name = file
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                let path = file.canonicalize().expect("a catalogue's path");
                println!("cargo:rerun-if-changed={}", path.display());
                writeln!(
                    out,
                    "    egui_pop_i18n::Catalogue::new({locale:?}, {name:?}, include_str!({:?})),",
                    path.display().to_string()
                )
                .expect("write to a string");
            }
        }
    }
    out.push_str("];\n");
    let dest = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets it")).join("builtin.rs");
    std::fs::write(dest, out).expect("write the embedded catalogues");
}
