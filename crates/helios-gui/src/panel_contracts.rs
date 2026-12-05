//! Panel contracts on the bus: what a panel provides, what another
//! consumes, and which provider each consumer follows
//! (`docs/design/ergonomics.md`, principle 8).
//!
//! The registry ([`crate::panel_registry`]) declares the contracts by
//! name: a Library display provides the [`PHOTO_IN_VIEW`] (the photo
//! under its cursor and its selection), a navigator the
//! [`PHOTO_SET`]. A topology's [`Board`] holds what its providers last
//! published, the order its panels were focused in, and the link of each
//! consumer:
//! - **following the focus** (the default): the consumer reads the last
//!   focused provider of the contract, never itself;
//! - **pinned**: it reads one provider, whatever has the focus;
//! - a pinned provider that closes leaves its consumer following the
//!   focus again, and the link says so (`fell_back`).
//!
//! Each provider's value is said on the bus as the fact
//! [`PHOTO_IN_VIEW_FACT`] (`helios.contract.photo-in-view`) when it
//! changes, and the links as [`LINKS`] (`helios.panels.links`), so
//! agents and plugins read the same as the panels do.

use std::collections::BTreeMap;

use serde_json::{Value as Json, json};

use crate::panel_registry;

/// The fact saying each consumer's link, each time one changes.
pub const LINKS: &str = "helios.panels.links";
/// The fact a provider of [`PHOTO_IN_VIEW`] says each time its photo or
/// selection changes.
pub const PHOTO_IN_VIEW_FACT: &str = "helios.contract.photo-in-view";

pub use crate::panel_registry::{PHOTO_IN_VIEW, PHOTO_SET};

/// The fact kinds of this module, declared on the desktop's bus
/// ([`crate::FACTS`]).
pub const FACTS: &[helios_core::FactDecl] = &[
    helios_core::FactDecl::json(
        LINKS,
        "{ links: [{ consumer, contract, provider, pinned, fell_back }] }",
        "Which provider each panel consuming a contract follows",
    ),
    helios_core::FactDecl::json(
        PHOTO_IN_VIEW_FACT,
        "{ provider, photo, selection }",
        "A display's photo under the cursor and its selection",
    ),
];

/// How a consumer chooses its provider.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Link {
    /// The last focused provider of the contract.
    #[default]
    Focus,
    /// One provider (a panel instance id), whatever has the focus.
    Pinned(String),
}

/// The provider a consumer follows this frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Followed {
    /// The provider read, if any provides the contract.
    pub provider: Option<String>,
    /// Pinned to it.
    pub pinned: bool,
    /// Its pinned provider closed: it follows the focus instead.
    pub fell_back: bool,
}

/// One topology's contracts: the providers open, the order they were
/// focused in, what they published and whom each consumer follows.
#[derive(Debug, Default)]
pub struct Board {
    /// The providers open, by panel instance id.
    open: Vec<String>,
    /// The providers by focus, the last focused last.
    focus: Vec<String>,
    /// What each provider last published, by contract.
    published: BTreeMap<(String, String), Json>,
    /// Each consumer's link as last resolved, by consumer then contract.
    links: BTreeMap<(String, String), Followed>,
    /// What the bus was last told of the links.
    said: Option<Json>,
}

/// Whether `panel` (an instance id) provides `contract`, by its
/// declaration.
pub fn provides(panel: &str, contract: &str) -> bool {
    panel_registry::decl(panel).is_some_and(|d| d.provides.contains(&contract))
}

impl Board {
    /// The providers open this frame: one that closed leaves the focus
    /// order and takes what it published with it.
    pub fn set_open(&mut self, open: Vec<String>) {
        self.focus.retain(|p| open.contains(p));
        self.published.retain(|(p, _), _| open.contains(p));
        self.open = open;
    }

    /// The providers open.
    pub fn open(&self) -> &[String] {
        &self.open
    }

