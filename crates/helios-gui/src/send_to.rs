//! Sending an item to a Studio (`docs/design/ergonomics.md`, "Sending
//! to a Studio"): one bus command, [`COMMAND`] (`send.to {template,
//! item}`), behind every "Show in Library", "Show in Activity" and the
//! photo menu's "Send to ›".
//!
//! The target's core declares how it receives an item, in its panel
//! declaration ([`crate::panel_registry::ReceiveDecl`]): the verb its
//! buttons say ("Show in Library", "Add to Compare"; "Open in Image"
//! when it declares none), its symbol, the item kinds it takes and the
//! bus command it runs on one.
//!
//! The command finds the nearest Studio of that template (the origin's
//! own, else the one the user worked in last), brings its window to
//! the front, focuses its core and runs the core's effect there. With
//! none open, it opens one (beside the origin) and the item follows once
//! it shows. It never switches a window's place: a place changes only
//! when the user picks one.

use helios_core::Message;
use serde_json::{Value, json};

use crate::dialogs::MenuItem;
use crate::panel_registry::{self, ItemKind};

/// `send.to`: an item sent to the nearest Studio of a template.
pub const COMMAND: &str = "send.to";

/// [`COMMAND`]'s title (category Window).
pub const TITLE: &str = "Send an item to a Studio (`template`: library, activity, image or compare; `item`: `{kind: photos, ids}`, `{kind: import, import}` (an import history's record), `{kind: job, id}` (a promise) or `{kind: job, job}` (a journal id)): the nearest one of that template (the origin's own, else the one worked in last) comes forward, its core focused, and acts on the item as its core declares (show it, select it, add it); with none open, one opens beside the origin and takes the item once it shows. No window's place changes";

/// How many frames an item waits for the Studio opened for it.
pub const PENDING_FRAMES: u32 = 120;

/// The item of photos `ids`.
pub fn photos(ids: &[String]) -> Value {
    json!({ "kind": ItemKind::Photos.as_str(), "ids": ids })
}

/// The item of the import of the history's record `id`.
pub fn import(id: &str) -> Value {
    json!({ "kind": ItemKind::Import.as_str(), "import": id })
}

/// The item of the job whose journal id is `job` (a failed job's
/// notice names it so).
pub fn job(job: &str) -> Value {
    json!({ "kind": ItemKind::Job.as_str(), "job": job })
}

/// `send.to`'s arguments: `item` to `template`.
pub fn args(template: &str, item: Value) -> Value {
    json!({ "template": template, "item": item })
}

/// What a button sending to `template` says: its core's verb, else
/// "Open in { $template }"; `None` for a target no core receives for.
pub fn label(template: &str) -> Option<Message> {
    panel_registry::receiver(template).map(|(_, r)| r.label())
}

/// The kind of `item`, checked.
pub fn kind_of(item: &Value) -> Result<ItemKind, String> {
    let word = item["kind"]
        .as_str()
        .ok_or("`item.kind`: photos, import or job")?;
    ItemKind::parse(word)
        .ok_or_else(|| format!("`item.kind`: `{word}` is not photos, import or job"))
}

/// The "Send to ›" entries for `item`: one per Studio whose core takes
/// it, saying that core's verb.
pub fn menu_items(ctx: &egui::Context, item: &Value) -> Vec<MenuItem> {
    let Ok(kind) = kind_of(item) else {
        return Vec::new();
    };
    panel_registry::receiving(kind)
        .into_iter()
        .map(|r| {
            MenuItem::run(COMMAND, args(r.target, item.clone()))
                .labeled(crate::i18n::text(ctx, r.label()))
        })
        .collect()
}

/// The submenu's name: "Send to".
pub fn menu_title() -> Message {
    Message::new("gui-send-to", "Send to")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn english(m: Message) -> String {
        m.english
    }

    #[test]
    fn a_core_says_its_verb_and_one_without_says_open_in() {
        assert_eq!(
            english(label(panel_registry::LIBRARY).unwrap()),
            "Show in Library"
        );
        assert_eq!(
            english(label(panel_registry::ACTIVITY).unwrap()),
            "Show in Activity"
        );
        assert_eq!(
            english(label(panel_registry::COMPARE_TARGET).unwrap()),
            "Add to Compare"
        );
        // The Image declares no verb.
        let (_, image) = panel_registry::receiver(panel_registry::IMAGE_TARGET).unwrap();
        assert!(image.verb.is_none());
        assert_eq!(english(image.label()), "Open in Image");
        assert!(label("nowhere").is_none());
    }

    #[test]
    fn each_target_is_received_once_and_its_effect_is_a_command_word() {
        let targets: Vec<&str> = panel_registry::receivers().map(|(_, r)| r.target).collect();
        for (i, t) in targets.iter().enumerate() {
            assert!(!targets[..i].contains(t), "{t} twice");
        }
        for (decl, r) in panel_registry::receivers() {
            assert!(!r.accepts.is_empty(), "{}", decl.id);
            assert!(r.effect.contains('.'), "{}", r.effect);
            // A template's core receives for that template.
            if let Some(t) = decl.template {
                assert_eq!(r.target, t, "{}", decl.id);
            }
        }
    }

    #[test]
    fn items_say_their_kind_and_only_the_takers_are_offered() {
        let item = photos(&["a".into()]);
        assert_eq!(kind_of(&item), Ok(ItemKind::Photos));
        assert!(kind_of(&json!({ "kind": "folder" })).is_err());
        let takers: Vec<&str> = panel_registry::receiving(ItemKind::Photos)
            .into_iter()
            .map(|r| r.target)
            .collect();
        assert_eq!(
            takers,
            [
                panel_registry::IMAGE_TARGET,
                panel_registry::LIBRARY,
                panel_registry::COMPARE_TARGET
            ]
        );
        let jobs: Vec<&str> = panel_registry::receiving(ItemKind::Job)
            .into_iter()
            .map(|r| r.target)
            .collect();
        assert_eq!(jobs, [panel_registry::ACTIVITY]);
        // Each effect's arguments carry the item.
        let (_, compare) = panel_registry::receiver(panel_registry::COMPARE_TARGET).unwrap();
        assert_eq!((compare.args)(&item), json!({ "images": ["a"] }));
        let (_, library) = panel_registry::receiver(panel_registry::LIBRARY).unwrap();
        assert_eq!((library.args)(&import("r1")), json!({ "import": "r1" }));
    }
}
