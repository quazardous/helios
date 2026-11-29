#!/usr/bin/env bash
# The test of helios-node-setup.sh: a fake root (HELIOS_SETUP_ROOT) with its
# own passwd, group and unit, and stubs on PATH for systemctl, loginctl,
# runuser, ss and helios-node. Nothing outside a temporary folder is read
# as system state or written. Run it from anywhere: no root, no systemd.
#
#   packaging/node/test-setup.sh

set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
setup=$here/helios-node-setup.sh
work=$(mktemp -d "${TMPDIR:-/tmp}/helios-setup-test.XXXXXX")
trap 'rm -rf "$work"' EXIT

me=$(id -un)
my_uid=$(id -u)
my_gid=$(id -g)
stubs=$work/bin
calls=$work/calls
mkdir -p "$stubs"

# Stubs: each records its call; runuser denies what FAKE_DENY lists
# ("USER:PATH ...") and runs the rest as the caller; ss reports
# FAKE_BUSY_PORT as listening; helios-node refuses a config when
# FAKE_INVALID is set and knows no `enrol` (the node before enrolment).
cat >"$stubs/systemctl" <<EOF
#!/usr/bin/env bash
echo "systemctl \$*" >>"$calls"
EOF
cat >"$stubs/loginctl" <<EOF
#!/usr/bin/env bash
echo "loginctl \$*" >>"$calls"
EOF
cat >"$stubs/runuser" <<'EOF'
#!/usr/bin/env bash
[[ $1 == -u && $3 == -- ]] || { echo "runuser stub: $*" >&2; exit 64; }
user=$2
shift 3
for arg in "$@"; do
    for deny in ${FAKE_DENY:-}; do
        [[ $deny == "$user:$arg" ]] && exit 1
    done
done
exec "$@"
EOF
cat >"$stubs/ss" <<'EOF'
#!/usr/bin/env bash
if [[ -n ${FAKE_BUSY_PORT:-} && $* == *":$FAKE_BUSY_PORT"* ]]; then
    echo "LISTEN 0 128 0.0.0.0:$FAKE_BUSY_PORT 0.0.0.0:*"
fi
EOF
cat >"$stubs/helios-node" <<EOF
#!/usr/bin/env bash
echo "helios-node \$*" >>"$calls"
case \$1 in
--print-config)
    [[ -z \${FAKE_INVALID:-} ]] || { echo "helios-node: bad config"; exit 1; }
    grep -q '^library_root = ' "\$3" || { echo "helios-node: no library_root"; exit 1; }
    echo "config = \$3" ;;
