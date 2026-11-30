#!/usr/bin/env bash
# Smoke test of the static (musl) headless node, where a glibc build of
# Helios cannot run: in an Alpine container (musl, no glibc) and in an old
# glibc one (Debian 10, glibc 2.28, older than the 2.35 the glibc builds
# need), as on an appliance NAS.
#
#   packaging/node/smoke-musl.sh BIN_DIR|TARBALL PICTURE...
#
# BIN_DIR holds `helios-node` and `helios` built for the host's
# ARCH-unknown-linux-musl (a release tarball works too). Each container
# runs: both programs' `--version`, `helios-node --print-config` on a
# library root, `helios import` of the pictures into a new library
# (which starts the node from the same folder), then the node served on
# its socket answering the image's health check. The images
# are set by SMOKE_IMAGES (default "alpine:3.22 debian:10"); the container
# tool by SMOKE_ENGINE (docker, else podman); SMOKE_PLATFORM runs another
# architecture's images (linux/arm64, through QEMU's binfmt).
set -euo pipefail

src="$1"
shift
[ "$#" -ge 1 ] || {
  echo "usage: $0 BIN_DIR|TARBALL PICTURE..." >&2
  exit 2
}
images="${SMOKE_IMAGES:-alpine:3.22 debian:10}"
engine="${SMOKE_ENGINE:-$(command -v docker || command -v podman)}"
[ -n "$engine" ] || {
  echo "no docker or podman" >&2
  exit 2
}

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin" "$work/photos"
if [ -d "$src" ]; then
  cp "$src/helios-node" "$src/helios" "$work/bin/"
else
  tar -C "$work" -xzf "$src"
  cp "$work"/helios-node-*/bin/helios-node "$work"/helios-node-*/bin/helios "$work/bin/"
fi
for p in "$@"; do cp "$p" "$work/photos/"; done
count="$#"

echo "== the binaries"
for p in "$work"/bin/*; do
  file "$p"
  if file "$p" | grep -q 'dynamically linked'; then
    echo "$(basename "$p") is dynamically linked: not the static build" >&2
    exit 1
  fi
done

# What runs inside each container: POSIX sh, as Alpine has no bash.
cat >"$work/inside.sh" <<'EOF'
set -eu
bin=/smoke/bin
lib="$(mktemp -d)/library"
echo "-- libc: $(ldd --version 2>&1 | head -n1 || true)"
"$bin/helios-node" --version
"$bin/helios-node" --version | grep -q '^helios-node [0-9]'
"$bin/helios" --version | grep -q '^helios [0-9]'
"$bin/helios-node" --print-config --library-root "$lib" | tee /tmp/config.txt
grep -q "$lib" /tmp/config.txt
mkdir -p "$lib"
"$bin/helios" import --vault "$lib/library.helios" /smoke/photos | tee /tmp/import.txt
grep -q '"report"' /tmp/import.txt
# Each picture is imported: the report counts them.
grep -Eq "\"added\": *$COUNT([^0-9]|\$)" /tmp/import.txt || {
  echo "expected $COUNT pictures added to the library" >&2
  exit 1
}
# A node served on its socket (a library of its own: the import's node
# still holds the first one) answers the container's health check.
served="$(mktemp -d)/library"
"$bin/helios-node" --library-root "$served" --listen "$served.sock" >/tmp/node.log 2>&1 &
node=$!
i=0
until [ -S "$served.sock" ] || [ "$i" -ge 60 ]; do
  sleep 1
  i=$((i + 1))
done
HELIOS_SOCKET="$served.sock" "$bin/helios" inspect state | tee /tmp/state.txt
kill "$node"
wait "$node" || true
grep -q '^{' /tmp/state.txt || {
  cat /tmp/node.log >&2
  exit 1
}
echo "-- ok"
EOF

for image in $images; do
  echo "== $image"
  "$engine" run --rm --network none ${SMOKE_PLATFORM:+--platform "$SMOKE_PLATFORM"} -e COUNT="$count" -v "$work:/smoke:ro,Z" "$image" \
    sh /smoke/inside.sh
done
echo "smoke test passed"
