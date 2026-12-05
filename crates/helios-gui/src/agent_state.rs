//! What agents and scenarios read of Helios's state, as debug collectors:
//! a scenario checks `Expect(Value("helios.values.node/exposure/exposure",
//! 0.5))` instead of reading a command's result off the journal.
//!
//! - `helios.library`: the images the views show (`count`, `picked`,
//!   `rejected`), the selection (`selected`, `selection`), and the image
//!   under the cursor (`current`: its `id`, `name` and `path`), with the
//!   size of the image open in the viewport (`open_size`).
//! - `helios.values`: the image's parameters, path to value
//!   (`node/exposure/exposure`), what `param.get` reads.
//! - `controls`: every node parameter and the control that edits it
//!   (`helios_controls::commands::instances`).
//! - `helios.jobs`: the node's promises (every job, as the Activity focus
//!   lists them) counted by state (`running`, `finished`, `failed`,
//!   `cancelled`, `total`, `idle`), and each one's `id` (the promise's),
//!   `job` (the job it mirrors, when it does), `kind`, `title` and
//!   `state` (`list`).
//! - `helios.cache`: the cache service's tiers and kinds
//!   (`crate::caches::collector`).
//!
//! And one read-only command, [`PHOTOS`]: the photos the views show, a
//! page at a time, for agents allowed only to read; what names a file, a
//! person or a place only for agents allowed private data. Its `query`, a
//! Library search text, selects other photos than the filter in force,
//! run against the vault through the host's [`Search`]; a query naming
//! people or places needs private data too
//! ([`crate::privacy::private_terms`]).
//!
//! The library and the viewport exist once the shell is assembled, after
//! the collectors are declared: they are handed over through [`Late`].

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use egui_pop::api::{Ctx, Plugin, PluginError};
use egui_pop::core::debug::FnCollector;
use egui_pop::model::commands::CommandSpec;
use egui_pop::model::ids::{CommandId, PluginId};
use serde_json::{Map, Value as Json, json};

use crate::library::Library;
use crate::viewport::Viewport;

/// The plugin's id.
pub const PLUGIN: PluginId = PluginId::from_static("helios.agent_state");

/// Reads the photos the views show, in their order, a page at a time:
/// read-only, for agents allowed to read only.
pub const PHOTOS: &str = "helios.library.photos";
/// The page [`PHOTOS`] gives when `limit` is left out.
pub const PHOTOS_PAGE: usize = 100;
/// The largest page [`PHOTOS`] gives.
pub const PHOTOS_MAX: usize = 1000;

/// Runs a vault query for [`PHOTOS`]' `query`: the ids of the photos it
/// selects. The host's reads the node, waiting for its answer
/// (`persist::search_ids`).
pub type Search = Rc<dyn Fn(&helios_vault::fields::Query) -> Result<Vec<String>, String>>;

/// What the shell hands over once assembled, and the host's [`Search`]
/// once the vault is open.
#[derive(Clone, Default)]
pub struct Late(Rc<RefCell<Option<Sources>>>, Rc<RefCell<Option<Search>>>);

impl Late {
    /// The vault's search, from now on (none without a vault: a `query`
    /// is refused).
    pub fn set_search(&self, search: Search) {
        *self.1.borrow_mut() = Some(search);
    }

    /// The vault's search, once set.
    fn search(&self) -> Option<Search> {
        self.1.borrow().clone()
    }

    /// The shell's library, once assembled.
    pub fn library(&self) -> Option<Rc<RefCell<Library>>> {
        self.0.borrow().as_ref().map(|s| s.library.clone())
    }

    /// The shell's library and viewport, from now on.
    pub fn set(
        &self,
        library: Rc<RefCell<Library>>,
        viewport: Rc<RefCell<Viewport>>,
        activity: crate::activity::Followed,
    ) {
        *self.0.borrow_mut() = Some(Sources {
            library,
            viewport,
            activity,
        });
    }
}

