//! A gallery's filter seen as two states (the Library as a file
//! commander, `docs/design/library.md` section 8): the **scope** Explore
//! sets (a virtual folder, a capture date, a folder on disk, an album,
//! an import), and the **filters** the Filters panel sets within it
//! (rating, labels, pick, keywords, file type, camera, a date range, the
//! words searched). The gallery keeps them as one filter, the scope's
//! terms with the others: the grid shows the photos of the scope that
//! pass the filters, and either half changes without the other.
//!
//! Both are said on the bus when they change (`crate::library_scope`),
//! and an agent sets the filters as a click does, through
//! [`FILTER_SET_COMMAND`] and [`FILTER_CLEAR_COMMAND`]; the scope goes
//! through `library.browse` and the scope commands.
//!
//! Explore counts each node after the filters ("2 of 3"): the photos
//! passing the filters alone, whatever the scope, are the vault's answer
//! to the filters' query apart ([`super::Library::filter_passing`]).

use std::collections::{HashMap, HashSet};

use egui_pop::views::library::filter::Filter;
use serde_json::{Value, json};

/// The keys of a term that scopes rather than filters: the ways into
/// the photos Explore offers, each one tree's node.
pub const SCOPE_KEYS: &[&str] = &[
    "vfolder",
    "in",
    "captured",
    "date",
    "folder",
    "collection",
    "import",
];

/// The command setting a Library view's filters (`query`, typed as in
/// the search field; `gallery`, the one in force without), its scope
/// kept, as the Filters panel does: answers the scope, the filters and
/// how many photos the grid shows.
pub const FILTER_SET_COMMAND: &str = "library.filter.set";
/// The command dropping a Library view's filters, its scope kept.
pub const FILTER_CLEAR_COMMAND: &str = "library.filter.clear";

/// What the id of a gallery's filters' own query ends with
/// ([`super::Library::take_queries`]): its answer goes to the counts.
pub const FILTERS_QUERY: &str = "#filters";

/// Whether a term scopes (`vfolder:Japan`, `captured:2024`) rather than
/// filters (`rating>=3`, `captured>=2024`, `date:2024-01-01..2024-06-30`:
/// a range is a filter).
pub fn is_scope(term: &str) -> bool {
    let lower = term.to_lowercase();
    SCOPE_KEYS.iter().any(|k| {
        lower
            .strip_prefix(k)
            .and_then(|rest| rest.strip_prefix(':'))
            .is_some_and(|value| !value.contains(".."))
    })
}

/// A filter's text split into its scope's terms and the others, each in
/// its order.
pub fn split(text: &str) -> (String, String) {
    let (scope, filters): (Vec<String>, Vec<String>) =
        super::tokens(text).into_iter().partition(|t| is_scope(t));
    (scope.join(" "), filters.join(" "))
}

