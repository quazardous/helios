kind: internal

The release workflow publishes without waiting for the Flatpak: an outage of Flathub no longer holds back the AppImage, the packages, the node image and winget. The Flatpak bundle is attached to the Release, with its checksum, by its own job once it passes, and that job can be rerun alone; its Flathub fetches are retried 3 times.
