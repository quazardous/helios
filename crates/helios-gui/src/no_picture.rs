//! Why a display shows no picture of a photo: a registry symbol over the
//! placeholder, its plain reason in the tooltip (and accessible name),
//! and one line in the log when the reason changes.
//!
//! The reason is the photo-access layer's one type
//! ([`helios_node_core::photo_access::Reason`]): every display that draws
//! photos (Compare's panes, the grid's cells and badges, the viewport's
//! notice, the virtual folders and node rows) says it with the same
//! symbol and words. A picture that cannot come never leaves a bare
//! placeholder: the file type alone ("JPG") said nothing of a photo held
//! on another node whose picture was never fetched (an owner report,
//! 2026-12-03). The grid records each photo's reason in
//! [`crate::library::Library::no_picture`].
//!
//! A photo held only on another node, shown in Compare, has its original
//! asked of the photo-access layer for its renders (`photo.get`, the same
//! path as the darkroom's, [`crate::remote_original`]); Compare's asker
//! ([`crate::compare_originals`]) records each step here.

use helios_core::Message;
use helios_node_core::photo_access::Reason;

/// Its plain words, the tooltip and the accessible name: a node offline
/// says when it was last reached, in the system's time zone
/// ([`crate::library::seen_text`]).
pub fn words(reason: &Reason) -> Message {
    reason.message_with(|since| Some(crate::library::seen_text(since.saturating_mul(1000))))
}

/// Logs `reason` for photo `id`, in English: a warning when the picture
/// cannot come, a note for a fetch starting; nothing while a thumbnail is
/// awaited from its node (a NAS's photos are thousands).
pub fn log(reason: &Reason, id: &str) {
    if matches!(reason, Reason::Awaiting { .. }) {
        return;
    }
    let said = words(reason).english;
    if reason.on_the_way() {
        log::info!(target: "helios::picture", "no picture of {id} yet: {said}");
    } else {
        log::warn!(target: "helios::picture", "no picture of {id}: {said}");
    }
}

/// Draws `reason`'s symbol centred over `area` (a display's picture: a
/// Compare pane), named by its words (accessible name and tooltip).
#[expect(
    clippy::disallowed_methods,
    reason = "over the image: a display's no-picture symbol, centred on the picture it stands for"
)]
pub fn symbol(ui: &mut egui::Ui, area: egui::Rect, reason: &Reason) {
    let room = egui::Rect::from_center_size(area.center(), egui::vec2(96.0, 96.0));
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(room)
            .layout(egui::Layout::top_down(egui::Align::Center)),
        |ui| symbol_here(ui, reason),
    );
}

/// Draws `reason`'s symbol where the layout puts it (centred by a
/// centred layout: an empty grid's), named by its words (accessible
/// name and tooltip).
pub fn symbol_here(ui: &mut egui::Ui, reason: &Reason) {
    use egui_pop::core::icon::{Icon, IconWidget, Size, Tone};
    let icon = egui_pop::core::icon::registry::resolve(reason.icon(), "no picture")
        .unwrap_or(Icon::Warning);
    let said = crate::i18n::text(ui.ctx(), words(reason));
    let tone = if reason.on_the_way() {
        Tone::Info
    } else {
        Tone::Warning
    };
    ui.add(
        IconWidget::new(icon)
            .size(Size::Panel)
            .tone(tone)
            .label(&said),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Reason> {
        vec![
            Reason::Awaiting {
                node: String::new(),
            },
            Reason::Coming {
                from: String::new(),
                done: 0,
                total: 0,
            },
            Reason::Coming {
                from: "cloudy".into(),
                done: 0,
                total: 0,
            },
            Reason::NodeOffline {
                node: "cloudy".into(),
                since: None,
            },
            Reason::FetchFailed {
                driver: "cloudy".into(),
                detail: "refused".into(),
            },
            Reason::Unreadable {
                detail: "truncated".into(),
            },
            Reason::VolumeUnplugged {
                volume: "Ann's card".into(),
            },
            Reason::NoCopy,
            Reason::AccountSignedOut {
                connector: "Google Photos".into(),
            },
            Reason::NoPreview,
        ]
    }

    #[test]
    fn every_reason_has_a_known_icon_and_plain_words() {
        for reason in all() {
            assert!(
                egui_pop::core::icon::registry::is_known(reason.icon()),
                "{}",
                reason.icon()
            );
            assert!(!words(&reason).english.is_empty());
        }
        assert_eq!(
            words(&Reason::NodeOffline {
                node: "cloudy".into(),
                since: None,
            })
            .english,
            "On cloudy, offline"
        );
        assert!(
            words(&Reason::NodeOffline {
                node: "cloudy".into(),
                since: Some(1_764_780_000),
            })
            .english
            .starts_with("On cloudy, offline since ")
        );
    }
}