/// A filter's text from a scope's terms and the filters'.
pub fn compose(scope: &str, filters: &str) -> String {
    [scope.trim(), filters.trim()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A filter without its scope: what the Filters panel sets.
pub fn filters_of(filter: &Filter) -> Filter {
    Filter {
        text: split(&filter.text).1,
        ..filter.clone()
    }
}

/// [`FILTER_SET_COMMAND`]'s `query`: the filters asked, refused when the
/// vault's grammar refuses them or when they name a scope (that is
/// `library.browse`'s).
///
/// # Errors
/// `query` is missing, not text, not read by the grammar, or scopes.
pub fn filter_set_query(args: &Value) -> Result<String, String> {
    let query = match args.get("query") {
        Some(Value::String(q)) => q.trim().to_string(),
        Some(Value::Null) | None => return Err("`query` is missing".into()),
        Some(other) => return Err(format!("`query`: {other} is not text")),
    };
    helios_vault::rules::parse_text(&query).map_err(|e| format!("`query`: {e}"))?;
    let (scope, _) = split(&query);
    if !scope.is_empty() {
        return Err(format!(
            "`query`: `{scope}` scopes the view: `library.browse` and the scope commands set it"
        ));
    }
    Ok(query)
}

/// Runs [`FILTER_SET_COMMAND`] or [`FILTER_CLEAR_COMMAND`] on `library`.
///
/// # Errors
/// The arguments are refused ([`filter_set_query`]), or `gallery` names
/// no gallery shown.
pub fn filter_command(
    library: &mut super::Library,
    command: &str,
    args: &Value,
) -> Result<Value, String> {
    let query = if command == FILTER_SET_COMMAND {
        filter_set_query(args)?
    } else {
        String::new()
    };
    let gallery = match args.get("gallery").filter(|v| !v.is_null()) {
        Some(Value::String(g)) if library.has_gallery(g) => g.clone(),
        Some(other) => return Err(format!("`gallery`: {other} is no gallery shown")),
        None => library.gallery_id().to_string(),
    };
    library.with_gallery(&gallery, |l| {
        l.set_filters(&query);
        Ok(json!({
            "gallery": gallery,
            "scope": l.scope(),
            "filters": l.filters(),
            "shown": l.shown().len(),
        }))
    })
}

impl super::Library {
    /// The scope of the gallery in force: its scoping terms
    /// (`vfolder:Japan captured:2024`), empty for every photo.
    pub fn scope(&self) -> String {
        split(&self.view.filter.text).0
    }

    /// The filters of the gallery in force, as the search field types
    /// them (`rating>=3 label:red`), its scope apart; empty for none.
    pub fn filters(&self) -> String {
        crate::recent_filters::text(&filters_of(&self.view.filter))
    }

    /// Whether the gallery in force filters within its scope.
    pub fn has_filters(&self) -> bool {
        !filters_of(&self.view.filter).is_empty()
    }

    /// Sets the filters of the gallery in force (`query`, empty for
    /// none), its scope kept; used, as a click in the Filters is.
    pub fn set_filters(&mut self, query: &str) {
        let text = compose(&self.scope(), query);
        let filter = Filter {
            text,
            ..Filter::default()
        };
        if filter != self.view.filter {
            self.apply_filter(filter);
        }
    }

    /// The photos passing the filters of the gallery in force, whatever
    /// its scope: none when it has no filters (every photo passes) or
    /// until the vault answered. Without a scope, the grid's own answer.
    pub fn filter_passing(&self) -> Option<&HashSet<String>> {
        if !self.has_filters() {
            return None;
        }
        if self.scope().is_empty() {
            self.view.matches.as_ref()
        } else {
            self.view.passing.as_ref()
        }
    }

    /// Asks the vault for the photos passing the filters of the gallery
    /// `id` alone (Explore's counts): only while a scope narrows its own
    /// answer and filters narrow the photos; otherwise forgets the last.
    pub fn ask_filters_count(&mut self, id: &str) {
        if !self.has_gallery(id) {
            return;
        }
        self.with_gallery(id, |l| {
            let filters = filters_of(&l.view.filter);
            if l.scope().is_empty() || filters.is_empty() {
                l.view.passing = None;
                l.view.passing_query = None;
            } else {
                l.view.passing_query = Some(l.query_for(&filters));
            }
        });
    }

    /// The scope and filters of each gallery that changed since last
    /// taken: (gallery, scope, filters, which changed: scope, filters).
    pub fn take_scope_news(&mut self) -> Vec<ScopeNews> {
        let mut out = Vec::new();
        for id in self.gallery_ids() {
            let (scope, filters) = {
                let g = if id == self.view_id {
                    &self.view
                } else {
                    match self.parked.iter().find(|(g, _)| *g == id) {
                        Some((_, g)) => g,
                        None => continue,
                    }
                };
                (split(&g.filter.text).0, filters_of(&g.filter))
            };
            let filters_text = crate::recent_filters::text(&filters);
            let last = self.said_scope.get(&id);
            let scope_changed = last.is_none_or(|(s, _)| *s != scope);
            let filters_changed = last.is_none_or(|(_, f)| *f != filters_text);
            if last.is_none() && scope.is_empty() && filters_text.is_empty() {
                // A gallery as made: nothing to say.
                self.said_scope.insert(id, (scope, filters_text));
                continue;
            }
            if scope_changed || filters_changed {
                self.said_scope
                    .insert(id.clone(), (scope.clone(), filters_text.clone()));
                out.push(ScopeNews {
                    gallery: id,
                    scope,
                    filters: filters_text,
                    scope_changed,
                    filters_changed,
                });
            }
        }
        out
    }
}

/// What [`super::Library::take_scope_news`] says of one gallery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeNews {
    pub gallery: String,
    pub scope: String,
    pub filters: String,
    pub scope_changed: bool,
    pub filters_changed: bool,
}

/// The scope and filters said last, by gallery.
pub type SaidScope = HashMap<String, (String, String)>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scope_and_the_filters_split_and_compose_again() {
        let text = r#"vfolder:"Japan 2019" rating>=3 captured:2024 label:red folder:/raw"#;
        let (scope, filters) = split(text);
        assert_eq!(scope, r#"vfolder:"Japan 2019" captured:2024 folder:/raw"#);
        assert_eq!(filters, "rating>=3 label:red");
        assert_eq!(
            compose(&scope, &filters),
            r#"vfolder:"Japan 2019" captured:2024 folder:/raw rating>=3 label:red"#
        );
        assert_eq!(compose("", "rating>=3"), "rating>=3");
        assert_eq!(compose("in:Japan", ""), "in:Japan");
    }

    #[test]
    fn a_date_range_filters_and_a_date_scopes() {
        assert!(is_scope("captured:2024-05"));
        assert!(is_scope("Collection:quick"));
        assert!(!is_scope("captured>=2024"));
        assert!(!is_scope("camera:R5"));
        assert!(!is_scope("inside"), "a word, not a key");
        assert!(!is_scope("date:2024-01-01..2024-06-30"), "a range");
    }

    #[test]
    fn filter_set_takes_filters_and_refuses_a_scope_or_a_fault() {
        let q = |v: Value| filter_set_query(&json!({ "query": v }));
        assert_eq!(q(json!(" rating>=3 ")).unwrap(), "rating>=3");
        assert_eq!(q(json!("")).unwrap(), "");
        assert!(
            q(json!("vfolder:Japan"))
                .unwrap_err()
                .contains("library.browse")
        );
        assert!(q(json!(3)).is_err());
        assert!(q(json!("(rating>=3")).is_err());
        assert!(filter_set_query(&json!({})).is_err());
    }
}
