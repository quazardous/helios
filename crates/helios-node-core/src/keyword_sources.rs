//! A keyword branch renamed or merged rewrites the saved import sources'
//! keywords too: the keywords a source's Apply adds to every photo it
//! imports (`[[source]]` → `choices.apply.keywords` in the person's
//! document `user/import-sources`, TOML). The rewrite is part of the
//! library step: its document change rides in the step's
//! [`Changes`](helios_vault::Changes), so the undo sets the document back
//! (where it still holds the step's text) with the photos' tags, and the
//! redo moves it again.
//!
//! Each rewrite of the document is announced on the node's bus as the
//! settings layers' writes are ([`LayerChanged`]), so the import window
//! reads it again rather than writing its stale copy back.

use helios_core::Bus;
use helios_vault::keywords::moved;
use helios_vault::{DocumentChange, Store, Vault};
use serde_json::json;

use crate::settings::{LayerChanged, SOURCE};

/// The person's document of the import window's saved sources (the
/// desktop's `IMPORT_SOURCES`).
pub const DOCUMENT: &str = "user/import-sources";

/// The sources' document with the branch `from` moved to `to` in every
/// saved source's Apply keywords (a merge's duplicates kept once, in
/// their first place), and how many sources changed; `None` when none
/// did, or the text does not read as TOML (left alone, logged).
pub fn rewrite(text: &str, from: &str, to: &str) -> Option<(String, usize)> {
    let mut doc: toml::Table = match toml::from_str(text) {
        Ok(d) => d,
        Err(e) => {
            log::warn!("{DOCUMENT}: not rewritten after the keyword move: {e}");
            return None;
        }
    };
    let mut changed = 0;
    let sources = doc.get_mut("source").and_then(toml::Value::as_array_mut);
    for source in sources.into_iter().flatten() {
        let keywords = source
            .get_mut("choices")
            .and_then(|c| c.get_mut("apply"))
            .and_then(|a| a.get_mut("keywords"))
            .and_then(toml::Value::as_array_mut);
        let Some(keywords) = keywords else {
            continue;
        };
        let mut out: Vec<toml::Value> = Vec::with_capacity(keywords.len());
        for k in keywords.iter() {
            let next = match k.as_str().and_then(|k| moved(k, from, to)) {
                Some(m) => toml::Value::String(m),
                None => k.clone(),
            };
            if !out.contains(&next) {
                out.push(next);
            }
        }
        if out != *keywords {
            *keywords = out;
            changed += 1;
        }
    }
    if changed == 0 {
        return None;
    }
    match toml::to_string(&doc) {
        Ok(text) => Some((text, changed)),
        Err(e) => {
            log::warn!("{DOCUMENT}: not rewritten after the keyword move: {e}");
            None
        }
    }
}

/// Rewrites the saved sources kept on the node for the branch `from`
/// moved to `to`: the document change for the step, and how many sources
/// changed; `None` when the node keeps no sources or none names the
/// branch. Announced on `bus` (when there is one) when written.
///
/// # Errors
/// The vault cannot read or write the document.
pub fn follow_move<S: Store>(
    vault: &Vault<S>,
    bus: Option<&Bus>,
    from: &str,
    to: &str,
) -> Result<Option<(DocumentChange, usize)>, String> {
    let Some(before) = vault.config_layer(DOCUMENT)? else {
        return Ok(None);
    };
    let Some((after, sources)) = rewrite(&before, from, to) else {
        return Ok(None);
    };
    vault.set_config_layer(DOCUMENT, Some(&after))?;
    announce(bus);
    log::info!("{DOCUMENT}: “{from}” moved to “{to}” in {sources} saved import source(s)");
    Ok(Some((
        DocumentChange {
            ns: helios_vault::settings::NS.into(),
            key: DOCUMENT.into(),
            before: Some(json!({ "toml": before })),
            after: Some(json!({ "toml": after })),
        },
        sources,
    )))
}

/// Whether a step's changes hold the sources' document: an undo or redo
/// of it is then announced too ([`announce`]).
pub fn touches(changes: &helios_vault::Changes) -> bool {
    changes
        .documents
        .iter()
        .any(|d| d.ns == helios_vault::settings::NS && d.key == DOCUMENT)
}

/// Tells the node's clients the sources' document changed.
pub fn announce(bus: Option<&Bus>) {
    let Some(bus) = bus else {
        return;
    };
    bus.publish(
        SOURCE,
        None,
        &LayerChanged {
            layer: DOCUMENT.to_string(),
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = r#"
[[source]]
connector = "local"
path = "/photos/cards"

[source.choices.apply]
keywords = ["Animals|Dog", "Trips", "Pets|Dog"]

[[source]]
connector = "local"
path = "/photos/other"

[source.choices.apply]
keywords = ["Trips"]
"#;

    fn keywords(text: &str) -> Vec<Vec<String>> {
        let doc: toml::Table = toml::from_str(text).unwrap();
        doc["source"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                s["choices"]["apply"]["keywords"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|k| k.as_str().unwrap().to_string())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_rename_moves_the_branch_in_the_sources_that_name_it() {
        let (text, n) = rewrite(DOC, "Animals", "Fauna").unwrap();
        assert_eq!(n, 1);
        assert_eq!(
            keywords(&text),
            [vec!["Fauna|Dog", "Trips", "Pets|Dog"], vec!["Trips"]]
        );
        assert!(text.contains("/photos/cards"), "the rest is kept");
    }

    #[test]
    fn a_merge_keeps_a_keyword_once() {
        let (text, n) = rewrite(DOC, "Animals", "Pets").unwrap();
        assert_eq!(n, 1);
        assert_eq!(keywords(&text)[0], ["Pets|Dog", "Trips"]);
    }

    #[test]
    fn nothing_named_or_unreadable_is_left_alone() {
        assert_eq!(rewrite(DOC, "Cities", "Towns"), None);
        assert_eq!(rewrite("not = [toml", "Trips", "Travel"), None);
        assert_eq!(rewrite("", "Trips", "Travel"), None);
    }
}
