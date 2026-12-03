//! The small wizard (`docs/design/ergonomics.md`, "Wizards"): one to
//! three steps of declared form fields, shown as a sheet over the window
//! it is opened from. The sheet blocks that window alone: the other
//! windows and networks keep working. It has no panels.
//!
//! - **Declaration:** a [`SmallWizard`] wraps an admin-forms wizard
//!   (`egui_pop::api::admin::model::Wizard`) and checks it stays small:
//!   one to [`MAX_STEPS`] steps, and no summary step (its last step
//!   finishes).
//! - **Result:** finishing runs the wizard's command with the draft
//!   (its `args`, `${key}` taken from the fields). That command belongs to
//!   what opened the wizard, so the result goes back to its origin; for
//!   example, Storage › Nodes lists the node "Add a node" added.
//! - **Opening:** [`open_args`] gives `admin.wizard.open` its arguments
//!   with `"sheet": true`, for a declared action or a command; [`open`]
//!   opens it from code. Cancel, Escape or the window closing end it with
//!   nothing run.
//!
//! egui-pop draws it (`Admin::open_sheet_wizard`): Enter goes next or
//! finishes, Escape cancels (asking first once something was entered),
//! and the step is announced to assistive technology.
//!
//! ```
//! use egui_pop::api::admin::model::{Field, FieldKind, Wizard};
//! use helios_ui::small_wizard::{self, SmallWizard};
//!
//! let w = Wizard::new("rename", "Rename", "app.rename")
//!     .step("name", "Name", |s| {
//!         s.field(Field::draft("rename", "name", "Name", FieldKind::Text).required());
//!     })
//!     .no_summary();
//! let small = SmallWizard::new(w).unwrap();
//! assert_eq!(small.id(), "rename");
//! assert_eq!(small_wizard::open_args("rename", None)["sheet"], true);
//! ```

use egui_pop::api::admin::ADMIN;
use egui_pop::api::admin::model::Wizard;
use egui_pop::api::app::AppHandle;
use serde_json::{Value, json};

/// The most steps a small wizard has: a longer task is an activity
/// wizard (a window of its own).
pub const MAX_STEPS: usize = 3;

/// A small wizard's declaration: a wizard of the admin forms, checked
/// small.
#[derive(Clone, Debug)]
pub struct SmallWizard(Wizard);

impl SmallWizard {
    /// Checks `wizard` is small: one to [`MAX_STEPS`] steps and no
    /// summary step. The reason when it is not.
    pub fn new(wizard: Wizard) -> Result<Self, String> {
        let id = &wizard.meta.id;
        let n = wizard.steps.len();
        if n == 0 || n > MAX_STEPS {
            return Err(format!(
                "the small wizard `{id}` has {n} steps: one to {MAX_STEPS}"
            ));
        }
        if wizard.summary {
            return Err(format!(
                "the small wizard `{id}` has a summary step: its last step finishes (`no_summary`)"
            ));
        }
        Ok(Self(wizard))
    }

    /// Its id, which [`open_args`] and [`open`] name.
    pub fn id(&self) -> &str {
        &self.0.meta.id
    }

    /// The wizard, for the Settings manifest that declares it.
    pub fn wizard(self) -> Wizard {
        self.0
    }
}

/// `admin.wizard.open`'s arguments for the small wizard `id`, as a sheet,
/// its fields starting at `values` when given.
pub fn open_args(id: &str, values: Option<Value>) -> Value {
    let mut args = json!({ "id": id, "sheet": true });
    if let Some(v) = values {
        args["values"] = v;
    }
    args
}

/// The command that opens a small wizard ([`open_args`] are its
/// arguments).
pub fn open_command() -> &'static str {
    OPEN
}

/// egui-pop's `admin.wizard.open` (checked equal by a test).
const OPEN: &str = "admin.wizard.open";

/// Opens the small wizard `id` as a sheet over the window being drawn or
/// commanded; its state, or why it did not open (another wizard runs, no
/// such wizard).
pub fn open(app: &AppHandle, id: &str, values: Option<Value>) -> Result<Value, String> {
    let admin = app.service(&ADMIN).ok_or("no Settings app")?;
    let values = values
        .and_then(|v| v.as_object().cloned())
        .map(|o| o.into_iter().collect())
        .unwrap_or_default();
    admin.open_sheet_wizard(app, id, None, values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_pop::api::admin::CMD_WIZARD_OPEN;
    use egui_pop::api::admin::model::{Field, FieldKind};

    #[test]
    fn it_opens_through_the_admins_command() {
        assert_eq!(open_command(), CMD_WIZARD_OPEN.as_str());
    }

    #[test]
    fn a_small_wizard_has_one_to_three_steps_and_no_summary() {
        let step = |w: Wizard, id: &str| {
            w.step(id, id, |s| {
                s.field(Field::draft("w", id, id, FieldKind::Text));
            })
        };
        let w = Wizard::new("w", "W", "app.w");
        assert!(SmallWizard::new(w.clone().no_summary()).is_err(), "no step");
        let one = step(w.clone(), "a").no_summary();
        assert!(SmallWizard::new(one.clone()).is_ok());
        let summary = step(w.clone(), "a");
        assert!(SmallWizard::new(summary).unwrap_err().contains("summary"));
        let four = ["a", "b", "c", "d"]
            .iter()
            .fold(w, |w, id| step(w, id))
            .no_summary();
        assert!(SmallWizard::new(four).unwrap_err().contains("4 steps"));
    }
}
