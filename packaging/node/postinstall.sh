#!/bin/sh
# helios-node's post-install (.rpm and .deb): the helios user, its state
# folder, the config readable by its group. The service is never enabled
# nor started here: `systemctl enable --now helios-node` once node.toml is
# edited. An upgrade restarts it if it was running, so the node runs the
# new program: rpm passes the count of installed versions (2 or more on an
# upgrade), dpkg `configure` with the previous version (empty on a first
# install).
#
# HELIOS_SCRIPTLET_ROOT prefixes the system paths, for
# packaging/node/test-scriptlets.sh only.
set -e
root=${HELIOS_SCRIPTLET_ROOT:-}
upgrade=0
case "${1:-}" in
configure) [ -z "${2:-}" ] || upgrade=1 ;;
'' | *[!0-9]*) ;;
*) [ "$1" -lt 2 ] || upgrade=1 ;;
esac
if command -v systemd-sysusers >/dev/null 2>&1; then
  systemd-sysusers /usr/lib/sysusers.d/helios-node.conf
elif ! getent passwd helios >/dev/null; then
  useradd --system --user-group --home-dir /var/lib/helios --shell /usr/sbin/nologin helios
fi
mkdir -p "$root/var/lib/helios"
chown helios:helios "$root/var/lib/helios"
chmod 0750 "$root/var/lib/helios"
# The config to the helios group on a first install only: an upgrade keeps
# the group helios-node-setup gave it (a user mode runs in another one).
if [ "$upgrade" = 0 ]; then
  chgrp helios "$root/etc/helios" "$root/etc/helios/node.toml"
fi
if [ -d "$root/run/systemd/system" ]; then
  systemctl daemon-reload || :
  if [ "$upgrade" = 1 ]; then
    systemctl try-restart helios-node.service || :
  fi
fi
exit 0
