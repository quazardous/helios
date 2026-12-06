//! Helios's private commands: those whose arguments or results carry
//! private data, as egui-pop's `CommandSpec::private` means it: places,
//! people, accounts, absolute paths and file names.
//!
//! The list is kept here, in one place, so a review sees it whole:
//!
//! - each command in [`PRIVATE`] is declared `.private()` to egui-pop
//!   (`plugins::declared`): an agent whose grant withholds
//!   private data (the Agents page's "Private data" switch, egui-pop's
//!   `Grant::private`) is refused it, the user never;
//! - its arguments are left out of the journal ([`redact`], applied by
//!   the host where egui-pop's events go on Helios's bus): the journal is
//!   what agents, the log's trace and a bug report read, and none of them
//!   needs the path or the account to follow what ran.
//!
//! A command's result is not redacted: egui-pop's MCP bridge reads a
//! queued command's result back from the journal's `command.done`, so an
//! agent allowed private data would lose it. That gap is egui-pop's to
//! close (a result answered on the call, the journal's entry redacted).

use serde_json::{Value as Json, json};

/// What a private command's arguments are replaced with in the journal.
pub const REDACTED: &str = "<private>";

/// Every command of Helios whose arguments or results carry private
/// data, by what they carry.
pub const PRIVATE: &[&str] = &[
    // Absolute paths and file names: folders, files, workspaces, exports.
    "calibrate.open",
    "device.download",
    "gui.record.start",
    "gui.snapshot",
    "health.findings",
    "helios.app.reset.plan",
    "helios.library.choose",
    "helios.library.unreachable.state",
    // Declared `.private()` by `workflow_queue::Commands` itself; listed
    // here so the journal loses its `out` folder too.
    "helios.workflow.submit",
    "init.apply",
    "init.libraryFolder",
    // A folder of any node, named by its path.
    "library.browse",
    "library.chooseFolder",
    "library.copyFiles",
    "library.export",
    // The folders a missing folder moved from and to.
    "library.findMissingFolder",
    "library.folder",
    "library.importFiles",
    "library.importSource",
    "library.importWindow",
    "library.importWith",
    // The folder the photos' files move to.
    "library.moveToFolder",
    "library.openFolder",
    "library.pasteFiles",
    "library.scanFolder",
    "library.volumes",
    "metadata.read",
    "profile.export",
    "profile.import",
    "theme.exportMerged",
    "workbench.quickOpen.go",
    "workspace.importParts",
    "workspace.new",
    "workspace.open",
    "workspace.parts",
    // Accounts: their names, addresses, tokens and OAuth clients.
    "import.accounts",
    "import.connection",
    "import.connectionAnswer",
    "import.disconnect",
    "import.history.list",
    "import.oauthClients",
    "import.reconnect",
    "import.renameAccount",
    "import.setOAuthClient",
    "import.signOut",
    "import.sources.add",
    // People and places: metadata (creator, title, description),
    // keywords, album names and the filters naming them.
    "library.collection.create",
    "library.collection.list",
    "library.collection.rename",
    "library.filter.apply",
    "library.filter.pin",
    "library.filter.recent",
    "library.filter.set",
    "library.keyword",
    "library.keyword.add",
    "library.keyword.list",
    "library.keyword.merge",
    "library.keyword.remove",
    "library.keyword.rename",
    "library.keyword.synonyms",
    "library.marks.copy",
    "library.marks.paste",
    "library.metadata.get",
    "library.metadata.set",
    "library.metadata.template.apply",
    "library.metadata.template.list",
    "library.metadata.template.save",
    "library.quick.create",
    "library.quick.list",
    "library.quick.rename",
    "library.quick.saveAs",
];

/// The setting that lets every agent read private data without a grant
/// (`helios_shell::settings`), off by default: protection on.
pub const AGENTS_UNGUARDED: &str = "agents.private_without_grant";

/// Whether the user switched the agents' privacy check off
/// ([`AGENTS_UNGUARDED`], off by default), as the Settings app keeps it.
pub fn agents_unguarded(app: &egui_pop::api::AppHandle) -> bool {
    let store = app.store();
    let store = store
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    store
        .get(&format!("settings/{AGENTS_UNGUARDED}"))
        .and_then(|e| e.value.as_bool())
        .unwrap_or(false)
}

