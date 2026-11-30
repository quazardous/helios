#!/bin/sh
# helios-node's pre-remove: stops and disables the service on removal
# (not on an upgrade: rpm passes 1, dpkg `upgrade`).
case "$1" in 1 | upgrade) exit 0 ;; esac
if [ -d /run/systemd/system ]; then
  systemctl disable --now helios-node.service >/dev/null 2>&1 || :
fi
exit 0
