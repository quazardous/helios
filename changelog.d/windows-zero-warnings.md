kind: internal

Zero warnings on Windows too: the Windows CI build fails on a warning, as the Linux jobs do. Test helpers used only by Unix-gated tests are gated to Unix with them. Every lint exception now says why: `clippy::allow_attributes_without_reason` is on for the workspace, the bare exceptions carry a reason, and those already allowed workspace-wide (the cast lints, `too_many_lines`) are removed.