/// Whether `origin` reads private data in Helios's own agent answers:
/// the photos' masked fields and the private terms of a photo search
/// (`agent_state`), the queue's file names (`workflow_queue`). Its grant
/// says so (`egui_pop_agent::grants::reads_private`), unless the user
/// switched the check off ([`agents_unguarded`]): the one place both the
/// masking and the refusal ask, so they never disagree.
pub fn agent_reads_private(
    app: &egui_pop::api::AppHandle,
    origin: &egui_pop::model::commands::Origin,
) -> bool {
    agents_unguarded(app) || egui_pop_agent::grants::reads_private(app, origin)
}

/// Whether `command` carries private data ([`PRIVATE`]).
pub fn is_private(command: &str) -> bool {
    PRIVATE.contains(&command)
}

/// An egui-pop event as the journal keeps it: a private command's
/// dispatch with its arguments replaced by [`REDACTED`]; a bridge call
/// running a private command (`commands.run`, the `debug.call` step and
/// its `.vetoed`, a `debug.call.refused`) with the command's arguments
/// and the call's error replaced too; any other event as it is.
///
/// A call is private when its command is in [`PRIVATE`] or when egui-pop
/// marked it so (`"private": true`, for any command declared
/// `.private()`).
pub fn redact(name: &str, data: Json) -> Json {
    match name {
        "command.dispatched" => match data["command"].as_str() {
            Some(command) if is_private(command) => {
                json!({ "command": command, "args": REDACTED, "private": true })
            }
            _ => data,
        },
        // The step's events: the call it was asked with under `args`.
        "debug.call" | "debug.call.vetoed" => redact_call(data, &["args"]),
        // The refusal: the call's own fields.
        "debug.call.refused" => redact_call(data, &[]),
        _ => data,
    }
}

/// A bridge call's event with a private command's arguments replaced by
/// [`REDACTED`]: the call sits under `at` in `data`; the call's error
/// (which may name what it was given) goes too.
fn redact_call(mut data: Json, at: &[&str]) -> Json {
    let marked = data["private"] == Json::Bool(true);
    let call = at.iter().fold(&mut data, |d, k| &mut d[*k]);
    if call["collector"] != "commands" || call["action"] != "run" {
        return data;
    }
    let listed = call["args"]["id"].as_str().is_some_and(is_private);
    if !(marked || listed) {
        return data;
    }
    if call["args"].is_object() {
        call["args"]["args"] = Json::from(REDACTED);
    } else {
        call["args"] = Json::from(REDACTED);
    }
    if let Some(e) = data.get_mut("error") {
        *e = Json::from(REDACTED);
    }
    data["private"] = Json::Bool(true);
    data
}

/// A photo's fields that name a file, a person or a place, each with the
/// terms of the Library's search (`helios_vault::rules::RULE_FIELDS`)
/// that read it. An agent withheld private data reads these fields as
/// [`REDACTED`] (`helios.library.photos`) and may not search with these
/// terms: the masking and the refusal read the same list.
pub const PHOTO_FIELDS: &[(&str, &[&str])] = &[
    ("name", &["text"]),
    ("path", &["folder"]),
    ("title", &["title"]),
    ("description", &["description"]),
    ("creator", &[]),
    ("copyright", &[]),
    ("tags", &["tag", "keyword", "text"]),
    // Where it was taken: a place.
    ("gps_lat", &["gps"]),
    ("gps_lon", &[]),
    ("gps_alt", &[]),
];

/// Search terms naming people or places that no photo field shows: an
/// album (album names are private, `library.collection.list`), a virtual
/// folder (its path is named by the user, like an album) and an import
/// session (its source or account, `import.history.list`).
pub const PRIVATE_TERMS: &[&str] = &["album", "vfolder", "import"];

/// Search terms that name no file, person or place: marks, dates, the
/// camera and its settings, where the copies are, backups and culling.
/// A term in neither list (a field the vault gains) counts as private
/// until it is sorted here.
pub const PUBLIC_TERMS: &[&str] = &[
    "rating",
    "label",
    "flag",
    "captured",
    "imported",
    "camera",
    "make",
    "lens",
    "file_type",
    "iso",
    "focal_length",
    "aperture",
    "shutter",
    "focus",
    "clip_white",
    "clip_black",
    "presence",
    "backup",
    "cull",
];

