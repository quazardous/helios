#!/usr/bin/env bash
# Builds the .deb and .rpm packages of a Linux release from its tarball, as
# the release workflow does (.github/workflows/release.yml, build-linux):
#
#   packaging/linux/packages.sh VERSION TARBALL OUT_DIR
#
# TARBALL is helios-VERSION-linux-x86_64.tar.gz (packaging/linux/release.sh);
# its folder is what the packages install in /opt/helios (nfpm.yaml); they
# depend on the helios-cli package of the same version (packaging/cli). OUT_DIR
# receives helios_VERSION_amd64.deb, helios-VERSION-1.x86_64.rpm and
# SHA256SUMS-packages. nfpm is $NFPM, else downloaded (nfpm.sh).
# packaging/linux/smoke-containers.sh then installs them in clean containers.
set -euo pipefail

version="$1"
tarball="$2"
out="$3"
here="$(cd "$(dirname "$0")" && pwd)"
# The packages' glibc floor (nfpm.yaml), the node's too: the release
# runner's (Ubuntu 22.04); RHEL 9's 2.34 refused.
floor=2.35

mkdir -p "$out"
out="$(cd "$out" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

tar -C "$work" -xzf "$tarball"
tree="$(echo "$work"/helios-*-linux-x86_64)"
[ -x "$tree/bin/helios" ] || {
  echo "no bin/helios in $tarball"
  exit 1
}

# The newest GLIBC_x.y symbol version any program uses must not pass the
# floor the packages declare (packaging/node/glibc-floor.sh).
used="$(sh "$here/../node/glibc-floor.sh" "$tree"/bin/*)"
[ -n "$used" ] || {
  echo "no glibc symbol version found in $tree/bin"
  exit 1
}
echo "glibc: the programs need $used, the packages declare $floor"
[ "$(printf '%s\n%s\n' "$used" "$floor" | sort -V | tail -n1)" = "$floor" ] || {
  echo "the programs need glibc $used, above the floor $floor: build them on an older system"
  exit 1
}
nfpm="${NFPM:-$("$here/nfpm.sh" "$work/nfpm")}"

# The format markers (/opt/helios/PACKAGE, nfpm.yaml), one per packager.
printf 'deb\n' >"$work/PACKAGE-deb"
printf 'rpm\n' >"$work/PACKAGE-rpm"
sed -e "s|@VERSION@|$version|g" -e "s|@TREE@|$tree|g" -e "s|@GLIBC@|$floor|g" -e "s|@WORK@|$work|g" \
  -e "s|@PKGVERSION@|$(sh "$here/pkg-version.sh" "$version")|g" \
  "$here/nfpm.yaml" >"$work/nfpm.yaml"

deb="helios_${version}_amd64.deb"
rpm="helios-${version}-1.x86_64.rpm"
"$nfpm" package --config "$work/nfpm.yaml" --packager deb --target "$out/$deb"
"$nfpm" package --config "$work/nfpm.yaml" --packager rpm --target "$out/$rpm"

(cd "$out" && sha256sum "$deb" "$rpm" >SHA256SUMS-packages && cat SHA256SUMS-packages)
