kind: added
release: minor

A node can be made power-aware (`[power] aware = true`, off by default): while no desktop is connected, it defers its daily full volume pass, its library publish and its scheduled folder scan, and runs them in one batch when a desktop connects or in a nightly window (`[power] window`), so a NAS can power off. Backups, requests, folder changes and volume events still run at once.
