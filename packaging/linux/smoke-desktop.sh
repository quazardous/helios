#!/usr/bin/env bash
# Checks the installed desktop package `helios` (packaging/linux/packages.sh),
# as root in a clean distribution container, once
# packaging/linux/smoke-install.sh installed it (with the helios-cli
# package it pulls in):
#
#   packaging/linux/smoke-desktop.sh PICTURE.jpg
#
# Checks the layout (/opt/helios, the /usr/bin/helios-gui link, the
# desktop entry, metainfo and icons) and that every library the window's
# program loads at run time is present; runs both programs from the PATH
# and the tarball's smoke test (packaging/linux/smoke.sh) on /opt/helios.
# smoke-install.sh then removes it and checks nothing is left behind.
set -euo pipefail

picture="$1"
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

echo "== layout"
for f in /opt/helios/bin/helios /opt/helios/bin/helios-gui /opt/helios/bin/helios-node \
  /opt/helios/bin/helios-mcp /opt/helios/COPYING /opt/helios/THIRD-PARTY-LICENSES.txt \
  "/usr/share/applications/$id.desktop" "/usr/share/metainfo/$id.metainfo.xml" \
  "/usr/share/icons/hicolor/scalable/apps/$id.svg" \
  "/usr/share/icons/hicolor/256x256/apps/$id.png"; do
  [ -e "$f" ] || fail "$f is missing"
done
# The format marker the update check reads (crates/helios-update).
format=rpm
if command -v dpkg-query >/dev/null && dpkg-query -W helios >/dev/null 2>&1; then format=deb; fi
[ "$(cat /opt/helios/PACKAGE 2>/dev/null)" = "$format" ] || fail "/opt/helios/PACKAGE does not say $format"
[ "$(readlink /usr/bin/helios-gui)" = /opt/helios/bin/helios-gui ] ||
  fail "/usr/bin/helios-gui is not a link to /opt/helios/bin/helios-gui"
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

echo "desktop checks passed"
