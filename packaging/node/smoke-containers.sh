#!/usr/bin/env bash
# The helios-node packages built and smoke-tested in clean containers, on
# a machine with podman (or docker) and network:
#
#   packaging/node/smoke-containers.sh VERSION BIN_DIR OUT_DIR
#
# BIN_DIR holds helios-node and helios (the bench box's `package-node`
# job's outputs `node` and `cli`). Builds the .rpm and .deb
# (packages.sh, with nfpm downloaded and checked here), then runs
# smoke-package.sh: the .rpm on Fedora 42 and Rocky Linux 10, the .deb on
# Debian 12, and the .rpm on Rocky Linux 9, which must refuse it (glibc
# 2.34, below the floor). Each run's log in OUT_DIR.
set -euo pipefail

version="$1"
bin="$(cd "$2" && pwd)"
mkdir -p "$3"
out="$(cd "$3" && pwd)"
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
engine="${CONTAINER:-$(command -v podman || command -v docker)}"
# nfpm, pinned by version and SHA-256 (as the desktop's packages are).
nfpm_version=2.48.0
nfpm_sha256=6d7f9a28b2f397934403950fcbba83f598b08d02edbe79a0815b3b4897341750

tools="$out/tools"
mkdir -p "$tools"
if [ ! -x "$tools/nfpm" ]; then
  archive="nfpm_${nfpm_version}_Linux_x86_64.tar.gz"
  curl -fsSL --retry 3 -o "$tools/$archive" \
    "https://github.com/goreleaser/nfpm/releases/download/v$nfpm_version/$archive"
  echo "$nfpm_sha256  $tools/$archive" | sha256sum -c -
  tar -C "$tools" -xzf "$tools/$archive" nfpm
fi
NFPM="$tools/nfpm" "$here/packages.sh" "$version" "$bin" "$out"

rpm="helios-node-${version}-1.x86_64.rpm"
deb="helios-node_${version}_amd64.deb"
pictures="/src/crates/helios-plugin/tests/fixtures/rated-photos"
run() {
  local name="$1" image="$2"
  shift 2
  echo "== $name ($image)"
  if "$engine" run --rm -v "$root:/src:ro,z" -v "$out:/pkg:ro,z" "$image" \
    bash /src/packaging/node/smoke-package.sh "$@" >"$out/$name.log" 2>&1; then
    tail -n1 "$out/$name.log"
  else
    cat "$out/$name.log"
    echo "FAILED: $name"
    return 1
  fi
}
status=0
run fedora-42 registry.fedoraproject.org/fedora:42 \
  "/pkg/$rpm" "$pictures/a.jpg" "$pictures/b.jpg" "$pictures/c.jpg" || status=1
run rocky-10 docker.io/rockylinux/rockylinux:10 \
  "/pkg/$rpm" "$pictures/a.jpg" "$pictures/b.jpg" "$pictures/c.jpg" || status=1
run debian-12 docker.io/library/debian:12 \
  "/pkg/$deb" "$pictures/a.jpg" "$pictures/b.jpg" "$pictures/c.jpg" || status=1
run rocky-9-refused docker.io/rockylinux/rockylinux:9 --refused "/pkg/$rpm" || status=1
exit "$status"
