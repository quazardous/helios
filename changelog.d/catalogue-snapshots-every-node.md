kind: added

Every node, the headless one included, takes catalogue snapshots, each a backup item of its own: the strategy's `catalogue` rule (by default one copy on a protected support, one on a normal one) places it on local disks and other nodes' supports, under `Helios Backup/.catalogue/`, verified on receipt, the newest five of a node kept per support. Restoring another node's snapshot brings back the library, never that node's settings, secrets or identity. The health check offers the last snapshot when the catalogue is missing or damaged.