    /// `panel` has the focus: the last focused provider of each contract
    /// it provides. A panel providing none leaves the order as it was.
    pub fn focus(&mut self, panel: &str) {
        if !self.open.iter().any(|p| p == panel) {
            return;
        }
        if self.focus.last().map(String::as_str) == Some(panel) {
            return;
        }
        self.focus.retain(|p| p != panel);
        self.focus.push(panel.to_string());
    }

    /// The provider of `contract` `consumer` follows through `link`,
    /// kept as its link (said on the bus with [`Self::news`]).
    pub fn follow(&mut self, consumer: &str, contract: &str, link: &Link) -> Followed {
        let followed = match link {
            Link::Pinned(p) if self.open.iter().any(|o| o == p) => Followed {
                provider: Some(p.clone()),
                pinned: true,
                fell_back: false,
            },
            Link::Pinned(_) => Followed {
                provider: self.focused(consumer, contract),
                pinned: false,
                fell_back: true,
            },
            Link::Focus => Followed {
                provider: self.focused(consumer, contract),
                pinned: false,
                fell_back: false,
            },
        };
        self.links.insert(
            (consumer.to_string(), contract.to_string()),
            followed.clone(),
        );
        followed
    }

    /// A consumer gone (its panel closed, or it follows nothing now).
    pub fn drop_consumer(&mut self, consumer: &str) {
        self.links.retain(|(c, _), _| c != consumer);
    }

    /// The last focused open provider of `contract` other than
    /// `consumer`.
    fn focused(&self, consumer: &str, contract: &str) -> Option<String> {
        self.focus
            .iter()
            .rev()
            .find(|p| p.as_str() != consumer && provides(p, contract))
            .cloned()
    }

    /// `provider` publishes `value` for `contract`; whether it changed
    /// (and is to be said on the bus).
    pub fn publish(&mut self, provider: &str, contract: &str, value: Json) -> bool {
        let key = (provider.to_string(), contract.to_string());
        if self.published.get(&key) == Some(&value) {
            return false;
        }
        self.published.insert(key, value);
        true
    }

    /// What `provider` last published for `contract`.
    pub fn read(&self, provider: &str, contract: &str) -> Option<&Json> {
        self.published
            .get(&(provider.to_string(), contract.to_string()))
    }

    /// The links as the bus says them.
    pub fn to_json(&self) -> Json {
        json!({
            "links": self.links.iter().map(|((consumer, contract), f)| json!({
                "consumer": consumer,
                "contract": contract,
                "provider": f.provider,
                "pinned": f.pinned,
                "fell_back": f.fell_back,
            })).collect::<Vec<_>>(),
        })
    }

    /// The links fact's data when they changed since the bus was last
    /// told, marked as told.
    pub fn news(&mut self) -> Option<Json> {
        let now = self.to_json();
        if self.said.as_ref() == Some(&now) {
            return None;
        }
        self.said = Some(now.clone());
        Some(now)
    }
}

/// The links fact's JSON Schema.
pub fn links_schema() -> Json {
    let string = json!({ "type": "string" });
    json!({
        "type": "object",
        "required": ["links"],
        "properties": {
            "links": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["consumer", "contract", "provider", "pinned", "fell_back"],
                    "properties": {
                        "consumer": string,
                        "contract": { "enum": [PHOTO_SET, PHOTO_IN_VIEW] },
                        "provider": { "type": ["string", "null"] },
                        "pinned": { "type": "boolean" },
                        "fell_back": { "type": "boolean" },
                    },
                },
            },
        },
    })
}

/// An example of the links fact: a second Library view pinned to the
/// main one.
pub fn links_example() -> Json {
    json!({
        "links": [{
            "consumer": "helios.vault#2",
            "contract": PHOTO_IN_VIEW,
            "provider": "helios.vault",
            "pinned": true,
            "fell_back": false,
        }],
    })
}

#[cfg(test)]
mod tests {
    use helios_core::schema::validate;

    use super::*;
    use crate::library::RESULTS_PANEL;

