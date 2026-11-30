#!/bin/sh
# Prints the version-release nfpm writes into the .deb and .rpm of a
# release version, the one the packages' `helios-cli (= …)` dependency
# names:
#
#   packaging/linux/pkg-version.sh 0.95.0       # 0.95.0-1
#   packaging/linux/pkg-version.sh 0.95.0-dry   # 0.95.0~dry-1
#
# nfpm reads the version as semver and writes a pre-release after a `~`
# (which sorts before the release itself), then `-` and the release (1).
# Each packages.sh checks the .deb it built carries exactly this version.
set -eu
v="$1"
case "$v" in
  *-*) v="${v%%-*}~${v#*-}" ;;
esac
echo "$v-1"
