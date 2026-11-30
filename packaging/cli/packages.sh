#!/usr/bin/env bash
# Builds the helios-cli .deb and .rpm (the command line alone,
# /usr/bin/helios) from the program the release workflow built on Ubuntu
# 22.04 (glibc 2.35, the packages' floor):
#
#   packaging/cli/packages.sh VERSION BUILD_DIR OUT_DIR
#
# BUILD_DIR holds helios (`cargo build --release`). Copies it stripped,
# refuses it if it needs a glibc above the floor
# (packaging/node/glibc-floor.sh), and builds the packages with nfpm
# ($NFPM, else downloaded by packaging/linux/nfpm.sh). OUT_DIR receives
# helios-cli_VERSION_amd64.deb, helios-cli-VERSION-1.x86_64.rpm and
# SHA256SUMS-cli. packaging/linux/smoke-containers.sh then installs them
# with the desktop's and the node's packages in clean containers.
set -euo pipefail

version="$1"
build="$(cd "$2" && pwd)"
mkdir -p "$3"
out="$(cd "$3" && pwd)"
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
# The packages' glibc floor (nfpm.yaml), the desktop's and the node's too.
floor=2.35

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin"
cp "$build/helios" "$work/bin/helios"
strip "$work/bin/helios"
used="$(sh "$root/packaging/node/glibc-floor.sh" "$work/bin/helios")"
echo "glibc: helios needs $used, the packages declare $floor"
[ "$(printf '%s\n%s\n' "$used" "$floor" | sort -V | tail -n1)" = "$floor" ] || {
  echo "helios needs glibc $used, above the floor $floor: build it on an older system"
  exit 1
}
nfpm="${NFPM:-$("$root/packaging/linux/nfpm.sh" "$work/nfpm")}"

sed -e "s|@VERSION@|$version|g" -e "s|@BIN@|$work/bin|g" -e "s|@ROOT@|$root|g" \
  -e "s|@GLIBC@|$floor|g" "$here/nfpm.yaml" >"$work/nfpm.yaml"

deb="helios-cli_${version}_amd64.deb"
rpm="helios-cli-${version}-1.x86_64.rpm"
"$nfpm" package --config "$work/nfpm.yaml" --packager deb --target "$out/$deb"
"$nfpm" package --config "$work/nfpm.yaml" --packager rpm --target "$out/$rpm"
# The desktop's and the node's packages depend on this exact version.
want="$(sh "$root/packaging/linux/pkg-version.sh" "$version")"
if command -v dpkg-deb >/dev/null; then
  got="$(dpkg-deb -f "$out/$deb" Version)"
  [ "$got" = "$want" ] || {
    echo "the .deb's version is $got, not $want (packaging/linux/pkg-version.sh)"
    exit 1
  }
fi
(cd "$out" && sha256sum "$deb" "$rpm" >SHA256SUMS-cli && cat SHA256SUMS-cli)
