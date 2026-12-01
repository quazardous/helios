kind: changed

A headless node's library root must now be chosen: `--library-root`, `HELIOS_LIBRARY_ROOT` (the service reads `/etc/helios/node.env`) or `library_root` in the config file. With none, the node refuses to start and says how to set it: an installed node relying on the packaged example root must set one, as the packaged `node.toml` now ships it commented out. At start, a root that is not empty and not this node's own is refused with its reason.
