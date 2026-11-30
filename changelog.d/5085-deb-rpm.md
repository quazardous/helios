kind: added

Linux: each release also ships the desktop's `.deb` (Debian 12, Ubuntu 22.04 and later) and `.rpm` (Fedora, RHEL 10 and its rebuilds), next to the node's. They install Helios in `/opt/helios`, put `helios` and `helios-gui` on the PATH and Helios in the desktop's menu, and bring the libraries the window needs. They need glibc 2.35, like the node's packages, and install beside the Flatpak and the AppImage; they conflict with the `helios-node` package, as they hold the node too.