/// Whether the search term `field` (a rule field's name) reads private
/// data: one of [`PHOTO_FIELDS`]' terms, of [`PRIVATE_TERMS`], or any
/// term not known public ([`PUBLIC_TERMS`]).
pub fn is_private_term(field: &str) -> bool {
    !PUBLIC_TERMS.contains(&field)
        || PRIVATE_TERMS.contains(&field)
        || PHOTO_FIELDS.iter().any(|(_, terms)| terms.contains(&field))
}

/// The private terms a search's rules use ([`is_private_term`]), each
/// once, in the order they come.
pub fn private_terms(rule: &helios_vault::rules::Rule) -> Vec<&'static str> {
    fn walk(rule: &helios_vault::rules::Rule, out: &mut Vec<&'static str>) {
        match rule {
            helios_vault::rules::Rule::Group { rules, .. } => {
                for r in rules {
                    walk(r, out);
                }
            }
            helios_vault::rules::Rule::Condition(c) => {
                if is_private_term(c.field.name) && !out.contains(&c.field.name) {
                    out.push(c.field.name);
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(rule, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The commands of the English catalogue (generated from Helios's
    /// declarations), each with the arguments its title names in
    /// backticks.
    fn catalogue() -> Vec<(String, Vec<String>)> {
        let ftl = include_str!("../../../i18n/en/commands.ftl");
        let mut out: Vec<(String, Vec<String>)> = Vec::new();
        for line in ftl.lines() {
            if let Some(id) = line.strip_prefix("command-") {
                let id = id.trim_end_matches(" =").trim().replace('-', ".");
                out.push((id, Vec::new()));
            } else if let Some(title) = line.trim().strip_prefix(".title = ")
                && let Some((_, args)) = out.last_mut()
            {
                args.extend(title.split('`').skip(1).step_by(2).map(String::from));
            }
        }
        out
    }

    /// Arguments that name a file, a folder or an account.
    const PRIVATE_ARGS: &[&str] = &["path", "paths", "folder", "source", "account", "item"];

    /// Commands taking such an argument that is not private data, and why.
    const NOT_PRIVATE: &[(&str, &str)] = &[
        ("param.copyPath", "`path` names a value, not a file"),
        ("param.copyValue", "`path` names a value, not a file"),
        ("param.get", "`path` names a value, not a file"),
        ("param.paste", "`path` names a value, not a file"),
        ("param.reset", "`path` names a value, not a file"),
        ("param.set", "`path` names a value, not a file"),
        ("send.to", "`item` names items by their ids, not a file"),
    ];

    #[test]
    fn a_command_taking_a_path_folder_or_account_is_private() {
        let catalogue = catalogue();
        assert!(catalogue.len() > 200, "the catalogue was read");
        let unmarked: Vec<_> = catalogue
            .iter()
            .filter(|(_, args)| args.iter().any(|a| PRIVATE_ARGS.contains(&a.as_str())))
            .map(|(id, _)| id.as_str())
            .filter(|id| !is_private(id) && !NOT_PRIVATE.iter().any(|(n, _)| n == id))
            .collect();
        assert!(
            unmarked.is_empty(),
            "these commands take a path, a folder or an account: add them to \
             privacy::PRIVATE, or to NOT_PRIVATE with the reason: {unmarked:?}"
        );
    }

    #[test]
    fn the_list_names_each_command_once_and_the_exceptions_exist() {
        let mut ids = PRIVATE.to_vec();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), PRIVATE.len(), "a command listed twice");
        let catalogue = catalogue();
        for (id, _) in NOT_PRIVATE {
            assert!(catalogue.iter().any(|(c, _)| c == id), "{id} is gone");
        }
    }

    #[test]
    fn a_private_dispatch_loses_its_arguments_and_the_rest_is_kept() {
        let path = json!({ "path": "/home/someone/Pictures/2026" });
        let r = redact(
            "command.dispatched",
            json!({ "command": "library.folder", "args": path }),
        );
        assert_eq!(
            r,
            json!({ "command": "library.folder", "args": REDACTED, "private": true })
        );
        assert!(!r.to_string().contains("/home/"));
        let plain = json!({ "command": "vault.rate", "args": { "stars": 3 } });
        assert_eq!(redact("command.dispatched", plain.clone()), plain);
        let done = json!({ "command": "library.folder", "result": null });
        assert_eq!(redact("command.done", done.clone()), done);
    }

    #[test]
    fn a_bridge_call_running_a_private_command_loses_its_arguments() {
        let secret = "/home/someone/Pictures/2026";
        let call = |id: &str| {
            json!({
                "collector": "commands",
                "action": "run",
                "args": { "id": id, "args": { "path": secret } },
                "origin": "agent:writer",
            })
        };
        // The step's run, done and failed, listed by Helios.
        for (key, outcome) in [
            ("result", json!({ "message": "done" })),
            ("error", json!(format!("cannot open {secret}"))),
        ] {
            let mut data = json!({ "args": call("library.folder") });
            data[key] = outcome;
            let r = redact("debug.call", data);
            assert!(!r.to_string().contains("/home/"), "{r}");
            assert_eq!(r["private"], true, "{r}");
            assert_eq!(r["args"]["args"]["id"], "library.folder", "{r}");
            assert_eq!(r["args"]["args"]["args"], REDACTED, "{r}");
        }
        // Marked private by egui-pop (a command it declares private),
        // vetoed; and refused.
        let mut vetoed = json!({ "args": call("test.keep"), "by": "kiosk", "reason": "no" });
        vetoed["private"] = json!(true);
        let r = redact("debug.call.vetoed", vetoed);
        assert!(!r.to_string().contains("/home/"), "{r}");
        let mut refused = call("library.folder");
        refused["reason"] = json!("read-only");
        let r = redact("debug.call.refused", refused);
        assert!(!r.to_string().contains("/home/"), "{r}");
        assert_eq!(r["args"]["id"], "library.folder", "{r}");
        // A public command's call and another collector's are kept.
        let plain = json!({ "args": call("vault.rate"), "result": { "message": "done" } });
        assert_eq!(redact("debug.call", plain.clone()), plain);
        let store = json!({ "args": { "collector": "store", "action": "get", "args": { "path": "settings/x" } } });
        assert_eq!(redact("debug.call", store.clone()), store);
    }

    #[test]
    fn every_search_term_is_sorted_private_or_public_once() {
        use helios_vault::rules::RULE_FIELDS;
        let private: Vec<&str> = PHOTO_FIELDS
            .iter()
            .flat_map(|(_, terms)| terms.iter().copied())
            .chain(PRIVATE_TERMS.iter().copied())
            .collect();
        for f in RULE_FIELDS {
            let (p, q) = (private.contains(&f.name), PUBLIC_TERMS.contains(&f.name));
            assert!(
                p != q,
                "search term `{}`: sort it into privacy::PHOTO_FIELDS or PRIVATE_TERMS, or PUBLIC_TERMS, once",
                f.name
            );
        }
        for t in private.iter().chain(PUBLIC_TERMS) {
            assert!(RULE_FIELDS.iter().any(|f| f.name == *t), "`{t}` is gone");
        }
    }

    #[test]
    fn a_search_naming_people_or_places_uses_private_terms() {
        use helios_vault::rules::parse_text;
        let terms = |text: &str| private_terms(&parse_text(text).unwrap());
        assert!(terms("rating>=3 flag:pick camera:X100V").is_empty());
        assert!(terms("captured>=2024-06-01 label:red").is_empty());
        assert_eq!(terms("tag:family rating>=2"), ["tag"]);
        assert_eq!(terms("grandma"), ["text"]);
        assert_eq!(
            terms("(title:lake OR keyword:People) tag:x tag:y"),
            ["title", "keyword", "tag"]
        );
        assert_eq!(terms("gps:yes rating>=2"), ["gps"]);
        assert!(is_private_term("album"));
        assert!(is_private_term("folder"));
        assert!(is_private_term("a field the vault gains"));
        assert!(!is_private_term("rating"));
    }
}
