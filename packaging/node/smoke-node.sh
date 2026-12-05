#!/usr/bin/env bash
# Checks the installed helios-node package (packaging/node/packages.sh),
# as root in a clean distribution container, once
# packaging/linux/smoke-install.sh installed it (with the helios-cli
# package it pulls in):
#
#   packaging/node/smoke-node.sh PICTURE...
#
# Checks the layout (programs, unit installed and not enabled, the helios
# user, the example config's owner and mode); prints the example config's
# resolved setup; starts the node as the helios user on a fresh library
# root with one auto-import folder holding the PICTUREs, waits until each
# is imported and stops it with SIGTERM. smoke-install.sh then removes it.
set -euo pipefail

fail() {
  echo "FAIL: $*"
  exit 1
}

echo "== layout"
for f in /usr/bin/helios-node /usr/bin/helios-node-setup /usr/lib/systemd/system/helios-node.service \
  /usr/lib/sysusers.d/helios-node.conf /etc/helios/node.toml \
  /usr/share/licenses/helios-node/LICENSE; do
  [ -e "$f" ] || fail "$f is missing"
done
# The format marker the update check reads (crates/helios-update).
format=rpm
if command -v dpkg-query >/dev/null && dpkg-query -W helios-node >/dev/null 2>&1; then format=deb; fi
[ "$(cat /usr/lib/helios-node/PACKAGE 2>/dev/null)" = "$format" ] ||
  fail "/usr/lib/helios-node/PACKAGE does not say $format"
getent passwd helios >/dev/null || fail "no helios user"
[ "$(stat -c '%U:%G %a' /etc/helios/node.toml)" = "root:helios 640" ] ||
  fail "/etc/helios/node.toml is $(stat -c '%U:%G %a' /etc/helios/node.toml), not root:helios 640"
# The folder too: rpm resets both to root:root on an upgrade.
[ "$(stat -c '%U:%G %a' /etc/helios)" = "root:helios 750" ] ||
  fail "/etc/helios is $(stat -c '%U:%G %a' /etc/helios), not root:helios 750"
[ "$(stat -c '%U:%G' /var/lib/helios)" = "helios:helios" ] || fail "/var/lib/helios is not the helios user's"
if ls /etc/systemd/system/*.wants/helios-node.service >/dev/null 2>&1; then
  fail "the service was enabled by the install"
fi
grep -q '^ExecStart=/usr/bin/helios-node --config /etc/helios/node.toml$' \
  /usr/lib/systemd/system/helios-node.service || fail "the unit's ExecStart"
echo "ldd:"
ldd /usr/bin/helios-node
! ldd /usr/bin/helios-node | grep -Eqi 'vulkan|libGL|libEGL|wayland|libX' || fail "a GPU or display library"

echo "== the example config"
runuser -u helios -- helios-node --config /etc/helios/node.toml --print-config | tee /tmp/print.txt
grep -q '^library_root = (none)  (default)$' /tmp/print.txt || fail "--print-config: the shipped root is not commented out"
# The root chosen in node.env, as an administrator does.
runuser -u helios -- env HELIOS_LIBRARY_ROOT=/var/lib/helios/library \
  helios-node --config /etc/helios/node.toml --print-config | tee /tmp/print.txt
grep -q '^library_root = /var/lib/helios/library  (env)$' /tmp/print.txt || fail "--print-config with HELIOS_LIBRARY_ROOT"
# No root: refused, with a non-zero exit systemd shows.
if runuser -u helios -- helios-node --config /etc/helios/node.toml 2>/tmp/refused.txt; then
  fail "the node started with no library root"
fi
grep -q 'no library root' /tmp/refused.txt || fail "no clear refusal: $(cat /tmp/refused.txt)"
runuser -u helios -- helios --version

echo "== a node importing a declared folder"
base="$(mktemp -d /var/tmp/helios-smoke.XXXXXX)"
mkdir -p "$base/incoming"
cp "$@" "$base/incoming/"
cat >"$base/node.toml" <<CONFIG
library_root = "library"

[[folders]]
path = "incoming"
import = "copy"
CONFIG
chown -R helios:helios "$base"
want=$#
# setpriv execs the node as the helios user, so $pid is the node itself:
# runuser would stay its parent, forward the SIGTERM and then die of it
# (exit 143) however cleanly the node stopped.
setpriv --reuid=helios --regid=helios --init-groups \
  helios-node --config "$base/node.toml" >"$base/out.log" 2>"$base/err.log" &
pid=$!
# The pictures under the library root so far. The node creates the root
# once it starts: until then find fails, which under pipefail (and set -e)
# would end this script at once, with no word of why.
count() {
  if [ -d "$base/library" ]; then
    find "$base/library" -type f -iname '*.jpg' | wc -l
  else
    echo 0
  fi
}
# On an unexpected exit, say where and show what the node printed.
trap 'echo "FAIL: line $LINENO, exit $?"; echo "--- the node output"; cat "$base/out.log" "$base/err.log" 2>/dev/null' ERR
# The pictures were just copied: the node imports a file once it has stood
# still for its settle window (30 s), so the wait is 90 s.
imported=0
for _ in $(seq 1 180); do
  imported="$(count)"
  [ "$imported" -ge "$want" ] && break
  kill -0 "$pid" 2>/dev/null || break
  sleep 0.5
done
head -n1 "$base/out.log"
kill -TERM "$pid" 2>/dev/null || :
status=0
wait "$pid" || status=$?
echo "--- the node's error output"
cat "$base/err.log"
grep -q '^ready ' "$base/out.log" || fail "the node never said ready"
[ "$imported" -ge "$want" ] || fail "$imported of $want pictures imported"
[ "$status" -eq 0 ] || fail "the node exited $status after SIGTERM"
find "$base/library" -type f -iname '*.jpg' | sed "s|$base/||"
trap - ERR
echo "$imported of $want pictures imported, the node stopped cleanly"

echo "node checks passed"
