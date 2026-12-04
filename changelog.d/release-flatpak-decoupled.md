kind: internal

The release workflow publishes the release first, once the Linux build and its smoke tests pass, then attaches each bundle (Linux tarball and AppImage, .deb and .rpm, Windows, macOS, static node, Flatpak) by its own job: one bundle that fails, such as the Flatpak during a Flathub outage, holds nothing else back and is rerun alone. Each bundle adds its lines to SHA256SUMS and removes itself from the notes' list of bundles still coming; Flathub fetches, uploads and the node image push are retried.