    const MAIN: &str = RESULTS_PANEL;
    const SECOND: &str = "helios.vault#2";
    const THIRD: &str = "helios.vault#3";

    fn board() -> Board {
        let mut b = Board::default();
        b.set_open(vec![MAIN.into(), SECOND.into(), THIRD.into()]);
        b
    }

    #[test]
    fn a_consumer_follows_the_last_focused_provider() {
        let mut b = board();
        assert_eq!(b.follow(THIRD, PHOTO_IN_VIEW, &Link::Focus).provider, None);
        b.focus(MAIN);
        assert_eq!(
            b.follow(THIRD, PHOTO_IN_VIEW, &Link::Focus)
                .provider
                .as_deref(),
            Some(MAIN)
        );
        b.focus(SECOND);
        assert_eq!(
            b.follow(THIRD, PHOTO_IN_VIEW, &Link::Focus)
                .provider
                .as_deref(),
            Some(SECOND)
        );
        // Focused itself, it still reads the last other provider.
        b.focus(THIRD);
        assert_eq!(
            b.follow(THIRD, PHOTO_IN_VIEW, &Link::Focus)
                .provider
                .as_deref(),
            Some(SECOND)
        );
        // A panel providing nothing leaves the order as it was.
        b.focus("helios.log");
        assert_eq!(
            b.follow(MAIN, PHOTO_IN_VIEW, &Link::Focus)
                .provider
                .as_deref(),
            Some(THIRD)
        );
    }

    #[test]
    fn a_pinned_consumer_stays_on_its_provider() {
        let mut b = board();
        let pin = Link::Pinned(MAIN.into());
        b.focus(SECOND);
        let f = b.follow(THIRD, PHOTO_IN_VIEW, &pin);
        assert_eq!(
            f,
            Followed {
                provider: Some(MAIN.into()),
                pinned: true,
                fell_back: false
            }
        );
        b.focus(MAIN);
        b.focus(SECOND);
        assert_eq!(
            b.follow(THIRD, PHOTO_IN_VIEW, &pin).provider.as_deref(),
            Some(MAIN)
        );
        // What it reads is what its provider published.
        assert!(b.publish(MAIN, PHOTO_IN_VIEW, json!({ "photo": "a" })));
        assert!(!b.publish(MAIN, PHOTO_IN_VIEW, json!({ "photo": "a" })));
        assert_eq!(b.read(MAIN, PHOTO_IN_VIEW), Some(&json!({ "photo": "a" })));
    }

    #[test]
    fn a_pinned_consumer_whose_provider_closes_follows_the_focus_and_says_so() {
        let mut b = board();
        let pin = Link::Pinned(SECOND.into());
        b.focus(MAIN);
        b.publish(SECOND, PHOTO_IN_VIEW, json!({ "photo": "b" }));
        assert!(b.follow(THIRD, PHOTO_IN_VIEW, &pin).pinned);
        b.set_open(vec![MAIN.into(), THIRD.into()]);
        let f = b.follow(THIRD, PHOTO_IN_VIEW, &pin);
        assert_eq!(
            f,
            Followed {
                provider: Some(MAIN.into()),
                pinned: false,
                fell_back: true
            }
        );
        assert_eq!(b.read(SECOND, PHOTO_IN_VIEW), None, "gone with it");
        let said = b.news().expect("the links changed");
        assert_eq!(validate(&links_schema(), &said), Ok(()));
        assert_eq!(said["links"][0]["fell_back"], true);
        assert!(b.news().is_none(), "said once");
    }

    #[test]
    fn the_links_fact_has_a_schema_its_example_fits() {
        assert_eq!(validate(&links_schema(), &links_example()), Ok(()));
        assert!(FACTS.iter().all(|f| f.kind.starts_with("helios.")));
        assert!(
            crate::FACTS
                .iter()
                .any(|t| t.iter().any(|f| f.kind == LINKS))
        );
    }
}
