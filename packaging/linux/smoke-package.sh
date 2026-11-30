#!/usr/bin/env bash
# Smoke test of the .deb or the .rpm (packaging/linux/packages.sh), run as
# root in a clean distribution container (Debian, Ubuntu, Fedora, Rocky
# Linux) by packaging/linux/smoke-containers.sh:
#
#   packaging/linux/smoke-package.sh helios_VERSION_amd64.deb PICTURE.jpg
#   packaging/linux/smoke-package.sh helios-VERSION-1.x86_64.rpm PICTURE.jpg
#   packaging/linux/smoke-package.sh --refused PACKAGE
#
# Installs it with the distribution's own tool (apt or dnf), which proves
# its declared dependencies resolve there; checks the layout (/opt/helios,
# the /usr/bin links, the desktop entry, metainfo and icons) and that every
# library the window's program loads at run time is now present; runs the
# tarball's smoke test (packaging/linux/smoke.sh) on /opt/helios; then
# removes the package and checks none of its files is left behind. With
# --refused, the install must fail on a dependency (an older glibc), not
# install programs that cannot run. On each .rpm it first checks the
# package requires glibc >= 2.35 and libc.so.6(GLIBC_2.35)(64bit).
set -euo pipefail

refused=no
if [ "${1:-}" = --refused ]; then
  refused=yes
  shift
fi
pkg="$1"
picture="${2:-}"
here="$(cd "$(dirname "$0")" && pwd)"
id=io.github.quazardous.Helios
# What helios-gui loads with dlopen (winit, wgpu, egui's GL path); the
# packages declare who provides each (packaging/linux/nfpm.yaml).
loaded="libvulkan.so.1 libEGL.so.1 libwayland-client.so.0 libwayland-egl.so.1
libX11.so.6 libX11-xcb.so.1 libxcb.so.1 libXcursor.so.1 libXi.so.6
libxkbcommon.so.0 libxkbcommon-x11.so.0"

fail() {
  echo "FAIL: $*"
  exit 1
}

echo "== system"
grep PRETTY_NAME /etc/os-release
echo "glibc $(getconf GNU_LIBC_VERSION)"
pkg="$(realpath "$pkg")"
case "$pkg" in
  *.deb)
    kind=deb
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -q >/dev/null
    install() { apt-get install -y -q "$pkg"; }
    installed() { dpkg -s helios >/dev/null 2>&1; }
    files() { dpkg -L helios; }
    ;;
  *.rpm)
    kind=rpm
    install() { dnf install -y -q "$pkg"; }
    installed() { rpm -q helios >/dev/null 2>&1; }
    files() { rpm -ql helios; }
    ;;
  *) fail "not a .deb or an .rpm: $pkg" ;;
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
  ! installed || fail "helios is installed"
  [ ! -e /opt/helios ] || fail "/opt/helios was left behind"
  echo "package refused as expected ($kind): glibc below the floor"
  exit 0
fi
[ -n "$picture" ] || fail "no picture given"

echo "== install"
install
files >/tmp/helios-files.txt
echo "$(wc -l </tmp/helios-files.txt) paths installed"

echo "== layout"
for f in /opt/helios/bin/helios /opt/helios/bin/helios-gui /opt/helios/bin/helios-node \
  /opt/helios/bin/helios-mcp /opt/helios/COPYING /opt/helios/THIRD-PARTY-LICENSES.txt \
  "/usr/share/applications/$id.desktop" "/usr/share/metainfo/$id.metainfo.xml" \
  "/usr/share/icons/hicolor/scalable/apps/$id.svg" \
  "/usr/share/icons/hicolor/256x256/apps/$id.png"; do
  [ -e "$f" ] || fail "$f is missing"
done
for p in helios helios-gui; do
  [ "$(readlink "/usr/bin/$p")" = "/opt/helios/bin/$p" ] || fail "/usr/bin/$p is not a link to /opt/helios/bin/$p"
done
exec_line="$(sed -n 's/^Exec=//p' "/usr/share/applications/$id.desktop")"
command -v "${exec_line%% *}" >/dev/null || fail "the desktop entry's program ${exec_line%% *} is not on the PATH"

echo "== libraries loaded at run time"
# Read once into a file: `ldconfig -p | grep -q` fails under pipefail when
# grep stops reading early.
ldconfig -p >/tmp/helios-ldconfig.txt
missing=""
for so in $loaded; do
  if grep -q "^[[:space:]]$so " /tmp/helios-ldconfig.txt; then
    echo "$so: $(grep -m1 "^[[:space:]]$so " /tmp/helios-ldconfig.txt | sed 's/.*=> //')"
  else
    missing="$missing $so"
  fi
done
[ -z "$missing" ] || fail "not installed by the package's dependencies:$missing"

echo "== the programs, from the PATH"
helios --version | tee /tmp/helios-version.txt
grep -q '^helios [0-9]' /tmp/helios-version.txt || fail "helios --version"
helios-gui --version | tee /tmp/helios-gui-version.txt
grep -q '^helios-gui [0-9]' /tmp/helios-gui-version.txt || fail "helios-gui --version"

echo "== the tarball's smoke test on /opt/helios"
bash "$here/smoke.sh" /opt/helios "$picture"

echo "== remove"
if [ "$kind" = deb ]; then
  apt-get purge -y -q helios
else
  dnf remove -y -q helios
fi
! installed || fail "helios is still installed"
left=""
while IFS= read -r f; do
  # Shared folders (/usr/bin, /usr/share/...) stay; anything else goes.
  if [ -L "$f" ] || { [ -e "$f" ] && [ ! -d "$f" ]; }; then left="$left $f"; fi
done </tmp/helios-files.txt
[ ! -e /opt/helios ] || left="$left /opt/helios"
[ -z "$left" ] || fail "left behind:$left"
echo "nothing left behind"
echo "package smoke test passed ($kind)"
