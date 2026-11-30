kind: added

`helios-node-setup` installs a headless node as a systemd service on a Linux NAS: under the package's dedicated user, an existing user (the default when the scanned folders belong to one) or a user unit that needs no root. It checks the folder rights as the service's user (printing the `setfacl` or `install -d` fix), the free space, the port and the firewall, writes the config and checks it with `helios-node --print-config`, then the unit, and prints everything with `--dry-run`. The Linux tarball ships it in `bin/`; docs/cli.md, "Setting up a NAS node", walks through the modes.
