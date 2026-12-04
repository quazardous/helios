//! The photo-access guard, part of `cargo xtask check`: a photo's copies
//! are listed (`locations(`) only by the vault, the photo-access layer and
//! the files of `xtask/allow/photo-locations.toml`
//! (docs/design/photo-access.md, section 7.3).
//!
//! Clippy bans the entry points that pick a photo's copy or read its file
//! (the workspace's `clippy.toml`), but it cannot see a copy picked by
//! hand: `vault.locations(id)` followed by `.is_file()`. This guard greps
//! `locations(` in the Rust sources under `crates/*/src` and
//! `plugins/*/*/src`. Test code is exempt (`#[cfg(test)]` items, `tests/`
//! folders, fixture files), and comments and string literals are not code.
//!
//! The files that list a photo's copies for another purpose than reading
//! its bytes (a trash, a backup, an import, the storage view) are allowed,
//! each with its reason. The list only shrinks: an entry whose file no
//! longer lists any copy is reported, so it is removed with the code.

use std::path::Path;

use crate::vault_access::{
    Allowed, Hit, parse_allow_list, sources, strip_comments_and_strings, strip_tests,
};

/// The allow-list, relative to the workspace root.
pub const ALLOW_LIST: &str = "xtask/allow/photo-locations.toml";

/// Where the copies are listed by right: the vault (its crates) and the
/// photo-access layer.
const OWNERS: &[&str] = &[
    "crates/helios-vault/",
    "crates/helios-vault-sqlite/",
    "crates/helios-node-core/src/photo_access/",
];

/// What the guard looks for, in code.
const LISTING: &str = "locations(";

/// Runs the guard over the workspace at `root`.
pub fn problems(root: &Path) -> Vec<String> {
    let allow = match std::fs::read_to_string(root.join(ALLOW_LIST)) {
        Ok(text) => match parse_allow_list(&text) {
            Ok(list) => list,
            Err(e) => return vec![format!("{ALLOW_LIST}: {e}")],
        },
        Err(e) => return vec![format!("{ALLOW_LIST}: {e}")],
    };
    let mut hits = Vec::new();
    for file in sources(root) {
        let rel = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        if exempt(&rel) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        hits.extend(scan(&rel, &text));
    }
    judge(&hits, &allow)
}

/// Whether a relative path is outside the guard: an owner of the copies,
/// a `tests/` folder or a test module's file.
fn exempt(rel: &str) -> bool {
    if OWNERS.iter().any(|o| rel.starts_with(o)) {
        return true;
    }
    crate::vault_access::exempt_test_path(rel)
}

/// The listings of a photo's copies in one file, test code excepted.
pub fn scan(rel: &str, text: &str) -> Vec<Hit> {
    let code = strip_tests(&strip_comments_and_strings(text));
    code.lines()
        .enumerate()
        .filter(|(_, line)| {
            line.match_indices(LISTING).any(|(at, _)| {
                // `locations(` as a call, not the end of a longer name
                // (`known_locations(`, `copy_locations(` are their own).
                !line[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_')
            })
        })
        .map(|(i, _)| Hit {
            path: rel.to_string(),
            line: i + 1,
            what: LISTING,
        })
        .collect()
}

/// Turns the hits and the allow-list into problems: every hit outside the
/// list, and every list entry that no longer matches a hit.
pub fn judge(hits: &[Hit], allow: &[Allowed]) -> Vec<String> {
    let mut problems: Vec<String> = hits
        .iter()
        .filter(|h| !allow.iter().any(|a| a.path == h.path))
        .map(|h| {
            format!(
                "{}:{}: `{}` outside the vault and the photo-access layer: ask the layer for the photo's bytes (helios.photo.rendition.get), or, to list its copies for another purpose, add the file to {ALLOW_LIST} with its reason",
                h.path, h.line, h.what
            )
        })
        .collect();
    problems.extend(
        allow
            .iter()
            .filter(|a| !hits.iter().any(|h| h.path == a.path))
            .map(|a| {
                format!(
                    "{ALLOW_LIST}: `{}` no longer lists a photo's copies: remove its entry",
                    a.path
                )
            }),
    );
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allow(path: &str) -> Allowed {
        Allowed {
            path: path.into(),
            reason: "a reason".into(),
        }
    }

    #[test]
    fn a_copy_listed_outside_the_layer_fails() {
        let src = "fn f() {\n    let l = vault.locations(&id)?;\n}\n";
        let hits = scan("crates/helios-gui/src/a.rs", src);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].line, 2);
        let problems = judge(&hits, &[]);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("photo-access layer"), "{problems:?}");
    }

    #[test]
    fn an_allowed_file_passes_and_a_stale_entry_is_reported() {
        let src = "fn f() { vault.locations(&id) }\n";
        let hits = scan("crates/helios-library/src/trash.rs", src);
        assert!(judge(&hits, &[allow("crates/helios-library/src/trash.rs")]).is_empty());
        let stale = judge(&[], &[allow("crates/helios-library/src/trash.rs")]);
        assert_eq!(stale.len(), 1);
        assert!(stale[0].contains("remove its entry"), "{stale:?}");
    }

    #[test]
    fn comments_strings_tests_and_longer_names_are_not_listings() {
        let src = "// vault.locations(&id)\n\
                   fn f() { let s = \"locations(\"; known_locations(&x); }\n\
                   #[cfg(test)]\nmod tests { fn g() { vault.locations(&id); } }\n";
        assert!(scan("crates/helios-gui/src/a.rs", src).is_empty());
    }

    #[test]
    fn the_vault_and_the_layer_own_the_copies() {
        assert!(exempt("crates/helios-vault/src/lib.rs"));
        assert!(exempt(
            "crates/helios-node-core/src/photo_access/drivers.rs"
        ));
        assert!(exempt("crates/helios-gui/tests/it/a.rs"));
        assert!(!exempt("crates/helios-node-core/src/shared.rs"));
    }
}
