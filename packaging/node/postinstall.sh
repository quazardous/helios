#!/bin/sh
# helios-node's post-install (.rpm and .deb): the helios user, its state
# folder, the config readable by its group. The service is never enabled
# here: `systemctl enable --now helios-node` once node.toml is edited.
set -e
if command -v systemd-sysusers >/dev/null 2>&1; then
  systemd-sysusers /usr/lib/sysusers.d/helios-node.conf
elif ! getent passwd helios >/dev/null; then
  useradd --system --user-group --home-dir /var/lib/helios --shell /usr/sbin/nologin helios
fi
mkdir -p /var/lib/helios
chown helios:helios /var/lib/helios
chmod 0750 /var/lib/helios
chgrp helios /etc/helios /etc/helios/node.toml
if [ -d /run/systemd/system ]; then
  systemctl daemon-reload || :
fi
exit 0
