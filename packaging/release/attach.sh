#!/usr/bin/env bash
# Attaches one bundle to a GitHub Release already published by the release
# workflow (.github/workflows/release.yml, docs/releases.md):
#
#   packaging/release/attach.sh TAG BUNDLE SUMS FILE...
#
# BUNDLE is the bundle's id (linux, packages, windows, macos, musl,
# flatpak); SUMS a checksum file from its build that lists every FILE. The
# script checks each FILE against SUMS, uploads the files, then the
# bundle's own checksum part, `SHA256SUMS-BUNDLE`, replacing any from an
# earlier attempt. It then brings the Release in line with the parts it
# carries: `SHA256SUMS` is every part's lines, and the notes' list of
# bundles still coming loses each bundle whose part is there (the whole
# list goes once it is empty).
#
# Every step replaces what an earlier attempt left, so the script can run
# any number of times. Bundles attach in parallel jobs: two of them may
# rewrite `SHA256SUMS` or the notes at the same moment, and the last
# writer may have read the Release before the other's part landed. So the
# rewrite is repeated until two looks in a row, some seconds apart, find
# nothing to change: every part is uploaded before its job's first
# rewrite, so the last job to rewrite sees all of them. GitHub's
# `concurrency` cannot serialise these jobs: it keeps one pending job per
# group and cancels the others.
#
# Each call to GitHub is tried up to 3 times, 10 then 20 seconds apart
# (ATTACH_RETRY_DELAY changes the first wait). Needs gh (GH_TOKEN), jq and
# GITHUB_REPOSITORY.
set -euo pipefail

if [ "$#" -lt 4 ]; then
  echo "usage: attach.sh TAG BUNDLE SUMS FILE..." >&2
  exit 2
fi
tag="$1"
bundle="$2"
sums="$3"
shift 3
repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is not set}"
settle="${ATTACH_SETTLE_SECONDS:-15}"

retry() {
  local try delay="${ATTACH_RETRY_DELAY:-10}"
  for try in 1 2 3; do
    "$@" && return 0
    [ "$try" = 3 ] && break
    echo "try $try of 3 failed: $*; again in ${delay}s" >&2
    sleep "$delay"
    delay=$((delay * 2))
  done
  echo "failed 3 times: $*" >&2
  return 1
}

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# The bundle's part: each file's line, checked against its build's sums.
part="$work/SHA256SUMS-$bundle"
: >"$part"
for file in "$@"; do
  name="$(basename "$file")"
  want="$(awk -v n="$name" '$2 == n || $2 == "*" n { print $1; exit }' "$sums")"
  have="$(sha256sum "$file" | cut -d' ' -f1)"
  if [ -z "$want" ]; then
    echo "$name is not in $sums" >&2
    exit 1
  fi
  if [ "$want" != "$have" ]; then
    echo "$name: checksum $have, $sums says $want" >&2
    exit 1
  fi
  printf '%s  %s\n' "$have" "$name" >>"$part"
done
cat "$part"

echo "== upload $bundle"
retry gh release upload "$tag" --repo "$repo" --clobber "$@"
# The part last: it says the bundle is there.
retry gh release upload "$tag" --repo "$repo" --clobber "$part"

# One look at the Release: rewrites SHA256SUMS and the notes when they
# differ from what its parts call for; leaves "$work/changed" when it wrote.
sync_once() {
  local dir="$work/sync"
  rm -rf "$dir"
  mkdir -p "$dir/parts"
  retry gh release view "$tag" --repo "$repo" --json body,assets >"$dir/view.json"
  jq -r '.body' "$dir/view.json" | tr -d '\r' >"$dir/body.md"
  jq -r '.assets[].name' "$dir/view.json" >"$dir/assets.txt"
  grep '^SHA256SUMS-' "$dir/assets.txt" | sort >"$dir/parts.txt" || true

  # SHA256SUMS: every part's lines, in the parts' order.
  if [ -s "$dir/parts.txt" ]; then
    retry gh release download "$tag" --repo "$repo" -p 'SHA256SUMS-*' -D "$dir/parts" --clobber
  fi
  : >"$dir/SHA256SUMS"
  while read -r name; do
    cat "$dir/parts/$name" >>"$dir/SHA256SUMS"
  done <"$dir/parts.txt"
  : >"$dir/current"
  if grep -qx 'SHA256SUMS' "$dir/assets.txt"; then
    retry gh release download "$tag" --repo "$repo" -p SHA256SUMS -O "$dir/current" --clobber
  fi
  if [ -s "$dir/SHA256SUMS" ] && ! cmp -s "$dir/SHA256SUMS" "$dir/current"; then
    retry gh release upload "$tag" --repo "$repo" --clobber "$dir/SHA256SUMS"
    touch "$work/changed"
  fi

  # The notes: each bundle line whose part is there goes; then the list,
  # between its markers, once no bundle line is left.
  sed 's/^SHA256SUMS-//' "$dir/parts.txt" >"$dir/present.txt"
  awk -v present="$dir/present.txt" '
    BEGIN { while ((getline id < present) > 0) here[id] = 1 }
    match($0, /<!-- bundle:[a-z0-9-]+ -->/) {
      id = substr($0, RSTART + 12, RLENGTH - 16)
      if (id in here) next
    }
    { print }
  ' "$dir/body.md" >"$dir/body-1.md"
  if ! grep -q '<!-- bundle:' "$dir/body-1.md"; then
    awk '/^<!-- coming -->$/ { skip = 1; next }
      /^<!-- \/coming -->$/ { skip = 0; next }
      !skip { print }' "$dir/body-1.md" |
      sed -e :a -e '/^\n*$/{$d;N;ba' -e '}' >"$dir/body-2.md"
  else
    cp "$dir/body-1.md" "$dir/body-2.md"
  fi
  if [ "$(cat "$dir/body.md")" != "$(cat "$dir/body-2.md")" ]; then
    retry gh release edit "$tag" --repo "$repo" --notes-file "$dir/body-2.md" >/dev/null
    touch "$work/changed"
  fi
}

echo "== SHA256SUMS and notes"
quiet=0
for _ in 1 2 3 4 5 6 7 8; do
  rm -f "$work/changed"
  sync_once
  if [ -e "$work/changed" ]; then
    quiet=0
  else
    quiet=$((quiet + 1))
  fi
  [ "$quiet" -ge 2 ] && break
  sleep "$((settle + RANDOM % 5))"
done
if [ "$quiet" -lt 2 ]; then
  echo "the Release's SHA256SUMS and notes did not settle: rerun this job" >&2
  exit 1
fi
echo "$bundle attached to $tag"
