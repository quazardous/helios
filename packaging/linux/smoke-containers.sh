#!/usr/bin/env bash
# Helios's Linux packages smoke-tested in clean containers, on a machine
# with docker (or podman) and network: the release workflow's smoke-linux
# job, after packaging/cli/packages.sh, packaging/linux/packages.sh and
# packaging/node/release.sh built them on Ubuntu 22.04.
#
#   packaging/linux/smoke-containers.sh VERSION PKG_DIR LOG_DIR
#
# PKG_DIR holds the .deb and .rpm of helios-cli, helios (the desktop) and
# helios-node at VERSION. Each run is packaging/linux/smoke-install.sh in a
# fresh container, all of them side by side:
#   - the three together: Fedora 44 (.rpm), Debian 13 (.deb);
#   - the desktop alone, pulling in helios-cli: Ubuntu 22.04 and 24.04
#     (.deb), Rocky Linux 10 (.rpm);
#   - the node alone, pulling in helios-cli: Debian 12 (.deb), Fedora 42
#     and Rocky Linux 10 (.rpm);
#   - helios-node 0.94.0 (UPGRADE_FROM), whose package shipped
#     /usr/bin/helios, upgraded to VERSION: Debian 12, Fedora 42; its
#     packages are downloaded from that release;
#   - Rocky Linux 9 (glibc 2.34, below the floor) refusing all three.
# Each run's log in LOG_DIR; the script fails if any run did.
set -euo pipefail

version="$1"
pkgs="$(cd "$2" && pwd)"
mkdir -p "$3"
out="$(cd "$3" && pwd)"
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
engine="${CONTAINER:-$(command -v docker || command -v podman)}"
from="${UPGRADE_FROM:-0.94.0}"

old="$out/old"
mkdir -p "$old"
for f in "helios-node_${from}_amd64.deb" "helios-node-${from}-1.x86_64.rpm"; do
  curl -fsSL --retry 3 -o "$old/$f" \
    "https://github.com/quazardous/helios/releases/download/v$from/$f"
done

fixtures=/src/crates/helios-plugin/tests/fixtures/rated-photos
pictures=(-- "$fixtures/a.jpg" "$fixtures/b.jpg" "$fixtures/c.jpg")
names=()
pids=()
run() {
  local name="$1" image="$2"
  shift 2
  "$engine" run --rm -v "$root:/src:ro,z" -v "$pkgs:/pkg:ro,z" -v "$old:/old:ro,z" "$image" \
    bash /src/packaging/linux/smoke-install.sh "$@" >"$out/$name.log" 2>&1 &
  names+=("$name")
  pids+=("$!")
}
run fedora-44-all registry.fedoraproject.org/fedora:44 "$version" helios helios-node "${pictures[@]}"
run debian-13-all docker.io/library/debian:13 "$version" helios helios-node "${pictures[@]}"
run ubuntu-22.04-desktop docker.io/library/ubuntu:22.04 "$version" helios "${pictures[@]}"
run ubuntu-24.04-desktop docker.io/library/ubuntu:24.04 "$version" helios "${pictures[@]}"
run rocky-10-desktop docker.io/rockylinux/rockylinux:10 "$version" helios "${pictures[@]}"
run debian-12-node docker.io/library/debian:12 "$version" helios-node "${pictures[@]}"
run fedora-42-node registry.fedoraproject.org/fedora:42 "$version" helios-node "${pictures[@]}"
run rocky-10-node docker.io/rockylinux/rockylinux:10 "$version" helios-node "${pictures[@]}"
run debian-12-upgrade docker.io/library/debian:12 --upgrade-from "$from" "$version" helios-node "${pictures[@]}"
run fedora-42-upgrade registry.fedoraproject.org/fedora:42 --upgrade-from "$from" "$version" helios-node "${pictures[@]}"
run rocky-9-refused docker.io/rockylinux/rockylinux:9 --refused "$version" helios helios-node

status=0
for i in "${!pids[@]}"; do
  name="${names[$i]}"
  if wait "${pids[$i]}"; then
    echo "== $name: $(tail -n1 "$out/$name.log")"
  else
    echo "== $name: FAILED"
    cat "$out/$name.log"
    status=1
  fi
done
exit "$status"
