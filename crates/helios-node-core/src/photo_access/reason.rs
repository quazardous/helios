//! Why a photo has no picture to show: one taxonomy for every display
//! (the design note, section 6.1).
//!
//! Each reason carries a registry symbol and its plain words (the
//! tooltip and the accessible name, English with French in the
//! catalogue), so a display draws the picture, a progress bar or the
//! reason's symbol, never a bare placeholder. It is meant to replace the
//! readers' own reason types (the thumbnail pool's outcome, the library's
//! absence, the remote original's steps, the desktop's no-picture) as
//! they move onto the layer.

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
    /// Being fetched from `from` (a node's or a driver's name): `done`
    /// of `total` bytes, `total` 0 while unknown.
    Coming { from: String, done: u64, total: u64 },
    /// On `node`: its thumbnail comes from there with the node's own.
    Awaiting { node: String },
    /// On `node`, which is not reached, since `since` (seconds since the
    /// epoch) when known.
    NodeOffline {
        node: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<u64>,
    },
    /// On `volume` (its name), which is not plugged in.
    VolumeUnplugged { volume: String },
    /// Held by `connector`, whose account is signed out.
    AccountSignedOut { connector: String },
    /// No copy of the photo is known anywhere.
    NoCopy,
    /// `driver` was asked and could not give it: why.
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
            Self::Coming { .. } | Self::Awaiting { .. } => ReasonKind::State,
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
            Self::NodeOffline { .. } => "phosphor:cloud-slash",
            Self::VolumeUnplugged { .. } => "phosphor:plugs",
            Self::AccountSignedOut { .. } => "phosphor:user-circle-minus",
            Self::NoCopy => "phosphor:file-x",
            Self::FetchFailed { .. } => "phosphor:cloud-warning",
            Self::Unreadable { .. } => "phosphor:image-broken",
            Self::NoPreview => "phosphor:file-dashed",
        }
    }

    /// Its plain words: the tooltip and the accessible name.
    pub fn message(&self) -> Message {
        match self {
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
            Self::Awaiting { node } => Message::new(
                "photo-reason-awaiting",
                "On { $node }: its thumbnail comes from there",
            )
            .with("node", node.as_str()),
            Self::NodeOffline { node, .. } => {
                Message::new("photo-reason-node-offline", "On { $node }, offline")
                    .with("node", node.as_str())
            }
            Self::VolumeUnplugged { volume } => {
                Message::new("photo-reason-volume-unplugged", "On { $volume }, unplugged")
                    .with("volume", volume.as_str())
            }
            Self::AccountSignedOut { connector } => {
                Message::new("photo-reason-signed-out", "{ $connector }: signed out")
                    .with("connector", connector.as_str())
            }
            Self::NoCopy => Message::new("photo-reason-no-copy", "No copy of this photo is known"),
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
