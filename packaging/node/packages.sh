#!/usr/bin/env bash
# Builds the helios-node .rpm and .deb from the two programs, built on a
# glibc 2.35 system (the release workflow's Ubuntu 22.04 runner, through
# packaging/node/release.sh, or `cargo build --release -p helios-node
# --bin helios-node --bin helios` there):
#
#   packaging/node/packages.sh VERSION BIN_DIR OUT_DIR
#
# BIN_DIR holds helios-node and helios (the command line, packaged apart as
# helios-cli by packaging/cli/packages.sh; checked here for the glibc
# floor only). OUT_DIR receives
# helios-node_VERSION_amd64.deb, helios-node-VERSION-1.x86_64.rpm and
# SHA256SUMS-node. nfpm must be on the PATH (or named by $NFPM).
set -euo pipefail

version="$1"
bin="$(cd "$2" && pwd)"
out="$3"
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
nfpm="${NFPM:-nfpm}"
# The packages' glibc floor (nfpm.yaml): RHEL 9's 2.34 refused.
floor=2.35

for p in helios-node helios; do
  [ -x "$bin/$p" ] || {
    echo "no $p in $bin"
    exit 1
  }
done
used="$(sh "$here/glibc-floor.sh" "$bin/helios-node" "$bin/helios")"
echo "glibc: the programs need $used, the packages declare $floor"
[ "$(printf '%s\n%s\n' "$used" "$floor" | sort -V | tail -n1)" = "$floor" ] || {
  echo "the programs need glibc $used, above the floor $floor: build them on an older system"
  exit 1
}

# The helios-cli package's version-release, which helios-node requires.
pkgversion="$(sh "$root/packaging/linux/pkg-version.sh" "$version")"

mkdir -p "$out"
out="$(cd "$out" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
# The setup helper, stamped with this release (its --version).
sed -e "s|@VERSION@|$version|g" "$here/helios-node-setup.sh" >"$work/helios-node-setup.sh"
chmod 755 "$work/helios-node-setup.sh"
# The format markers (/usr/lib/helios-node/PACKAGE, nfpm.yaml), one per
# packager.
printf 'deb\n' >"$work/PACKAGE-deb"
printf 'rpm\n' >"$work/PACKAGE-rpm"
sed -e "s|@VERSION@|$version|g" -e "s|@WORK@|$work|g" -e "s|@BIN@|$bin|g" -e "s|@HERE@|$here|g" -e "s|@ROOT@|$root|g" \
  -e "s|@GLIBC@|$floor|g" -e "s|@PKGVERSION@|$pkgversion|g" "$here/nfpm.yaml" >"$work/nfpm.yaml"

deb="helios-node_${version}_amd64.deb"
rpm="helios-node-${version}-1.x86_64.rpm"
"$nfpm" package --config "$work/nfpm.yaml" --packager deb --target "$out/$deb"
"$nfpm" package --config "$work/nfpm.yaml" --packager rpm --target "$out/$rpm"
(cd "$out" && sha256sum "$deb" "$rpm" >SHA256SUMS-node && cat SHA256SUMS-node)
