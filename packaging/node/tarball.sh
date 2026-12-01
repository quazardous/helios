#!/usr/bin/env bash
# Packages the static (musl) headless node of a release, as the release
# workflow does (.github/workflows/release.yml, job `node-musl`):
#
#   packaging/node/tarball.sh VERSION ARCH BUILD_DIR OUT_DIR
#
# ARCH is x86_64 or aarch64; BUILD_DIR holds `helios-node` and `helios`
# built for ARCH-unknown-linux-musl. OUT_DIR receives
# helios-node-VERSION-linux-ARCH-musl.tar.gz: bin/helios-node, bin/helios,
# COPYING (the GPLv3), THIRD-PARTY-LICENSES.txt (from `cargo deny list`,
# which must be installed) and README.md. The binaries link no library at
# all, so the folder runs on any Linux of that architecture, whatever its
# libc (an appliance NAS's old glibc, Alpine's musl).
set -euo pipefail

version="$1"
arch="$2"
build="$3"
out="$4"
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
programs="helios-node helios"

case "$arch" in
  x86_64 | aarch64) ;;
  *)
    echo "unknown architecture $arch (x86_64 or aarch64)" >&2
    exit 2
    ;;
esac

mkdir -p "$out"
out="$(cd "$out" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

name="helios-node-$version-linux-$arch-musl"
tree="$work/$name"
mkdir -p "$tree/bin"
for p in $programs; do
  install -m755 "$build/$p" "$tree/bin/$p"
  # The binary must be static: a dynamic one would bring back the libc
  # this package exists to avoid.
  if file "$tree/bin/$p" | grep -q 'dynamically linked'; then
    echo "$build/$p is dynamically linked" >&2
    exit 1
  fi
done
sed -e "s|@VERSION@|$version|g" "$here/helios-node-setup.sh" >"$tree/bin/helios-node-setup"
chmod 755 "$tree/bin/helios-node-setup"
cp "$root/LICENSE" "$tree/COPYING"
{
  echo "Helios $version is free software under the GNU General Public License,"
  echo "version 3 or later (COPYING). It is built with the Rust crates below,"
  echo "listed by license (from \`cargo deny list\`); each crate's own license"
  echo "text comes with its sources on crates.io."
  echo
  (cd "$root" && cargo deny --exclude xtask list --layout license --format human)
} >"$tree/THIRD-PARTY-LICENSES.txt"
cp "$root/README.md" "$tree/"
tar -C "$work" -czf "$out/$name.tar.gz" --owner=0 --group=0 "$name"
(cd "$out" && sha256sum "$name.tar.gz" | tee -a SHA256SUMS-musl)
