#!/usr/bin/env bash
# shellcheck disable=SC2016,SC2034,SC2329  # expect evaluates its quoted conditions: the variables and helpers they use look unused
# Checks the helios-node package's own files against each other and
# against the node that reads them, without building a package (the bench
# box's `node-files` job; the packages themselves are built and installed
# by the release workflow on its glibc 2.35 runner, packaging/node/release.sh
# and packaging/linux/smoke-containers.sh):
#
#   packaging/node/check-files.sh HELIOS_NODE
#
# HELIOS_NODE is a helios-node program of the same commit (a debug build
# is enough). Checks:
# - the unit runs /usr/bin/helios-node on /etc/helios/node.toml as the
#   user sysusers.d creates, may write the example's library root, and is
#   accepted by `systemd-analyze verify` where systemd is installed;
# - nfpm.yaml installs the unit, the sysusers file and the example config
#   where the unit and the smoke test expect them, and requires glibc and
#   its soname at the floor packages.sh declares;
# - the example config, its library root moved to a scratch folder, passes
#   `helios-node --print-config`; with every commented example key turned
#   on (paths moved to scratch folders) it passes too, and its
#   `listen = "tls://…"` line is read as the node's TLS port;
# - the post-install restarts a running node on an upgrade only
#   (packaging/node/test-scriptlets.sh).
set -euo pipefail

node="$(realpath "$1")"
here="$(cd "$(dirname "$0")" && pwd)"
unit="$here/helios-node.service"
sysusers="$here/helios-node.sysusers"
nfpm="$here/nfpm.yaml"
example="$here/node.toml"
failed=0
fail() {
  echo "FAIL: $*"
  failed=1
}
ok() { echo "ok: $*"; }

echo "== the unit"
key() { sed -n "s/^$1=//p" "$unit"; }
user="$(awk '$1 == "u" { print $2 }' "$sysusers")"
home="$(awk '$1 == "u" { print $NF == "/usr/sbin/nologin" ? $(NF-1) : $NF }' "$sysusers")"
# expect CONDITION OK FAILED: says OK when CONDITION (a command) passes.
expect() {
  if eval "$1"; then ok "$2"; else fail "$3"; fi
}
expect '[ "$(key ExecStart)" = "/usr/bin/helios-node --config /etc/helios/node.toml" ]' \
  "ExecStart" "ExecStart is '$(key ExecStart)'"
expect '[ -n "$user" ] && [ "$(key User)" = "$user" ] && [ "$(key Group)" = "$user" ]' \
  "User and Group are sysusers' $user" \
  "User/Group '$(key User)'/'$(key Group)', sysusers creates '$user'"
expect '[ "/var/lib/$(key StateDirectory)" = "$home" ]' \
  "StateDirectory is the $user user's home $home" \
  "StateDirectory '$(key StateDirectory)', the user's home '$home'"
# The example ships its library root commented out (the root is always
# chosen): the path it suggests must still be writable by the unit.
root="$(sed -n 's/^# library_root = "\(.*\)"$/\1/p' "$example")"
expect '[ -n "$root" ] && ! grep -q "^library_root" "$example"' \
  "the example's library_root is commented out" "the example sets library_root, or suggests none"
expect "grep -q '^EnvironmentFile=-/etc/helios/node.env\$' \"\$unit\"" \
  "the unit reads the optional /etc/helios/node.env" "no EnvironmentFile=-/etc/helios/node.env"
