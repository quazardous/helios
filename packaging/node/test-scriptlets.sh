#!/usr/bin/env bash
# The test of the helios-node package's post-install: run with a fake
# systemctl (and user tools) on PATH, as rpm and dpkg call it, it restarts
# a running node on an upgrade only, never on a first install, and gives the
# config to the service's group on a first install, or on an upgrade that
# finds it in root's group (rpm resets it there). No root.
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
# stat -c %g: the group the config is found in, FAKE_GID.
cat >"$stubs/stat" <<'STUB'
#!/bin/sh
echo "${FAKE_GID:-1000}"
STUB
chmod +x "$stubs"/*

failures=0
# postinst NAME WANT_RESTART WANT_CHGRP ARGS...: runs the post-install
# with ARGS; WANT_CHGRP is the group the config and its folder go to, or
# "no". FAKE_GID is the group they are found in, DROPIN_GROUP the Group=
# of helios-node-setup's drop-in (none when empty).
postinst() {
  local name=$1 want=$2 want_chgrp=$3
  shift 3
  rm -rf "${fake:?}"
  mkdir -p "$fake/run/systemd/system" "$fake/etc/helios"
  : >"$fake/etc/helios/node.toml"
  if [[ -n ${DROPIN_GROUP:-} ]]; then
    mkdir -p "$fake/etc/systemd/system/helios-node.service.d"
    printf '[Service]\nUser=someone\nGroup=%s\n' "$DROPIN_GROUP" \
      >"$fake/etc/systemd/system/helios-node.service.d/user.conf"
  fi
  : >"$calls"
  if ! env PATH="$stubs:$PATH" HELIOS_SCRIPTLET_ROOT="$fake" sh "$here/postinstall.sh" "$@" >"$work/out" 2>&1; then
    echo "FAIL $name: exit code"; cat "$work/out"; failures=$((failures + 1)); return
  fi
  local got=no
  ! grep -qxF "systemctl try-restart helios-node.service" "$calls" || got=yes
  local chgrp=no
  if grep -qxF "chgrp $want_chgrp $fake/etc/helios" "$calls" &&
    grep -qxF "chgrp $want_chgrp $fake/etc/helios/node.toml" "$calls"; then
    chgrp=$want_chgrp
  elif grep -q "^chgrp " "$calls"; then
    chgrp=other
  fi
  if [[ $got == "$want" && $chgrp == "$want_chgrp" ]] && grep -qxF "systemctl daemon-reload" "$calls" &&
    ! grep -q "enable\|systemctl start\|systemctl restart" "$calls"; then
    echo "ok   $name"
  else
    echo "FAIL $name (try-restart: $got, want $want; config chgrp: $chgrp, want $want_chgrp)"; sed 's/^/     | /' "$calls"
    failures=$((failures + 1))
  fi
}

# A first install finds the config in root's group (the package's).
FAKE_GID=0 postinst "rpm first install: no restart" no helios 1
FAKE_GID=0 postinst "deb first install: no restart" no helios configure ""
FAKE_GID=0 postinst "deb first install, no version given: no restart" no helios configure
FAKE_GID=0 postinst "deb reconfigure after abort-upgrade: no restart" no helios abort-upgrade 0.95.0
# An rpm upgrade resets the config to root's group: back to the service's.
FAKE_GID=0 postinst "rpm upgrade: try-restart, config back to helios" yes helios 2
FAKE_GID=0 DROPIN_GROUP=photos postinst "rpm upgrade, user mode: config back to its group" yes photos 2
# A dpkg upgrade keeps the group: left alone, a user mode's too.
FAKE_GID=1000 postinst "deb upgrade: try-restart, config group kept" yes no configure 0.95.0
FAKE_GID=1000 DROPIN_GROUP=photos postinst "deb upgrade, user mode: config group kept" yes no configure 0.95.0

if ((failures)); then
  echo "$failures failure(s)"
  exit 1
fi
echo "all passed"
