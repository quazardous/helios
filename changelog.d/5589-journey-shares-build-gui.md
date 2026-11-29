kind: internal

The box's `journey` and `scenarios` jobs no longer make a release build of the desktop of their own: `build-gui` now also builds the live scenario runner, and both jobs run its exact command, so a gate's second job finds that build fresh. The runner moved from an example of helios-gui to its own crate, `helios-scenario-runner`: as an example it pulled helios-gui's test dependencies into the release build and changed its features.