#[derive(Clone)]
struct Sources {
    library: Rc<RefCell<Library>>,
    viewport: Rc<RefCell<Viewport>>,
    activity: crate::activity::Followed,
}

/// Declares the collectors.
pub struct AgentState {
    pub late: Late,
    pub values: Arc<Mutex<helios_values::Store>>,
}

impl Plugin for AgentState {
    fn id(&self) -> PluginId {
        PLUGIN
    }

    fn title(&self) -> String {
        "Agent state".into()
    }

    fn connect(&mut self, ctx: &mut Ctx<'_>) -> Result<(), PluginError> {
        // The Settings switch that lets every agent read private data
        // (`agents.private_without_grant`) lifts egui-pop's own refusal of
        // the private commands and its journal redaction as well: egui-pop
        // asks it at each request, so a change applies at once.
        egui_pop_agent::grants::set_private_allowed(&ctx.app(), crate::privacy::agents_unguarded);
        let late = self.late.clone();
        ctx.collector(
            FnCollector::new(
                "helios.library",
                "The library as the views show it: count, picked, rejected; the selection; the image under the cursor (id, name, path); the size of the image open in the viewport.",
            )
            .snapshot(move |_| {
                let Some(s) = late.0.borrow().clone() else {
                    return Json::Null;
                };
                let mut v = library_snapshot(&s.library.borrow());
                // A viewport busy (borrowed while it draws) is left out.
                v["open_size"] = s
                    .viewport
                    .try_borrow()
                    .ok()
                    .and_then(|vp| vp.image_size())
                    .map_or(Json::Null, |s| json!(s));
                v
            }),
        )?;
        let values = self.values.clone();
        ctx.collector(
            FnCollector::new(
                "helios.values",
                "The image's parameters, path to value (`node/exposure/exposure`): what `param.get` reads.",
            )
            .snapshot(move |_| {
                let store = values.lock().unwrap_or_else(PoisonError::into_inner);
                values_snapshot(&store)
            }),
        )?;
        let values = self.values.clone();
        ctx.collector(
            FnCollector::new(
                "controls",
                "Every node parameter and the control that edits it: path, node, control id, implicit (built from its descriptor) or patched, value and how the control shows it.",
            )
            .snapshot(move |_| {
                let store = values.lock().unwrap_or_else(PoisonError::into_inner);
                helios_controls::commands::instances(&store, crate::controls::registry())
            }),
        )?;
        let late = self.late.clone();
        ctx.command(
            CommandSpec::new(
                CommandId::from_static(PHOTOS),
                "Reads the photos the views show, in their order (the current filter applied), or those a Library search text selects (`query`, the user's filter left alone): a page of them (`from`, `limit`: 100, at most 1000), each with its id, stars, flag, labels, capture day, whether it is edited and whether its file is at hand; its name, path, title, tags and people only for agents allowed private data, as a query naming them",
                "Library",
            )
            .schema(photos_schema())
            .read_only()
            .hidden(),
            move |call| {
                let library = late
                    .library()
                    .ok_or_else(|| "the library is not open yet: ask again".to_string())?;
                // Asked while the library draws, it is busy.
                let library = library
                    .try_borrow()
                    .map_err(|_| "the library is busy: ask again".to_string())?;
                let private = crate::privacy::agent_reads_private(call.app, call.origin);
                let matches = match call.args["query"].as_str() {
                    Some(text) => {
                        let search = late
                            .search()
                            .ok_or_else(|| "no vault is open: `query` cannot run".to_string())?;
                        Some(query_matches(&library, text, private, &*search)?)
                    }
                    None => None,
                };
                Ok(photos_answer(&library, call.args, private, matches.as_deref()))
            },
        )?;
        ctx.collector(crate::caches::collector())?;
        let late = self.late.clone();
        ctx.collector(
            FnCollector::new(
                "helios.jobs",
                "The node's promises (every job: the Activity focus's list) counted by state (running, finished, failed, cancelled, total, idle), and each one's id (the promise), job (the job it mirrors, if any), kind, title and state.",
            )
            .snapshot(move |_| {
                late.0
                    .borrow()
                    .as_ref()
                    .map_or(Json::Null, |s| jobs_snapshot(&s.activity.promises()))
            }),
        )?;
        Ok(())
    }
}

