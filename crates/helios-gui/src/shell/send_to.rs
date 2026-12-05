//! `send.to` (`crate::send_to`): an item sent to the nearest Studio of a
//! template, its core acting on it as its receive contract declares.

use egui_pop::api::windows::WindowId;
use egui_pop::model::ids::PanelId;
use helios_shell::commands::Origin;
use serde_json::{Value, json};

use super::Shell;
use crate::panel_registry::{self, ReceiveDecl};
use crate::studio_topologies::{MAIN_WINDOW, StudioTopology};

/// An item waiting for the Studio opened for it.
#[derive(Clone, Debug)]
pub(super) struct Pending {
    /// `send.to`'s arguments.
    args: Value,
    /// The frames it still waits.
    frames: u32,
}

impl Shell {
    /// `send.to {template, item}`: the nearest Studio of `template` (the
    /// origin's own, else the one worked in last) comes forward, its
    /// core focused, and runs its effect on `item`; a target of no
    /// template (the Image, Compare) runs its effect, which shows it.
    /// With none open, its opening command runs and the item waits for
    /// it ([`Shell::deliver_pending_sends`]). No window's place changes.
    pub(super) fn send_to(&mut self, args: &Value) -> Result<Value, String> {
        let target = args["template"]
            .as_str()
            .ok_or("`template`: library, activity, image or compare")?;
        let (_, receive) = panel_registry::receiver(target)
            .ok_or_else(|| format!("`template`: no Studio receives for `{target}`"))?;
        let item = &args["item"];
        let kind = crate::send_to::kind_of(item)?;
        if !receive.takes(kind) {
            return Err(format!("`item`: {target} takes no {} item", kind.as_str()));
        }
        let effect = (receive.args)(item);
        if !is_template(target) {
            let ran = self.run(receive.effect, effect, Origin::User)?;
            return Ok(json!({ "template": target, "effect": receive.effect, "ran": ran }));
        }
        let origin = crate::command_origin::current().and_then(|o| o.topology);
        let nearest = self
            .topologies
            .borrow()
            .nearest(target, origin.as_deref())
            .cloned();
        if let Some(topology) = nearest {
            return self.deliver(&topology, receive, effect);
        }
        let Some(open) = receive.opens else {
            // Its effect opens it.
            let ran = self.run(receive.effect, effect, Origin::User)?;
            return Ok(json!({ "template": target, "effect": receive.effect, "ran": ran }));
        };
        self.run(open, Value::Null, Origin::User)?;
        self.sends.push(Pending {
            args: args.clone(),
            frames: crate::send_to::PENDING_FRAMES,
        });
        Ok(json!({ "template": target, "opened": open, "pending": true }))
    }

    /// `topology`'s window to the front, its core focused, the core's
    /// effect run on the item there.
    fn deliver(
        &mut self,
        topology: &StudioTopology,
        receive: &ReceiveDecl,
        mut effect: Value,
    ) -> Result<Value, String> {
        if receive.target == panel_registry::LIBRARY
            && let Some(args) = effect.as_object_mut()
        {
            // The topology's display: a Library view, else the main one.
            let view = if crate::library_views::is_view(&topology.core) {
                topology.core.clone()
            } else {
                crate::library::RESULTS_PANEL.to_string()
            };
            args.insert("view".into(), json!(view));
        }
        let app = self.core.app.handle().clone();
        let window = if topology.home == MAIN_WINDOW {
            WindowId::main()
        } else {
            WindowId::new(&topology.home)
        };
        app.raise_window(&window);
        if let Ok(core) = PanelId::new(&topology.core) {
            app.focus_panel(&core);
        }
        let ran = self.run(receive.effect, effect, Origin::User)?;
        Ok(json!({
            "template": receive.target,
            "topology": topology.id(),
            "core": topology.core,
            "effect": receive.effect,
            "ran": ran,
        }))
    }

    /// Each frame, once the topologies are seen: the items waiting for a
    /// Studio opened for them go to it once it shows; one whose Studio
    /// never showed is dropped, said in the log.
    pub(super) fn deliver_pending_sends(&mut self) {
        if self.sends.is_empty() {
            return;
        }
        for mut pending in std::mem::take(&mut self.sends) {
            let target = pending.args["template"].as_str().unwrap_or_default();
            let Some((_, receive)) = panel_registry::receiver(target) else {
                continue;
            };
            let found = self.topologies.borrow().nearest(target, None).cloned();
            match found {
                Some(topology) => {
                    let effect = (receive.args)(&pending.args["item"]);
                    if let Err(e) = self.deliver(&topology, receive, effect) {
                        self.warn(format!("{}: {e}", crate::send_to::COMMAND));
                    }
                }
                None if pending.frames > 0 => {
                    pending.frames -= 1;
                    self.sends.push(pending);
                }
                None => log::warn!(
                    target: "helios",
                    "{}: no {target} showed to take the item",
                    crate::send_to::COMMAND
                ),
            }
        }
    }
}

/// Whether `target` is a topology template (its Studios found among the
/// live topologies), not a display of no template.
fn is_template(target: &str) -> bool {
    target == panel_registry::LIBRARY || panel_registry::template(target).is_some()
}
