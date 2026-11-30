#!/usr/bin/env bash
# The desktop's .deb and .rpm smoke-tested in clean containers, on a
# machine with docker (or podman) and network: the release workflow's
# smoke-linux job, after packaging/linux/packages.sh built them from the
# tarball. The same runs as the node's (packaging/node/smoke-containers.sh).
#
#   packaging/linux/smoke-containers.sh VERSION PKG_DIR LOG_DIR
#
# PKG_DIR holds the .deb and the .rpm of VERSION. Runs smoke-package.sh:
# the .deb on Debian 13, Ubuntu 22.04 and Ubuntu 24.04, the .rpm on Fedora
# 44 and Rocky Linux 10, and the .rpm on Rocky Linux 9, which must refuse
# it (glibc 2.34, below the floor). Each run's log in LOG_DIR; every run is
# tried, the script fails if any did.
set -euo pipefail

version="$1"
pkgs="$(cd "$2" && pwd)"
mkdir -p "$3"
out="$(cd "$3" && pwd)"
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
engine="${CONTAINER:-$(command -v docker || command -v podman)}"

deb="helios_${version}_amd64.deb"
rpm="helios-${version}-1.x86_64.rpm"
picture="/src/crates/helios-plugin/tests/fixtures/rated-photos/a.jpg"
run() {
  local name="$1" image="$2"
  shift 2
  echo "== $name ($image)"
  if "$engine" run --rm -v "$root:/src:ro,z" -v "$pkgs:/pkg:ro,z" "$image" \
    bash /src/packaging/linux/smoke-package.sh "$@" >"$out/$name.log" 2>&1; then
    tail -n1 "$out/$name.log"
  else
    cat "$out/$name.log"
    echo "FAILED: $name"
    return 1
  fi
}
status=0
run debian-13 docker.io/library/debian:13 "/pkg/$deb" "$picture" || status=1
run ubuntu-22.04 docker.io/library/ubuntu:22.04 "/pkg/$deb" "$picture" || status=1
run ubuntu-24.04 docker.io/library/ubuntu:24.04 "/pkg/$deb" "$picture" || status=1
run fedora-44 registry.fedoraproject.org/fedora:44 "/pkg/$rpm" "$picture" || status=1
run rocky-10 docker.io/rockylinux/rockylinux:10 "/pkg/$rpm" "$picture" || status=1
run rocky-9-refused docker.io/rockylinux/rockylinux:9 --refused "/pkg/$rpm" || status=1
exit "$status"
