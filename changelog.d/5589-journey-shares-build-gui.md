kind: internal

The box's `journey` and `scenarios` jobs no longer make a release build of the desktop of their own: they build helios-gui with `build-gui`'s exact command, so a gate's second job finds that build fresh, and the live scenario runner moved from an example of helios-gui to its own crate, `helios-scenario-runner` (an example pulled helios-gui's test dependencies into the release build and changed its features).
