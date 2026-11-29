kind: added

`helios-node --config node.toml` sets up a headless node from one file: the library root (the vault is created there on first run), read-only mapped folders, auto-import folders, backup supports with their role, quota, class (unsafe, normal, protected) and preference, the listen address and a `[settings]` table. Every key has a matching flag (`--library-root`, `--map-dir`, `--auto-import-dir`, `--support`, `--listen`), and `--print-config` shows the resolved setup with where each value came from.
