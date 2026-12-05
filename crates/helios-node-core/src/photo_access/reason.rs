//! Why a photo has no picture to show: one taxonomy for every display
//! (the design note, section 6.1).
//!
//! Each reason carries a registry symbol and its plain words (the
//! tooltip and the accessible name, English with French in the
//! catalogue), so a display draws the picture, a progress bar or the
//! reason's symbol, never a bare placeholder. Every display says it with
//! this one type: the grid's cells and badges, the virtual folders and
//! node rows, Compare's panes, the viewport's notice, the thumbnail pool's
//! outcome.
//!
//! A name a display does not know is left empty (`node`, `from`,
//! `volume`, `driver`): its words then say "another node", "a disk" or
//! nothing, instead of an empty name.

use helios_core::Message;
use serde::{Deserialize, Serialize};

/// What a reason is, which says how it is shown and whether it is logged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasonKind {
    /// A step on the way: the picture comes. Never logged (a node's
    /// photos are thousands).
    State,
    /// A copy exists but cannot be reached now.
    Unavailable,
    /// A reach was tried and failed: logged once per photo and reason.
    Failure,
    /// Nothing will ever show: the file holds no picture.
    Terminal,
}

/// Why there is no picture of a photo (yet).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Reason {
    /// Being fetched from `from` (a node's or a driver's name, empty
    /// while unknown): `done` of `total` bytes, `total` 0 while unknown.
    Coming { from: String, done: u64, total: u64 },
    /// On `node` (empty: not named yet): its thumbnail comes from there
    /// with the node's own.
    Awaiting { node: String },
    /// Waiting its turn: its fetch was put back before it started (its
    /// photo left the view's sight), asked again when wanted.
    Queued,
    /// On `node`, which is not reached, since `since` (seconds since the
    /// epoch) when known.
    NodeOffline {
        node: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<u64>,
    },
    /// On `volume` (its name, empty when unknown), which is not plugged
    /// in.
    VolumeUnplugged { volume: String },
    /// Held by `connector`, whose account is signed out.
    AccountSignedOut { connector: String },
    /// No copy of the photo is known anywhere.
    NoCopy,
    /// `driver` (a node's or a driver's name, empty when unknown) was
    /// asked and could not give it: why.
    FetchFailed { driver: String, detail: String },
    /// Its file is at hand but cannot be read: why.
    Unreadable { detail: String },
    /// Its file holds no picture to show.
    NoPreview,
}

impl Reason {
    /// What it is.
    pub fn kind(&self) -> ReasonKind {
        match self {
            Self::Coming { .. } | Self::Awaiting { .. } | Self::Queued => ReasonKind::State,
            Self::NodeOffline { .. }
            | Self::VolumeUnplugged { .. }
            | Self::AccountSignedOut { .. }
            | Self::NoCopy => ReasonKind::Unavailable,
            Self::FetchFailed { .. } | Self::Unreadable { .. } => ReasonKind::Failure,
            Self::NoPreview => ReasonKind::Terminal,
        }
    }

