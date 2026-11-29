#!/usr/bin/env bash
# The helios-node packages smoke-tested in clean containers, on a machine
# with docker (or podman) and network: the release workflow's smoke-linux
# job, after packaging/node/release.sh built them on Ubuntu 22.04.
#
#   packaging/node/smoke-containers.sh VERSION PKG_DIR LOG_DIR
#
# PKG_DIR holds the .rpm and the .deb of VERSION. Runs smoke-package.sh:
# the .rpm on Fedora 42 and Rocky Linux 10, the .deb on Debian 12, and the
# .rpm on Rocky Linux 9, which must refuse it (glibc 2.34, below the
# floor); on each .rpm run it first checks the package requires
# `glibc >= 2.35` and `libc.so.6(GLIBC_2.35)(64bit)`. Each run's log in
# LOG_DIR.
set -euo pipefail

version="$1"
pkgs="$(cd "$2" && pwd)"
mkdir -p "$3"
out="$(cd "$3" && pwd)"
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
engine="${CONTAINER:-$(command -v docker || command -v podman)}"

rpm="helios-node-${version}-1.x86_64.rpm"
deb="helios-node_${version}_amd64.deb"
pictures="/src/crates/helios-plugin/tests/fixtures/rated-photos"
run() {
  local name="$1" image="$2"
  shift 2
  echo "== $name ($image)"
  if "$engine" run --rm -v "$root:/src:ro,z" -v "$pkgs:/pkg:ro,z" "$image" \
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
