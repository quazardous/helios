#!/usr/bin/env bash
# Downloads nfpm (https://nfpm.goreleaser.com, MIT), the tool that builds
# the .deb and .rpm packages, from its GitHub release, pinned by version
# and SHA-256 as the AppImage tools are, and prints the program's path:
#
#   nfpm="$(packaging/linux/nfpm.sh DIR)"
#
# DIR receives the archive and the program. One pin for every package
# Helios makes: the desktop's (packaging/linux/packages.sh) and the node's
# (packaging/node/packages.sh). The release workflow runs it once and hands
# the path to both as $NFPM.
set -euo pipefail

nfpm_version=2.48.0
nfpm_sha256=6d7f9a28b2f397934403950fcbba83f598b08d02edbe79a0815b3b4897341750

mkdir -p "$1"
dir="$(cd "$1" && pwd)"
archive="nfpm_${nfpm_version}_Linux_x86_64.tar.gz"
curl -fsSL --retry 3 -o "$dir/$archive" \
  "https://github.com/goreleaser/nfpm/releases/download/v$nfpm_version/$archive" >&2
echo "$nfpm_sha256  $dir/$archive" | sha256sum -c - >&2
tar -C "$dir" -xzf "$dir/$archive" nfpm
echo "$dir/nfpm"
