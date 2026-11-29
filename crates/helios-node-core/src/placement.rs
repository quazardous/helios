//! Backups across the nodes (`docs/design/network-backup.md`, section 4):
//! the library's placement with the supports of paired nodes as targets
//! (`helios_library::backup::plan_across`), each copy there sent from
//! the photo's library copy over the node's object link
//! ([`crate::nodes::push`], resumable), verified and recorded by the
//! node, then recorded here as a verified copy on its support.
//!
//! - A node reached last time it was asked offers its supports with
//!   role backup or archive, a class that counts and room under their
//!   quota; an offline node's supports are never targets.
//! - A copy on an offline node keeps counting while it was verified
//!   within `backup.offline_copy.max_age_days`
//!   ([`backup::OFFLINE_COPY_MAX_AGE_DAYS`] by default); the reports say
//!   where the plan relies on one.
//! - Any number of nodes: every reached known node's supports are
//!   candidates. A photo several nodes hold is placed by the reached
//!   holder with the smallest vault id (`backup::network`).
//! - Nothing is deleted here.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use helios_core::jobs::Jobs;
use helios_library::backup::{self, Across, Push, Pushed, Report};
use helios_library::import::Report as Imported;
use helios_storage::strategy::Trigger;
use helios_storage::{VolumeId, Volumes};
use helios_vault::{Store, Vault};

use crate::{nodes, shared};

/// Sends copies to the vault's known nodes ([`nodes::push`]).
pub struct NodePush<'a, S: Store> {
    pub vault: &'a Vault<S>,
}

impl<S: Store> Push for NodePush<'_, S> {
    fn push(
        &self,
        node: &str,
        support: &VolumeId,
        path: &Path,
        file: &Path,
    ) -> Result<Pushed, String> {
        let vault_id = self
            .vault
            .known_node(node)?
            .and_then(|d| d["vault_id"].as_str().map(str::to_string))
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("node `{node}` has no vault id: pair it first"))?;
        let copy = nodes::push(self.vault, node, support.as_str(), path, file)?;
        Ok(Pushed {
            place: shared::remote_path(&vault_id, &copy.support, &copy.path.to_string_lossy()),
            path: copy.path,
            sent: copy.sent,
            already: copy.already,
        })
    }
}

/// This node's vault id.
fn own_vault<S: Store>(vault: &Vault<S>) -> Result<String, String> {
    Ok(nodes::identity(vault)?["vault_id"]
        .as_str()
        .unwrap_or_default()
        .to_string())
}

/// [`backup::run`] across the known nodes, copies on their supports sent
/// over their object links; an offline node's copy counts for
/// `max_age_days` after its last verification.
///
/// # Errors
/// As [`backup::run`].
pub fn run<S: Store>(
    vault: &Vault<S>,
    jobs: &Jobs,
    mounted: &dyn Volumes,
    trigger: Trigger,
    now: u64,
    cancel: Option<Arc<AtomicBool>>,
    max_age_days: u64,
) -> Result<Vec<Report>, String> {
    let push = NodePush { vault };
    let across = Across {
        push: &push,
        own: own_vault(vault)?,
        max_age_days,
    };
    backup::run_across(vault, jobs, mounted, trigger, now, cancel, Some(&across))
}

/// [`backup::after_import`] across the known nodes, as [`run`].
///
/// # Errors
/// As [`backup::after_import`].
pub fn after_import<S: Store>(
    vault: &Vault<S>,
    jobs: &Jobs,
    mounted: &dyn Volumes,
    imported: &Imported,
    now: u64,
    cancel: Option<Arc<AtomicBool>>,
    max_age_days: u64,
) -> Result<Vec<Report>, String> {
    let push = NodePush { vault };
    let across = Across {
        push: &push,
        own: own_vault(vault)?,
        max_age_days,
    };
    backup::after_import_across(vault, jobs, mounted, imported, now, cancel, Some(&across))
}
