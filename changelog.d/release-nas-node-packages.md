kind: added
release: minor

The headless node ships as packages: an .rpm and a .deb for helios-node (glibc 2.35 or newer, a systemd unit installed disabled, a dedicated user), a static helios-node for any Linux (x86_64 and aarch64) for appliance NASes, and a multi-arch image on GHCR. `helios-node-setup` installs the service as a dedicated user, an existing user or a user unit, after checking folder rights.
