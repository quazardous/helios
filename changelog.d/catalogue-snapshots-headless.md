kind: added

A headless node takes its own catalogue snapshots on a schedule (`[catalogue] snapshot_every`, daily by default, at low priority) and answers the `library.catalogue.snapshot`, `snapshots` and `restore` commands. A restore can fetch a paired node's snapshot over the object link, verified on receipt, and restores library-wide only, as the desktop now does: the node keeps its settings, secrets and identity. Snapshots kept per backup disk is a setting of its own (`catalogue.snapshotsKeptPerSupport`, 5 by default).
