#!/usr/bin/env bash
# The test of the helios-node package's post-install: run with a fake
# systemctl (and user tools) on PATH, as rpm and dpkg call it, it restarts
# a running node on an upgrade only, never on a first install. No root.
#
#   packaging/node/test-scriptlets.sh
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/helios-scriptlets-test.XXXXXX")
trap 'rm -rf "${work:?}"' EXIT
stubs=$work/bin
calls=$work/calls
fake=$work/root
mkdir -p "$stubs"
for tool in systemctl systemd-sysusers chown chgrp chmod; do
  printf '#!/bin/sh\necho "%s $*" >>"%s"\n' "$tool" "$calls" >"$stubs/$tool"
done
chmod +x "$stubs"/*

failures=0
# postinst NAME WANT_RESTART ARGS...: runs the post-install with ARGS.
postinst() {
  local name=$1 want=$2
  shift 2
  rm -rf "${fake:?}"
  mkdir -p "$fake/run/systemd/system" "$fake/etc/helios"
  : >"$calls"
  if ! env PATH="$stubs:$PATH" HELIOS_SCRIPTLET_ROOT="$fake" sh "$here/postinstall.sh" "$@" >"$work/out" 2>&1; then
    echo "FAIL $name: exit code"; cat "$work/out"; failures=$((failures + 1)); return
  fi
  local got=no
  ! grep -qxF "systemctl try-restart helios-node.service" "$calls" || got=yes
  # The config's group: set on a first install, kept on an upgrade
  # (helios-node-setup may have given it to a user mode's group).
  local chgrp=no
  ! grep -q "^chgrp helios .*/etc/helios/node.toml" "$calls" || chgrp=yes
  local want_chgrp=yes
  [[ $want == no ]] || want_chgrp=no
  if [[ $got == "$want" && $chgrp == "$want_chgrp" ]] && grep -qxF "systemctl daemon-reload" "$calls" &&
    ! grep -q "enable\|systemctl start\|systemctl restart" "$calls"; then
    echo "ok   $name"
  else
    echo "FAIL $name (try-restart: $got, want $want; config chgrp: $chgrp, want $want_chgrp)"; sed 's/^/     | /' "$calls"
    failures=$((failures + 1))
  fi
}

postinst "rpm first install: no restart" no 1
postinst "rpm upgrade: try-restart" yes 2
postinst "deb first install: no restart" no configure ""
postinst "deb first install, no version given: no restart" no configure
postinst "deb upgrade: try-restart" yes configure 0.95.0
postinst "deb reconfigure after abort-upgrade: no restart" no abort-upgrade 0.95.0

if ((failures)); then
  echo "$failures failure(s)"
  exit 1
fi
echo "all passed"
