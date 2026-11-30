#!/usr/bin/env bash
# Builds the helios-node .rpm and .deb of a release, from the programs the
# release workflow built on Ubuntu 22.04 (glibc 2.35, the packages' floor;
# .github/workflows/release.yml, job build-linux):
#
#   packaging/node/release.sh VERSION BUILD_DIR OUT_DIR
#
# BUILD_DIR holds helios-node and helios (`cargo build --release`). Copies
# them stripped, refuses them if either links a GPU or display library,
# takes nfpm from $NFPM or downloads it (packaging/linux/nfpm.sh, pinned by
# version and SHA-256, the desktop packages' pin) and runs packages.sh, which refuses programs that need a glibc
# above the floor. OUT_DIR receives helios-node_VERSION_amd64.deb,
# helios-node-VERSION-1.x86_64.rpm and SHA256SUMS-node.
# packaging/linux/smoke-containers.sh then installs them in clean containers.
set -euo pipefail

version="$1"
build="$(cd "$2" && pwd)"
mkdir -p "$3"
out="$(cd "$3" && pwd)"
here="$(cd "$(dirname "$0")" && pwd)"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin"
for p in helios-node helios; do
  cp "$build/$p" "$work/bin/$p"
  strip "$work/bin/$p"
  if ldd "$work/bin/$p" | grep -Ei 'vulkan|libGL|libEGL|wayland|libX'; then
    echo "$p links a GPU or display library: a NAS has none"
    exit 1
  fi
done

nfpm="${NFPM:-$("$here/../linux/nfpm.sh" "$work/nfpm")}"

NFPM="$nfpm" "$here/packages.sh" "$version" "$work/bin" "$out"