    /// The registry symbol that says it (egui-pop's icon registry). The
    /// one of [`Reason::NoPreview`] is drawn over the file type's
    /// placeholder.
    pub fn icon(&self) -> &'static str {
        match self {
            Self::Coming { .. } => "phosphor:cloud-arrow-down",
            Self::Awaiting { .. } => "phosphor:cloud",
            Self::Queued => "phosphor:hourglass",
            Self::NodeOffline { .. } => "phosphor:cloud-slash",
            Self::VolumeUnplugged { .. } => "phosphor:plugs",
            Self::AccountSignedOut { .. } => "phosphor:user-circle-minus",
            Self::NoCopy => "phosphor:file-x",
            Self::FetchFailed { .. } => "phosphor:cloud-warning",
            Self::Unreadable { .. } => "phosphor:image-broken",
            Self::NoPreview => "phosphor:file-dashed",
        }
    }

    /// Its plain words: the tooltip and the accessible name. A node's
    /// `since` is left out (see [`Reason::message_with`]).
    pub fn message(&self) -> Message {
        self.message_with(|_| None)
    }

    /// Its plain words, a node offline said with when it was last reached
    /// as `time` writes `since` (seconds since the epoch; none: left out).
    pub fn message_with(&self, time: impl Fn(u64) -> Option<String>) -> Message {
        match self {
            Self::Coming { from, .. } if from.is_empty() => Message::new(
                "photo-reason-coming-elsewhere",
                "On another node: fetching its picture…",
            ),
            Self::Coming { from, done, total } => {
                if *total == 0 {
                    Message::new("photo-reason-coming", "Fetching from { $from }…")
                        .with("from", from.as_str())
                } else {
                    let percent = done.saturating_mul(100) / total;
                    Message::new(
                        "photo-reason-coming-percent",
                        "Fetching from { $from }… { $percent }%",
                    )
                    .with("from", from.as_str())
                    .with("percent", percent)
                }
            }
            Self::Awaiting { node } if node.is_empty() => Message::new(
                "photo-reason-awaiting-elsewhere",
                "On another node: its thumbnail comes from there",
            ),
            Self::Awaiting { node } => Message::new(
                "photo-reason-awaiting",
                "On { $node }: its thumbnail comes from there",
            )
            .with("node", node.as_str()),
            Self::Queued => Message::new("photo-reason-queued", "Waiting its turn"),
            Self::NodeOffline { node, since } => match since.and_then(&time) {
                Some(when) => Message::new(
                    "photo-reason-node-offline-since",
                    "On { $node }, offline since { $time }",
                )
                .with("node", node.as_str())
                .with("time", when),
                None => Message::new("photo-reason-node-offline", "On { $node }, offline")
                    .with("node", node.as_str()),
            },
            Self::VolumeUnplugged { volume } if volume.is_empty() => Message::new(
                "photo-reason-volume-unknown",
                "On a disk that is not plugged in",
            ),
            Self::VolumeUnplugged { volume } => {
                Message::new("photo-reason-volume-unplugged", "On { $volume }, unplugged")
                    .with("volume", volume.as_str())
            }
            Self::AccountSignedOut { connector } => {
                Message::new("photo-reason-signed-out", "{ $connector }: signed out")
                    .with("connector", connector.as_str())
            }
            Self::NoCopy => Message::new("photo-reason-no-copy", "No copy of this photo is known"),
            Self::FetchFailed { driver, detail } if driver.is_empty() => Message::new(
                "photo-reason-fetch-failed-unnamed",
                "Could not fetch it: { $detail }",
            )
            .with("detail", detail.as_str()),
            Self::FetchFailed { driver, detail } => Message::new(
                "photo-reason-fetch-failed",
                "Could not fetch it from { $driver }: { $detail }",
            )
            .with("driver", driver.as_str())
            .with("detail", detail.as_str()),
            Self::Unreadable { detail } => Message::new(
                "photo-reason-unreadable",
                "Its file cannot be read: { $detail }",
            )
            .with("detail", detail.as_str()),
            Self::NoPreview => Message::new(
                "photo-reason-no-preview",
                "This file holds no picture to show",
            ),
        }
    }

    /// Whether a display logs it (once per photo and reason): failures
    /// only, never a state nor an availability (said once per target).
    pub fn logged(&self) -> bool {
        self.kind() == ReasonKind::Failure
    }

    /// Whether it is a step on the way (the picture comes), not a reason
    /// the picture cannot come: a display says it in a calm tone.
    pub fn on_the_way(&self) -> bool {
        self.kind() == ReasonKind::State
    }
}

/// The thumbnail pool's two reasons of its own, found reading the file
/// the layer handed: the pool sends them as the layer's.
impl helios_thumbs::Why for Reason {
    fn no_preview() -> Self {
        Self::NoPreview
    }

    fn unreadable(detail: String) -> Self {
        Self::Unreadable { detail }
    }