/// `helios.library`'s snapshot, the viewport aside.
#[expect(
    clippy::disallowed_methods,
    reason = "photo access: names a file, reads none of its bytes: the agents' snapshot"
)]
fn library_snapshot(lib: &Library) -> Json {
    let (count, picked, rejected) = lib.counts();
    let selection = lib.selection();
    let current = lib.selected().and_then(|i| lib.entries.get(i)).map_or(
        Json::Null,
        |e| json!({ "id": e.id, "name": e.name, "path": lib.file(&e.id) }),
    );
    json!({
        "count": count,
        "picked": picked,
        "rejected": rejected,
        "selected": selection.len(),
        "selection": selection,
        "current": current,
        "open_size": null,
    })
}

/// [`PHOTOS`]'s arguments.
pub fn photos_schema() -> Json {
    json!({
        "type": "object",
        "properties": {
            "from": { "type": "integer", "minimum": 0, "description": "The first photo given, by its index in the views' order" },
            "limit": { "type": "integer", "minimum": 1, "maximum": PHOTOS_MAX, "description": "How many photos, 100 when left out" },
            "query": { "type": "string", "description": "A Library search text (`rating>=3 flag:pick`): the photos it selects in the vault, in the library's order, instead of those the views show; the user's filter is left alone. Terms naming people or places (words, tags, keywords, title, description, folder, album, import) need private data" },
        },
    })
}

/// The photos of `lib` a search `text` selects in the vault (`search`),
/// in the library's order. A text the grammar refuses is refused with
/// its error; one using private terms
/// ([`crate::privacy::private_terms`]) is refused without `private`,
/// naming them.
pub fn query_matches(
    lib: &Library,
    text: &str,
    private: bool,
    search: &dyn Fn(&helios_vault::fields::Query) -> Result<Vec<String>, String>,
) -> Result<Vec<String>, String> {
    // A `folder:` term in a readable form (`cloudy:…/Japon`) is read as
    // the folders it names, as the search field reads it.
    let text = lib.folder_places().canonical_text(text);
    let rules = helios_vault::rules::parse_text(&text)
        .map_err(|e| format!("`query` is not a search text: {e}"))?;
    let terms = crate::privacy::private_terms(&rules);
    if !private && !terms.is_empty() {
        return Err(format!(
            "`query` names people or places ({}): it needs private data, which this agent is withheld",
            terms.join(", ")
        ));
    }
    let found: std::collections::HashSet<String> =
        search(&lib.query_of_rules(rules))?.into_iter().collect();
    Ok(lib
        .ids()
        .into_iter()
        .filter(|id| found.contains(id))
        .collect())
}