writable=no
for p in $(key ReadWritePaths); do
  case "$root/" in "$p"/*) writable=yes ;; esac
done
expect '[ "$writable" = yes ]' "the example's library root $root is in ReadWritePaths" \
  "the example's library root $root is not under ReadWritePaths '$(key ReadWritePaths)'"
expect "grep -q '^WantedBy=multi-user.target\$' \"\$unit\"" "WantedBy" "no WantedBy=multi-user.target"
if command -v systemd-analyze >/dev/null; then
  # verify resolves ExecStart: a scratch copy runs this build's program.
  scratch="$(mktemp -d)"
  sed "s|^ExecStart=/usr/bin/helios-node |ExecStart=$node |" "$unit" >"$scratch/helios-node.service"
  if systemd-analyze verify "$scratch/helios-node.service" 2>"$scratch/verify.log" &&
    ! grep -v -e "^$" -e 'Failed to resolve user' "$scratch/verify.log" | grep -q .; then
    ok "systemd-analyze verify"
  else
    cat "$scratch/verify.log"
    fail "systemd-analyze verify"
  fi
  rm -rf "$scratch"
else
  echo "skip: systemd-analyze verify (no systemd here)"
fi

echo "== nfpm.yaml"
installs() {
  expect "grep -A1 -F 'src: \"@HERE@/$1\"' \"\$nfpm\" | grep -qF 'dst: $2'" \
    "$1 installed as $2" "$1 is not installed as $2"
}
installs helios-node.service /usr/lib/systemd/system/helios-node.service
installs helios-node.sysusers /usr/lib/sysusers.d/helios-node.conf
installs node.toml /etc/helios/node.toml
expect "grep -A1 -F 'src: \"@WORK@/helios-node-setup.sh\"' \"\$nfpm\" | grep -qF 'dst: /usr/bin/helios-node-setup'" \
  "helios-node-setup.sh, stamped, installed as /usr/bin/helios-node-setup" \
  "helios-node-setup.sh is not installed as /usr/bin/helios-node-setup"
expect "grep -qF 'readonly SETUP_VERSION=\"@VERSION@\"' \"\$here/helios-node-setup.sh\"" \
  "the setup carries a version stamp" "the setup has no SETUP_VERSION stamp"
floor="$(sed -n 's/^floor=//p' "$here/packages.sh")"
expect '[ "$floor" = 2.35 ]' "packages.sh's glibc floor is 2.35" "packages.sh's floor is '$floor'"
requires() { grep -qF -- "- \"$1\"" "$nfpm"; }
expect 'requires "glibc >= @GLIBC@"' "the .rpm requires glibc >= the floor" \
  "the .rpm does not require the glibc package at the floor"
expect 'requires "libc.so.6(GLIBC_@GLIBC@)(64bit)"' "the .rpm requires the soname at the floor" \
  "the .rpm does not require libc.so.6(GLIBC_floor)(64bit)"
expect 'requires "libc6 (>= @GLIBC@)"' "the .deb requires libc6 >= the floor" \
  "the .deb does not require libc6 at the floor"

echo "== the example config"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/lib"
sed "s|/var/lib/helios|$work/lib|g" "$example" >"$work/plain.toml"
if "$node" --config "$work/plain.toml" --print-config >"$work/plain.txt" 2>&1 &&
  grep -q "^library_root = (none)  (default)$" "$work/plain.txt"; then
  ok "as shipped: --print-config, no library root"
else
  cat "$work/plain.txt"
  fail "as shipped: --print-config"
fi
# As shipped, the node refuses to start and says how to set the root.
if HELIOS_LIBRARY_ROOT='' timeout 20 "$node" --config "$work/plain.toml" >"$work/refused.txt" 2>&1; then
  fail "as shipped: the node started with no library root"
elif grep -q "no library root" "$work/refused.txt" &&
  grep -q "choosing-the-library-root" "$work/refused.txt"; then
  ok "as shipped: the node refuses to start, with the three ways"
else
  cat "$work/refused.txt"
  fail "as shipped: no clear refusal"
fi
# The root from the environment, as /etc/helios/node.env sets it.
if HELIOS_LIBRARY_ROOT="$work/lib/library" "$node" --config "$work/plain.toml" --print-config \
  >"$work/env.txt" 2>&1 && grep -q "^library_root = $work/lib/library  (env)$" "$work/env.txt"; then
  ok "HELIOS_LIBRARY_ROOT: --print-config"
else
  cat "$work/env.txt"
  fail "HELIOS_LIBRARY_ROOT: --print-config"
fi
# Every commented example key on: the lines `# key = …` and `# [table]`,
# but the tls:// listen, a second `listen` key (checked below).
mkdir -p "$work/srv/archive" "$work/srv/incoming" "$work/mnt/backup" "$work/mnt/storage" "$work/run"
sed -E -e '/^# listen = "tls:/d' -e 's/^# (\[|"|[a-z_]+ += )/\1/' \
  -e "s|/var/lib/helios|$work/lib|g" -e "s|/srv/photos|$work/srv|g" \
  -e "s|/mnt/backup|$work/mnt/backup|g" -e "s|/mnt/storage|$work/mnt/storage|g" \
  -e "s|/run/helios|$work/run|g" \
  "$example" >"$work/full.toml"
echo "keys turned on:"
diff "$work/plain.toml" "$work/full.toml" | sed -n 's/^> /  /p' | grep -v "^  #" || true
if "$node" --config "$work/full.toml" --print-config >"$work/full.txt" 2>&1; then
  ok "every example key: --print-config"
  cat "$work/full.txt"
else
  cat "$work/full.txt"
  fail "every example key: --print-config"
fi
tls="$(sed -n 's/^# \(listen = "tls:.*\)$/\1/p' "$example")"
[ -n "$tls" ] || fail "no commented tls:// listen line in the example"
sed -e "s|/var/lib/helios|$work/lib|g" -e 's/^# library_root = /library_root = /' "$example" >"$work/tls.toml"
echo "$tls" >>"$work/tls.toml"
want="tls = ${tls#listen = \"}"
want="${want%\"}  (file)"
if "$node" --config "$work/tls.toml" --print-config >"$work/tls.txt" 2>&1 &&
  grep -qxF "$want" "$work/tls.txt"; then
  ok "$tls read: $want"
else
  cat "$work/tls.txt"
  fail "$tls not read as the TLS port (want: $want)"
fi

echo "== the scriptlets"
if "$here/test-scriptlets.sh"; then
  ok "post-install: try-restart on an upgrade only"
else
  fail "post-install: the upgrade restart (test-scriptlets.sh above)"
fi

[ "$failed" = 0 ] && echo "node files: all checks passed" || echo "node files: FAILED"
exit "$failed"
