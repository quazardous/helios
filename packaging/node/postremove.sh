#!/bin/sh
# helios-node's post-remove: the unit gone from systemd's view. The
# library (/var/lib/helios), the config and the helios user stay: they
# hold the person's data.
if [ -d /run/systemd/system ]; then
  systemctl daemon-reload >/dev/null 2>&1 || :
fi
exit 0
