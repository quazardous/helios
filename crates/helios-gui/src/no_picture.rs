//! Why a display shows no picture of a photo: a registry symbol over the
//! placeholder, its plain reason in the tooltip (and accessible name),
//! and one line in the log when the reason changes.
//!
//! Every display that draws photos (Compare's panes, the grid's cells)
//! reads the same record ([`crate::library::Library::no_picture`]), so a
//! picture that cannot come never leaves a bare placeholder: the file
//! type alone ("JPG") said nothing of a photo held on another node whose
//! picture was never fetched (an owner report, 2026-12-03).
//!
//! A photo held only on another node, shown in Compare, has its original
//! fetched through its node (`library.original.fetch`, the same path as
//! the darkroom's, [`crate::remote_original`]); the pictures follower
//! ([`crate::remote_picture`]) records each step here.

use helios_core::Message;

/// Why a photo has no picture to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoPicture {
    /// Its file is on another node, its thumbnail not here yet: it comes
    /// with the node's thumbnails (the link watch), or when a display
    /// that shows it full has it fetched. A state, not a failure: not
    /// logged (a NAS's photos are thousands).
    Awaiting,
    /// Its file is on another node and nothing here holds a picture of
    /// it yet: it is being fetched (`node`: its name, once known).
    Fetching { node: Option<String> },
    /// Its file is on another node and nothing here fetches it (no node
    /// client: a window without a library).
    NotHere,
    /// Its node is not reached.
    Offline { node: String },
    /// Its node was asked and could not give it: why.
    FetchFailed { reason: String },
    /// Its file is here but could not be read: why.
    Unreadable { reason: String },
    /// The photo-access layer's reason: a copy it cannot reach now (a
    /// card unplugged, an account signed out, no copy known), said with
    /// the layer's own symbol and words.
    Unavailable(helios_node_core::photo_access::Reason),
}

impl NoPicture {
    /// The registry icon that says it.
    pub fn icon(&self) -> &'static str {
        match self {
            Self::Awaiting | Self::NotHere => "phosphor:cloud",
            Self::Fetching { .. } => crate::remote_original::FETCHING_ICON,
            Self::Offline { .. } => crate::remote_original::OFFLINE_ICON,
            Self::FetchFailed { .. } => "phosphor:cloud-warning",
            Self::Unreadable { .. } => "phosphor:image-broken",
            Self::Unavailable(reason) => reason.icon(),
        }
    }

    /// Its plain reason: the tooltip and the accessible name.
    pub fn message(&self) -> Message {
        match self {
            Self::Fetching { node: Some(node) } => {
                crate::remote_original::fetching_message(node, None)
            }
            Self::Awaiting => Message::new(
                "gui-picture-awaiting",
                "On another node: its thumbnail comes from there",
            ),
            Self::Fetching { node: None } => Message::new(
                "gui-picture-fetching",
                "On another node: fetching its picture…",
            ),
            Self::NotHere => Message::new(
                "gui-picture-not-here",
                "On another node: nothing here fetches its picture",
            ),
            Self::Offline { node } => crate::remote_original::offline_message(node),
            Self::FetchFailed { reason } => Message::new(
                "gui-picture-fetch-failed",
                "Its node could not give its picture: { $reason }",
            )
            .with("reason", reason.clone()),
            Self::Unreadable { reason } => Message::new(
                "gui-picture-unreadable",
                "Its file could not be read: { $reason }",
            )
            .with("reason", reason.clone()),
            Self::Unavailable(reason) => reason.message(),
        }
    }

    /// Whether it is a failure (logged as a warning), not a step on the
    /// way.
    pub fn failed(&self) -> bool {
        !matches!(self, Self::Fetching { .. } | Self::Awaiting)
    }

    /// Logs it for photo `id`, in English: a warning for a failure, a
    /// note for a fetch starting.
    pub fn log(&self, id: &str) {
        if *self == Self::Awaiting {
            return;
        }
        let said = self.message().english;
        if self.failed() {
            log::warn!(target: "helios::picture", "no picture of {id}: {said}");
        } else {
            log::info!(target: "helios::picture", "no picture of {id} yet: {said}");
        }
    }
}

/// Draws `no`'s symbol centred over `area` (a display's picture: a
/// Compare pane), named by its reason (accessible name and tooltip).
pub fn symbol(ui: &mut egui::Ui, area: egui::Rect, no: &NoPicture) {
    use egui_pop::core::icon::{Icon, IconWidget, Size, Tone};
    let icon =
        egui_pop::core::icon::registry::resolve(no.icon(), "no picture").unwrap_or(Icon::Warning);
    let said = crate::i18n::text(ui.ctx(), no.message());
    let tone = if no.failed() {
        Tone::Warning
    } else {
        Tone::Info
    };
    let room = egui::Rect::from_center_size(area.center(), egui::vec2(96.0, 96.0));
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(room)
            .layout(egui::Layout::top_down(egui::Align::Center)),
        |ui| {
            ui.add(
                IconWidget::new(icon)
                    .size(Size::Panel)
                    .tone(tone)
                    .label(&said),
            );
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<NoPicture> {
        vec![
            NoPicture::Awaiting,
            NoPicture::Fetching { node: None },
            NoPicture::Fetching {
                node: Some("cloudy".into()),
            },
            NoPicture::NotHere,
            NoPicture::Offline {
                node: "cloudy".into(),
            },
            NoPicture::FetchFailed {
                reason: "refused".into(),
            },
            NoPicture::Unreadable {
                reason: "truncated".into(),
            },
            NoPicture::Unavailable(helios_node_core::photo_access::Reason::VolumeUnplugged {
                volume: "Ann's card".into(),
            }),
        ]
    }

    #[test]
    fn every_reason_has_a_known_icon_and_plain_words() {
        for no in all() {
            assert!(
                egui_pop::core::icon::registry::is_known(no.icon()),
                "{}",
                no.icon()
            );
            assert!(!no.message().english.is_empty());
        }
        assert_eq!(
            NoPicture::Offline {
                node: "cloudy".into()
            }
            .message()
            .english,
            "On cloudy, offline"
        );
        assert!(
            NoPicture::FetchFailed {
                reason: "refused".into()
            }
            .message()
            .english
            .ends_with("refused")
        );
    }
}
