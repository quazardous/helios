kind: internal

A pull request that adds a line to `helios-gui`'s `shell.rs` (or to `tests/it/shell_followers.rs`) now brings in `test-crate crate=helios-gui test=it filter=shell_followers::`: `manifest check` asks for it, and the gate adds it. A renamed per-pass follower turned `next` red once when a narrow manifest skipped that guard.