/// [`PHOTOS`]'s answer: the page that `args` asks (`from`, `limit`) of
/// the photos `lib`'s views show, or of `matches` (a `query`'s, in the
/// library's order). Without `private`, what names a file, a person or
/// a place ([`crate::privacy::PHOTO_FIELDS`]: its name, path, title,
/// description, creator, copyright and tags) is
/// [`crate::privacy::REDACTED`]: the id, marks, dates and states stay.
#[expect(
    clippy::disallowed_methods,
    reason = "photo access: names a file, reads none of its bytes: the agents' snapshot"
)]
pub fn photos_answer(
    lib: &Library,
    args: &Json,
    private: bool,
    matches: Option<&[String]>,
) -> Json {
    let from = args["from"]
        .as_u64()
        .map_or(0, |n| usize::try_from(n).unwrap_or(usize::MAX));
    let limit = args["limit"]
        .as_u64()
        .map_or(PHOTOS_PAGE, |n| usize::try_from(n).unwrap_or(PHOTOS_MAX))
        .clamp(1, PHOTOS_MAX);
    let shown = matches.map_or_else(|| lib.shown(), <[String]>::to_vec);
    let photos: Vec<Json> = shown
        .iter()
        .enumerate()
        .skip(from)
        .take(limit)
        .filter_map(|(index, id)| lib.entry(id).map(|e| (index, e)))
        .map(|(index, e)| {
            let flag = if e.rejected {
                "reject"
            } else if e.picked {
                "pick"
            } else {
                "none"
            };
            let mut photo = json!({
                "index": index,
                "id": e.id,
                "rating": e.rating,
                "flag": flag,
                "labels": e.labels,
                "captured": e.captured,
                "day": e.day,
                "modified": e.modified,
                "edited": e.edited,
                "presence": e.presence,
                "name": e.name,
                "path": lib.file(&e.id),
                "title": e.title,
                "description": e.description,
                "creator": e.creator,
                "copyright": e.copyright,
                "tags": e.tags,
            });
            if !private {
                for (field, _) in crate::privacy::PHOTO_FIELDS {
                    if !photo[*field].is_null() {
                        photo[*field] = json!(crate::privacy::REDACTED);
                    }
                }
            }
            photo
        })
        .collect();
    let next = from.saturating_add(limit);
    json!({
        "total": shown.len(),
        "from": from,
        "photos": photos,
        "next": (next < shown.len()).then_some(next),
        "private": private,
    })
}

/// `helios.values`'s snapshot: every `node/` value.
fn values_snapshot(store: &helios_values::Store) -> Json {
    let map: Map<String, Json> = store
        .list("node/")
        .into_iter()
        .map(|(p, e)| (p.to_string(), helios_values::value_to_json(&e.value)))
        .collect();
    Json::Object(map)
}

