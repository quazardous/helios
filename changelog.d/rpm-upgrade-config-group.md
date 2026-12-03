kind: fixed
release: patch

Upgrading helios-node from an .rpm package (Fedora, Rocky Linux) no longer leaves /etc/helios and its node.toml to the root group, which stopped the node from reading its config: the upgrade gives them back to the service's group, helios or the one helios-node-setup chose. Debian and Ubuntu upgrades were not affected.
