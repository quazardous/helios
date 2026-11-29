kind: added

A headless node for a NAS or a server: the `helios-node` .rpm and .deb, attached to each release (the node and the command line, glibc 2.35 or newer, no GPU), a systemd unit installed disabled that runs it as the `helios` user, sandboxed, at low priority, and an example `/etc/helios/node.toml`. A config's `listen` now refuses `tls://` and unknown schemes with a clear message instead of taking them for a socket path. See docs/nas.md.