    fn is_queued(&self) -> bool {
        matches!(self, Self::Queued)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One of each.
    fn all() -> Vec<Reason> {
        vec![
            Reason::Coming {
                from: "cloudy".into(),
                done: 42,
                total: 100,
            },
            Reason::Awaiting {
                node: "cloudy".into(),
            },
            Reason::NodeOffline {
                node: "cloudy".into(),
                since: Some(1_764_780_000),
            },
            Reason::VolumeUnplugged {
                volume: "Ann's disk".into(),
            },
            Reason::AccountSignedOut {
                connector: "Google Photos".into(),
            },
            Reason::NoCopy,
            Reason::FetchFailed {
                driver: "cloudy".into(),
                detail: "refused".into(),
            },
            Reason::Unreadable {
                detail: "truncated".into(),
            },
            Reason::NoPreview,
            Reason::Queued,
        ]
    }

    #[test]
    fn every_reason_has_a_symbol_words_and_a_kind() {
        let mut keys = Vec::new();
        for reason in all() {
            assert!(reason.icon().starts_with("phosphor:"), "{reason:?}");
            let said = reason.message();
            assert!(said.key.starts_with("photo-reason-"), "{}", said.key);
            assert!(!said.english.contains('$'), "{}", said.english);
            keys.push(said.key);
            let back: Reason =
                serde_json::from_value(serde_json::to_value(&reason).unwrap()).unwrap();
            assert_eq!(back, reason);
        }
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), all().len(), "one key per reason");
    }

    #[test]
    fn a_name_not_known_is_said_plainly() {
        let unnamed = [
            (
                Reason::Awaiting {
                    node: String::new(),
                },
                "On another node: its thumbnail comes from there",
            ),
            (
                Reason::Coming {
                    from: String::new(),
                    done: 1,
                    total: 2,
                },
                "On another node: fetching its picture…",
            ),
            (
                Reason::VolumeUnplugged {
                    volume: String::new(),
                },
                "On a disk that is not plugged in",
            ),
            (
                Reason::FetchFailed {
                    driver: String::new(),
                    detail: "refused".into(),
                },
                "Could not fetch it: refused",
            ),
        ];
        for (reason, said) in unnamed {
            assert_eq!(reason.message().english, said);
            assert!(reason.message().key.starts_with("photo-reason-"));
        }
    }

    #[test]
    fn a_node_offline_says_since_when_asked() {
        let offline = Reason::NodeOffline {
            node: "cloudy".into(),
            since: Some(60),
        };
        assert_eq!(offline.message().english, "On cloudy, offline");
        assert_eq!(
            offline.message_with(|s| Some(format!("{s}s"))).english,
            "On cloudy, offline since 60s"
        );
    }

    #[test]
    fn words_carry_their_arguments() {
        assert_eq!(all()[0].message().english, "Fetching from cloudy… 42%");
        let unknown = Reason::Coming {
            from: "cloudy".into(),
            done: 5,
            total: 0,
        };
        assert_eq!(unknown.message().english, "Fetching from cloudy…");
        assert_eq!(all()[2].message().english, "On cloudy, offline");
        assert_eq!(
            all()[6].message().english,
            "Could not fetch it from cloudy: refused"
        );
    }

    #[test]
    fn only_failures_are_logged() {
        let logged: Vec<_> = all().into_iter().filter(Reason::logged).collect();
        assert_eq!(logged.len(), 2);
        assert_eq!(all()[1].kind(), ReasonKind::State);
        assert_eq!(Reason::NoCopy.kind(), ReasonKind::Unavailable);
        assert_eq!(Reason::NoPreview.kind(), ReasonKind::Terminal);
    }

    #[test]
    fn the_payload_names_its_reason() {
        assert_eq!(
            serde_json::to_value(Reason::NodeOffline {
                node: "cloudy".into(),
                since: None
            })
            .unwrap(),
            serde_json::json!({ "reason": "node_offline", "node": "cloudy" })
        );
    }
}