*) echo "helios-node: unknown argument \\\`\$1\\\`"; exit 2 ;;
esac
EOF
chmod +x "$stubs"/*

failures=0
pass() { printf 'ok   %s\n' "$1"; }
fail() {
    printf 'FAIL %s\n' "$1"
    printf '%s\n' "$out" | sed 's/^/     | /'
    failures=$((failures + 1))
}

# fresh: a new fake root, data folders and home; the package's unit in.
fresh() {
    rm -rf "${work:?}/root" "${work:?}/data" "${work:?}/home" "$calls"
    mkdir -p "$work/root/etc" "$work/root/usr/lib/systemd/system" "$work/home" \
        "$work/data/photos" "$work/data/backup" "$work/data/srv"
    touch "$calls" "$work/root/usr/lib/systemd/system/helios-node.service"
    printf '%s:x:%s:%s::/home/%s:/bin/bash\nhelios:x:60123:60123::/var/lib/helios:/sbin/nologin\n' \
        "$me" "$my_uid" "$my_gid" "$me" >"$work/root/etc/passwd"
    printf 'staff:x:%s:\nhelios:x:60123:\n' "$my_gid" >"$work/root/etc/group"
}

photos=$work/data/photos
backup=$work/data/backup
library=$work/data/srv/library
etc=$work/root/etc
config=$etc/helios/node.toml
dropins=$etc/systemd/system/helios-node.service.d
home_config=$work/home/.config

# setup [VAR=VALUE...] -- ARGS: runs the script; sets out and status.
setup() {
    local vars=()
    while [[ $1 != -- ]]; do vars+=("$1"); shift; done
    shift
    status=0
    out=$(env PATH="$stubs:$PATH" HELIOS_SETUP_ROOT="$work/root" HELIOS_SETUP_EUID=1000 \
        HOME="$work/home" XDG_CONFIG_HOME= ${vars[@]+"${vars[@]}"} \
        "$setup" "$@" </dev/null 2>&1) || status=$?
}

common=(--library-root "$library" --scan "$photos" --support "$backup:protected:2TB")

# The checks of a case, run as commands: start NAME, then check CMD...
# for each condition (the first that fails is reported), then finish.
case_name="" case_failed=""
start() { case_name=$1 case_failed=""; }
check() {
    [[ -z $case_failed ]] || return 0
    "$@" || case_failed="$*"
}
finish() {
    if [[ -z $case_failed ]]; then
        pass "$case_name"
    else
        out="$out"$'\n'"(failed: $case_failed)"
        fail "$case_name"
    fi
}

has() { [[ $out == *"$1"* ]]; }
not() { ! "$@"; }
exit_is() { [[ $status == "$1" ]]; }
absent() { [[ ! -e $1 ]]; }
same() { [[ $1 == "$2" ]]; }
# line_in FILE LINE: FILE holds LINE as a whole line.
line_in() { grep -qxF -- "$2" "$1"; }
# called PATTERN: a stub call matches PATTERN.
called() { grep -q -- "$1" "$calls"; }

# --- Each mode's dry run --------------------------------------------------

fresh
setup -- --dry-run --mode system "${common[@]}"
start "system: dry run"
check exit_is 0
check has "mode: system"
check has "would write $config:"
check has "  | library_root = \"$library\""
check has "  | path = \"$photos\""
check has "  | quota = \"2TB\""
check has "would write $dropins/paths.conf:"
check has "  | ReadWritePaths=$library $backup"
check has "would run: systemctl daemon-reload"
check has "checked: "
check has "warning: cannot check helios's rights"
check absent "$config"
check absent "$dropins"
check not called systemctl
finish

fresh
setup -- --dry-run --mode "user:$me" "${common[@]}" --listen tls://0.0.0.0:7879
start "user:NAME: dry run"
check exit_is 0
check has "mode: user:$me"
check has "would write $dropins/user.conf:"
check has "  | User=$me"
check has "  | Group=staff"
check has "  | ReadWritePaths=$library $backup"
check has "  | listen = \"tls://0.0.0.0:7879\""
check not has "problem:"
check absent "$dropins/user.conf"
finish

fresh
setup -- --dry-run --mode user-unit "${common[@]}" --enable
start "user-unit: dry run"
check exit_is 0
check has "would write $home_config/helios/node.toml:"
check has "would write $home_config/systemd/user/helios-node.service:"
check has "  | ExecStart=$stubs/helios-node --config $home_config/helios/node.toml"
check has "would run: systemctl --user daemon-reload"
check has "would run: loginctl enable-linger $me"
check has "would run: systemctl --user enable --now helios-node.service"
check absent "$home_config"
check not called "systemctl\|loginctl"
finish

# --- The default mode -----------------------------------------------------

fresh
setup -- --dry-run "${common[@]}"
if ((my_uid >= 1000)); then want="mode: user:$me"; else want="mode: system"; fi
start "default mode: the scanned folders' owner"
check has "$want"
finish

# --- Rights, as the service's user ----------------------------------------

fresh
setup HELIOS_SETUP_EUID=0 "FAKE_DENY=helios:$photos helios:$work/data/srv" -- --mode system "${common[@]}"
start "rights fail: the fix, nothing written"
check exit_is 1
check has "problem: helios: cannot read $photos"
check has "  fix: setfacl -R -m u:helios:rX $photos"
check has "  fix: setfacl -R -d -m u:helios:rX $photos"
check has "problem: helios: cannot write $work/data/srv"
check has "  fix: install -d -o helios -g helios $library"
check has "nothing written"
check absent "$config"
check absent "$dropins"
finish

fresh
setup HELIOS_SETUP_EUID=0 -- --mode system "${common[@]}"
start "rights pass: system written"
check exit_is 0
check not has "problem:"
check test -f "$config"
check test -f "$dropins/paths.conf"
check line_in "$dropins/paths.conf" "ReadWritePaths=$library $backup"
check line_in "$calls" "systemctl daemon-reload"
check not called enable
check has "hint: start: systemctl enable --now helios-node.service"
finish

# --- A second run changes nothing -----------------------------------------

paths_before=$(cat "$dropins/paths.conf")
# The [scan] and [settings] a person added are kept.
printf '\n[settings]\n"import.automatic.paused" = true\n' >>"$config"
setup HELIOS_SETUP_EUID=0 -- --mode system "${common[@]}"
: >"$calls"
setup HELIOS_SETUP_EUID=0 --
start "re-run: current setup, nothing rewritten"
check exit_is 0
check has "current setup: mode system"
check has "unchanged: $config"
check has "unchanged: $dropins/paths.conf"
check has "files: already as planned"
check not called systemctl
check grep -q import.automatic.paused "$config"
check same "$(cat "$dropins/paths.conf")" "$paths_before"
finish

setup HELIOS_SETUP_EUID=0 -- --mode "user:$me"
start "switch to user:NAME: user.conf in, paths.conf out"
check exit_is 0
check test -f "$dropins/user.conf"
check absent "$dropins/paths.conf"
check has "remove $dropins/paths.conf"
check line_in "$dropins/user.conf" "User=$me"
check grep -q import.automatic.paused "$config"
finish

# --- The config check restores the old file -------------------------------

old=$(cat "$config")
: >"$calls"
setup HELIOS_SETUP_EUID=0 FAKE_INVALID=1 -- --listen tcp://0.0.0.0:7000
start "a config the node refuses: old file restored"
check exit_is 1
check has "restored the previous $config"
check same "$(cat "$config")" "$old"
check not called systemctl
check same "$(find "$etc/helios" -name "node.toml.setup.*")" ""
finish

# --- Without root ---------------------------------------------------------

fresh
setup -- --mode "user:$me" "${common[@]}"
start "not root: refused before writing"
check exit_is 1
check has "run setup as root"
check absent "$config"
check absent "$dropins"
check not called systemctl
finish

# --- The other checks -----------------------------------------------------

fresh
rm "$work/root/usr/lib/systemd/system/helios-node.service"
setup FAKE_BUSY_PORT=7879 -- --dry-run --mode "user:$me" --library-root "$library" \
    --scan "$photos" --support "$backup:normal:100PB" --listen tls://0.0.0.0:7879
start "unit missing, port taken, quota above free space"
check exit_is 1
check has "problem: the system unit helios-node.service is not installed"
check has "fix: or, from the tarball: --mode user-unit"
check has "warning: port 7879 is in use"
check has "warning: support $backup: quota 100PB but "
finish

fresh
setup -- --dry-run --mode system --library-root "$library" --support "$backup:shiny"
start "a bad support class: usage error"
check exit_is 2
check has "unknown class"
finish

fresh
setup -- --dry-run --mode system
start "no library root: usage error"
check exit_is 2
check has "--library-root is required"
finish

if ((failures)); then
    echo "$failures failure(s)"
    exit 1
fi
echo "all passed"
