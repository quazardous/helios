kind: internal

`cargo xtask manifest check` refuses a `test-crate` line whose `crate=` is not a workspace member or whose `test=` names a target the crate lacks (`test=lib` on a bin-only crate such as xtask, an unknown integration test, a module helios-gui's `it` binary does not declare), naming the line and listing the crate's valid targets, so the box no longer fails such a job after the gate has waited on it.