/// `helios.jobs`'s snapshot from the node's promises: work with no end
/// (the image map) is listed, never counted as running.
fn jobs_snapshot(promises: &[helios_vault::promises::Promise]) -> Json {
    use helios_vault::promises::State;
    let count = |keep: &dyn Fn(&State) -> bool| promises.iter().filter(|p| keep(&p.state)).count();
    let running = promises.iter().filter(|p| crate::activity::runs(p)).count();
    json!({
        "idle": running == 0,
        "total": promises.len(),
        "running": running,
        "finished": count(&|s| matches!(s, State::Done { .. })),
        "failed": count(&|s| matches!(s, State::Failed { .. })),
        "cancelled": count(&|s| matches!(s, State::Cancelled)),
        "list": promises.iter().map(|p| json!({
            "id": p.id,
            "job": p.request[helios_node_core::job_promises::JOB],
            "kind": p.kind,
            "title": p.label,
            "state": p.state.name(),
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn jobs_are_counted_by_state() {
        use helios_vault::promises::{Promise, State};
        let promise = |id: &str, kind: &str, state: State| Promise {
            id: id.into(),
            owner: format!("{kind}-{id}"),
            kind: kind.into(),
            label: kind.into(),
            request: json!({ "job": format!("{kind}-1") }),
            state,
            cancel_asked: false,
            attempts: 1,
            paused: None,
            created: 1,
            updated: 1,
        };
        let running = State::Running {
            done: 1,
            total: Some(3),
            note: None,
        };
        let s = jobs_snapshot(&[
            promise("a", "import", running),
            promise("b", "export", State::Done { result: json!({}) }),
            promise(
                "c",
                "export",
                State::Failed {
                    reason: "no room".into(),
                    retryable: false,
                },
            ),
        ]);
        assert_eq!(s["total"], 3);
        assert_eq!(s["running"], 1);
        assert_eq!(s["finished"], 1);
        assert_eq!(s["failed"], 1);
        assert_eq!(s["idle"], false);
        assert_eq!(s["list"][0]["kind"], "import");
        assert_eq!(s["list"][0]["job"], "import-1");
        assert_eq!(s["list"][0]["state"], "running");
        assert_eq!(jobs_snapshot(&[])["idle"], true);
    }

    #[test]
    fn an_empty_library_counts_nothing() {
        let s = library_snapshot(&Library::default());
        assert_eq!(s["count"], 0);
        assert_eq!(s["selected"], 0);
        assert!(s["current"].is_null());
    }

    /// A library of three photos, the second picked with a title.
    pub(crate) fn three_photos() -> Library {
        let photo = |id: &str| crate::library::Entry {
            id: id.into(),
            name: format!("{id}.jpg"),
            rating: 2,
            ..crate::library::Entry::default()
        };
        let mut b = photo("b2");
        b.picked = true;
        b.title = Some("Grandma at the lake".into());
        b.tags = vec!["family".into()];
        let mut lib = Library::default();
        lib.set_entries(vec![photo("a1"), b, photo("c3")]);
        lib
    }

    /// A vault search over the three photos of [`three_photos`]: a vault
    /// in `dir` holding their marks (all rated 2, the second picked,
    /// titled and tagged `family`), its ids read back as the library's.
    pub(crate) fn three_photos_search(dir: &std::path::Path) -> Search {
        use helios_vault::fields::{PICKED, RATING, TAGS, TITLE};
        use helios_vault::{Command, MemoryStore, Vault};
        let vault = Vault::new(MemoryStore::default());
        let mut names = std::collections::HashMap::new();
        let mut marks = Vec::new();
        for name in ["a1", "b2", "c3"] {
            let file = dir.join(format!("{name}.jpg"));
            std::fs::write(&file, name).unwrap();
            let id = vault.import_file(&file, 1).unwrap();
            names.insert(id.hex(), name.to_string());
            marks.push(Command::set(id, RATING, json!(2)));
            if name == "b2" {
                marks.push(Command::set(id, PICKED, json!(true)));
                marks.push(Command::set(id, TITLE, json!("Grandma at the lake")));
                marks.push(Command::add(id, TAGS, "family"));
            }
        }
        vault.apply(&marks, "user", None, 1).unwrap();
        Rc::new(move |query| {
            let cursor = vault.open_cursor(query.clone())?;
            let ids = vault.cursor_ids(cursor.id, 0, cursor.count)?;
            vault.close_cursor(cursor.id);
            Ok(ids
                .iter()
                .filter_map(|id| names.get(&id.hex()).cloned())
                .collect())
        })
    }

    #[test]
    fn a_query_selects_in_the_vault_and_private_terms_need_private_data() {
        let dir = std::env::temp_dir().join(format!("helios-photos-query-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let search = three_photos_search(&dir);
        let lib = three_photos();
        let picked = query_matches(&lib, "flag:pick rating>=2", false, &*search).unwrap();
        assert_eq!(picked, ["b2"]);
        let answer = photos_answer(&lib, &json!({}), false, Some(&picked));
        assert_eq!(answer["total"], 1);
        assert_eq!(answer["photos"][0]["id"], "b2");
        assert_eq!(answer["photos"][0]["title"], crate::privacy::REDACTED);
        // In the library's order, whatever the vault's.
        assert_eq!(
            query_matches(&lib, "rating:2", false, &*search).unwrap(),
            ["a1", "b2", "c3"]
        );
        let unclosed = query_matches(&lib, "(rating>=2", true, &*search).unwrap_err();
        assert!(unclosed.contains("not a search text"), "{unclosed}");
        let withheld = query_matches(&lib, "tag:family", false, &*search).unwrap_err();
        assert!(
            withheld.contains("(tag)") && withheld.contains("private data"),
            "{withheld}"
        );
        assert_eq!(
            query_matches(&lib, "tag:family", true, &*search).unwrap(),
            ["b2"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_photos_are_paged_and_private_data_only_for_who_may_read_it() {
        let lib = three_photos();
        let page = photos_answer(&lib, &json!({ "from": 1, "limit": 1 }), true, None);
        assert_eq!(page["total"], 3);
        assert_eq!(page["photos"].as_array().unwrap().len(), 1);
        assert_eq!(page["photos"][0]["index"], 1);
        assert_eq!(page["photos"][0]["id"], "b2");
        assert_eq!(page["photos"][0]["flag"], "pick");
        assert_eq!(page["photos"][0]["rating"], 2);
        assert_eq!(page["photos"][0]["name"], "b2.jpg");
        assert_eq!(page["photos"][0]["title"], "Grandma at the lake");
        assert_eq!(page["next"], 2);
        assert!(egui_pop::core::schema::check(&photos_schema(), &json!({ "limit": 5 })).is_ok());
        assert!(egui_pop::core::schema::check(&photos_schema(), &json!({ "limit": 0 })).is_err());
        assert!(egui_pop::core::schema::check(&photos_schema(), &json!({ "from": -1 })).is_err());

        let hidden = photos_answer(&lib, &json!({}), false, None);
        let text = hidden.to_string();
        assert!(!text.contains(".jpg"), "{text}");
        assert!(!text.contains("Grandma"), "{text}");
        assert!(!text.contains("family"), "{text}");
        assert_eq!(hidden["photos"][1]["name"], crate::privacy::REDACTED);
        assert_eq!(hidden["photos"][1]["id"], "b2");
        assert_eq!(hidden["photos"][1]["flag"], "pick");
        // Nothing to hide stays empty, not said private.
        assert!(hidden["photos"][0]["title"].is_null());
        assert_eq!(hidden["next"], Json::Null);
        assert_eq!(
            photos_answer(&Library::default(), &json!({}), false, None)["total"],
            0
        );
    }

    /// With the agents' privacy check switched off
    /// ([`crate::privacy::AGENTS_UNGUARDED`]), an agent reads private data
    /// whatever its grant: a search naming a tag is answered, the fields
    /// come unmasked. Off by default.
    #[test]
    fn the_privacy_switch_lets_agents_search_and_read_private_data() {
        use egui_pop::model::commands::Origin;
        use egui_pop::model::ids::OwnerId;
        use egui_pop::model::values::{Change, Descriptor, Set, Value};
        let app = egui_pop::api::App::builder()
            .build(&egui::Context::default())
            .unwrap();
        let handle = app.handle();
        let key = format!("settings/{}", crate::privacy::AGENTS_UNGUARDED);
        {
            let store = handle.store();
            let mut store = store.lock().unwrap();
            store
                .declare(
                    &OwnerId::from_static("test.settings"),
                    &key,
                    Descriptor::bool("Agents may read private data", false),
                )
                .unwrap();
        }
        assert!(
            !crate::privacy::agents_unguarded(handle),
            "protected by default"
        );
        handle
            .store()
            .lock()
            .unwrap()
            .set(Set::new(&key, Change::To(Value::Bool(true)), Origin::User).untracked())
            .unwrap();
        let private = crate::privacy::agent_reads_private(handle, &Origin::Agent("a1".into()));
        assert!(private);

        let dir =
            std::env::temp_dir().join(format!("helios-photos-unguarded-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let search = three_photos_search(&dir);
        let lib = three_photos();
        let family = query_matches(&lib, "tag:family", private, &*search).unwrap();
        assert_eq!(family, ["b2"]);
        let answer = photos_answer(&lib, &json!({}), private, Some(&family));
        assert_eq!(answer["photos"][0]["name"], "b2.jpg");
        assert_eq!(answer["photos"][0]["title"], "Grandma at the lake");
        assert_eq!(answer["private"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn values_are_listed_by_path() {
        let s = values_snapshot(&helios_values::Store::default());
        assert!(s.as_object().is_some_and(Map::is_empty));
    }
}
