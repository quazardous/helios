#!/usr/bin/env bash
# Smoke test of the helios-node .rpm or .deb (packaging/node/packages.sh),
# run as root in a clean distribution container by
# packaging/node/smoke-containers.sh:
#
#   packaging/node/smoke-package.sh PACKAGE PICTURE...
#   packaging/node/smoke-package.sh --refused PACKAGE
#
# Installs it with the distribution's own tool (dnf or apt), so its
# declared dependencies must resolve there; checks the layout (programs,
# unit installed and not enabled, the helios user, the example config's
# owner and mode); prints the example config's resolved setup; starts the
# node as the helios user on a fresh library root with one auto-import
# folder holding the PICTUREs, waits until each is imported, stops it with
# SIGTERM; removes the package. With --refused, the install must fail on
# a dependency (an older glibc), not install a program that cannot run.
set -euo pipefail

fail() {
  echo "FAIL: $*"
  exit 1
}

refused=no
if [ "${1:-}" = --refused ]; then
  refused=yes
  shift
fi
pkg="$(realpath "$1")"
shift

echo "== system"
grep PRETTY_NAME /etc/os-release
echo "glibc $(getconf GNU_LIBC_VERSION)"
case "$pkg" in
  *.rpm)
    kind=rpm
    install() { dnf install -y -q "$pkg"; }
    remove() { dnf remove -y -q helios-node; }
    installed() { rpm -q helios-node >/dev/null 2>&1; }
    files() { rpm -ql helios-node; }
    ;;
  *.deb)
    kind=deb
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -q >/dev/null
    install() { apt-get install -y -q "$pkg"; }
    remove() { apt-get purge -y -q helios-node; }
    installed() { dpkg -s helios-node >/dev/null 2>&1; }
    files() { dpkg -L helios-node; }
    ;;
  *) fail "not an .rpm or a .deb: $pkg" ;;
esac

if [ "$kind" = rpm ]; then
  echo "== the .rpm's glibc requirements"
  rpm -qp --requires "$pkg" | tee /tmp/requires.txt
  # The floor by the glibc package's version (RHEL 9 backports GLIBC_2.35
  # symbols into its 2.34) and by the soname's symbol version.
  grep -qx 'glibc >= 2.35' /tmp/requires.txt || fail "the .rpm does not require glibc >= 2.35"
  grep -qxF 'libc.so.6(GLIBC_2.35)(64bit)' /tmp/requires.txt ||
    fail "the .rpm does not require libc.so.6(GLIBC_2.35)(64bit)"
fi

if [ "$refused" = yes ]; then
  echo "== install, which must be refused"
  if install >/tmp/install.log 2>&1; then
    cat /tmp/install.log
    fail "the package installed on a system below its glibc floor"
  fi
  cat /tmp/install.log
  grep -qi 'glibc\|libc6' /tmp/install.log || fail "refused, but not for glibc"
  ! installed || fail "helios-node is installed"
  [ ! -e /usr/bin/helios-node ] || fail "/usr/bin/helios-node was left behind"
  echo "package refused as expected ($kind): glibc below the floor"
  exit 0
fi

echo "== install"
# The distribution's minimal image may lack the tools the scripts and
# this test use (useradd, runuser, procps).
case "$kind" in
  rpm) dnf install -y -q shadow-utils util-linux procps-ng >/dev/null ;;
  deb) apt-get install -y -q passwd util-linux procps >/dev/null ;;
esac
install
files >/tmp/files.txt
echo "$(wc -l </tmp/files.txt) paths installed"

echo "== layout"
for f in /usr/bin/helios-node /usr/bin/helios /usr/lib/systemd/system/helios-node.service \
  /usr/lib/sysusers.d/helios-node.conf /etc/helios/node.toml \
  /usr/share/licenses/helios-node/LICENSE; do
  [ -e "$f" ] || fail "$f is missing"
done
getent passwd helios >/dev/null || fail "no helios user"
[ "$(stat -c '%U:%G %a' /etc/helios/node.toml)" = "root:helios 640" ] ||
  fail "/etc/helios/node.toml is $(stat -c '%U:%G %a' /etc/helios/node.toml), not root:helios 640"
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
grep -q '^library_root = /var/lib/helios/library  (file)$' /tmp/print.txt || fail "--print-config"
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

echo "== remove"
remove
! installed || fail "helios-node is still installed"
for f in /usr/bin/helios-node /usr/bin/helios /usr/lib/systemd/system/helios-node.service; do
  [ ! -e "$f" ] || fail "$f left behind"
done
echo "package smoke test passed ($kind)"
