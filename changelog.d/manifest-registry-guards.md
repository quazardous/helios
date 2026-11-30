kind: internal

The manifest check and the gate now require the registry guard tests (settings, vault namespaces, commands, bus points) a change calls for; the gate reads each pull request's own Benchfile and no longer runs `check` and `build-gui` twice.
