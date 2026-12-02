#!/usr/bin/env bash
# The test of helios-node-setup.sh: a fake root (HELIOS_SETUP_ROOT) with its
# own passwd, group and unit, and stubs on PATH for systemctl, loginctl,
# runuser, ss, helios-node, helios, firewall-cmd, ufw, ip, findmnt and
# setfacl. Nothing outside a temporary folder is read as system state or
# written. Run it from anywhere: no root, no systemd, no firewall.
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
# ("USER:PATH ...") and, for a write test only, what FAKE_DENY_WRITE
# lists, and runs the rest as the caller; ss reports FAKE_BUSY_PORT as
# listening; helios-node refuses a config when FAKE_INVALID is set.
# firewall-cmd and ufw keep their rules in $work/fw, one per line; ip
# gives a default route on eth0 at FAKE_CIDR; findmnt prints
# FAKE_MOUNT_OPTIONS.
cat >"$stubs/systemctl" <<EOF
#!/usr/bin/env bash
echo "systemctl \$*" >>"$calls"
# is-active: FAKE_STATE (active when FAKE_ACTIVE is set), else inactive.
if [[ \$* == *is-active* ]]; then
    state=\${FAKE_STATE:-}
    [[ -n \$state || -z \${FAKE_ACTIVE:-} ]] || state=active
    state=\${state:-inactive}
    [[ \$* == *--quiet* ]] || echo "\$state"
    [[ \$state == active ]] || exit 3
fi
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
    if [[ " $* " == *" -w "* ]]; then
        for deny in ${FAKE_DENY_WRITE:-}; do
            [[ $deny == "$user:$arg" ]] && exit 1
        done
    fi
done
exec "$@"
EOF
cat >"$stubs/firewall-cmd" <<EOF
#!/usr/bin/env bash
echo "firewall-cmd \$*" >>"$calls"
rules=$work/fw
touch "\$rules"
for a in "\$@"; do
    case \$a in
    --state) echo running; exit 0 ;;
    --get-zone-of-interface=*) [[ -n \${FAKE_ZONE:-} ]] || exit 2; echo "\$FAKE_ZONE"; exit 0 ;;
    --reload) echo success; exit 0 ;;
    --query-rich-rule=*) if grep -qxF "rich:\${a#*=}" "\$rules"; then echo yes; exit 0; else echo no; exit 1; fi ;;
    --query-port=*) if grep -qxF "port:\${a#*=}" "\$rules"; then echo yes; exit 0; else echo no; exit 1; fi ;;
    --add-rich-rule=*) echo "rich:\${a#*=}" >>"\$rules"; echo success; exit 0 ;;
    --add-port=*) echo "port:\${a#*=}" >>"\$rules"; echo success; exit 0 ;;
    --remove-rich-rule=*) grep -vxF "rich:\${a#*=}" "\$rules" >"\$rules.new" || true; mv "\$rules.new" "\$rules"; exit 0 ;;
    --remove-port=*) grep -vxF "port:\${a#*=}" "\$rules" >"\$rules.new" || true; mv "\$rules.new" "\$rules"; exit 0 ;;
    esac
done
EOF
cat >"$stubs/ufw" <<EOF
#!/usr/bin/env bash
echo "ufw \$*" >>"$calls"
rules=$work/fw
touch "\$rules"
case "\$*" in
"show added") echo "Added user rules (see 'ufw status' for running firewall):"; cat "\$rules" ;;
delete\ *) all="\$*"; grep -vxF "ufw \${all#delete }" "\$rules" >"\$rules.new" || true; mv "\$rules.new" "\$rules" ;;
*) echo "ufw \$*" >>"\$rules"; echo "Rules updated" ;;
esac
EOF
cat >"$stubs/ip" <<'EOF'
#!/usr/bin/env bash
cidr=${FAKE_CIDR:-192.168.1.20/24}
case "$*" in
"-o -4 route show default") echo "default via 192.168.1.1 dev eth0 proto dhcp src ${cidr%/*} metric 100" ;;
"-o -4 addr show dev eth0") echo "2: eth0    inet $cidr brd 192.168.1.255 scope global dynamic eth0\       valid_lft 86000sec" ;;
esac
EOF
cat >"$stubs/findmnt" <<'EOF'
#!/usr/bin/env bash
echo "${FAKE_MOUNT_OPTIONS:-rw,relatime,xattr,posixacl}"
EOF
cat >"$stubs/setfacl" <<EOF
#!/usr/bin/env bash
echo "setfacl \$*" >>"$calls"
EOF
cat >"$stubs/helios" <<EOF
#!/usr/bin/env bash
echo "helios \$*" >>"$calls"
# run nodes.enrolment.create --vault V --json '{"out": "F", ...}': writes F.
if [[ \$1 == run && \$2 == nodes.enrolment.create ]]; then
    f=\$(sed -n 's/.*"out": "\\([^"]*\\)".*/\\1/p' <<<"\$6")
    echo enrolment >"\$f"
fi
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
--version) echo "helios-node 9.9.9" ;;
--vault)
    [[ \$3 == enrol && \$4 == --out ]] || { echo "helios-node: unknown"; exit 2; }
    echo enrolment >"\$5" ;;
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
    rm -rf "${work:?}/root" "${work:?}/data" "${work:?}/home" "$calls" "${work:?}/fw"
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
        HOME="$work/home" XDG_CONFIG_HOME= HELIOS_CLI="$stubs/helios" HELIOS_SETUP_FIREWALL=firewalld \
        ${vars[@]+"${vars[@]}"} \
        "$setup" "$@" </dev/null 2>&1) || status=$?
}

common=(--library-root "$library" --scan "$photos" --storage "$backup:protected:2TB")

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
check has "  | storage = true"
check not has "[[supports]]"
check not has "role"
check has "storage (scanned, copies filed here): $backup class protected quota 2TB"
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

# --- An old [[supports]] entry is read as a storage folder ----------------

cat >"$config" <<END
library_root = "$library"

[[folders]]
path = "$photos"

[[supports]]
path = "$backup"
role = "backup"
class = "protected"
quota = "2TB"
END
setup HELIOS_SETUP_EUID=0 -- --mode "user:$me"
start "an old [[supports]] entry: rewritten as a storage folder, its role dropped"
check exit_is 0
check not grep -q '^\[\[supports\]\]' "$config"
check not grep -q '^role' "$config"
check grep -qx 'storage = true' "$config"
check grep -qx 'quota = "2TB"' "$config"
check line_in "$dropins/user.conf" "ReadWritePaths=$library $backup"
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
    --scan "$photos" --storage "$backup:normal:100PB" --listen tls://0.0.0.0:7879
start "unit missing, port taken, quota above free space"
check exit_is 1
check has "problem: the system unit helios-node.service is not installed"
check has "fix: or, from the tarball: --mode user-unit"
check has "warning: port 7879 is in use"
check has "warning: storage $backup: quota 100PB but "
finish

fresh
setup -- --dry-run --mode system --library-root "$library" --storage "$backup:shiny"
start "a bad storage class: usage error"
check exit_is 2
check has "unknown class"
finish

fresh
setup -- --dry-run --mode system
start "no library root: usage error"
check exit_is 2
check has "--library-root is required"
finish

fresh
setup -- --dry-run --mode system --library-root "$library" --scan "$photos" --support "$backup:protected"
start "--support, deprecated: a storage folder, with a note"
check exit_is 0
check has "--support is deprecated: write --storage $backup:protected"
check has "  | storage = true"
check has "  | class = \"protected\""
check not has "[[supports]]"
finish

fresh
setup -- --dry-run --mode system --library-root "$library" --scan "$backup" --storage "$backup:normal"
start "a folder given to --scan and --storage: one storage folder"
check exit_is 0
check has "storage (scanned, copies filed here): $backup class normal"
check not has "scan (read only): $backup"
finish

# --- Questions: --no-storage and --yes ------------------------------------

fresh
setup HELIOS_SETUP_TTY=1 -- --dry-run --mode system --library-root "$library"
start "on a terminal: setup asks what the flags leave out"
check exit_is 0
check has "photo folders to scan"
check has "storage folders, scanned and where copies are filed, DIR:CLASS"
finish

fresh
setup HELIOS_SETUP_TTY=1 -- --dry-run --mode system --library-root "$library" \
    --scan "$photos" --listen "" --no-storage
start "--no-storage: no storage folder, no question"
check exit_is 0
check not has "storage folders, scanned"
check has "storage: none"
check not has "storage = true"
finish

fresh
setup HELIOS_SETUP_TTY=1 -- --dry-run --mode system --library-root "$library" --yes
start "--yes: no question at all"
check exit_is 0
check not has "photo folders to scan"
check not has "storage folders, scanned"
check not has "listen address"
finish

fresh
setup HELIOS_SETUP_TTY=1 -- --dry-run --mode system --non-interactive
start "--non-interactive without a library root: usage error, no question"
check exit_is 2
check has "--library-root is required"
check not has "library root (the vault"
finish

fresh
setup -- --dry-run --mode system --library-root "$library" --no-storage --storage "$backup:normal"
start "--no-storage with --storage: usage error"
check exit_is 2
finish

# --- The firewall ---------------------------------------------------------

rich='rule family="ipv4" source address="192.168.1.0/24" port port="7879" protocol="tcp" accept'
state=$etc/helios/setup.state
tls=(--mode "user:$me" "${common[@]}" --listen tls://0.0.0.0:7879)

fresh
setup -- --dry-run "${tls[@]}" --enable
start "firewalld, dry run: the exact rule, nothing changed"
check exit_is 0
check has "would run: firewall-cmd --permanent --add-rich-rule='$rich'"
check has "would run: firewall-cmd --reload"
check not called "add-rich-rule"
check absent "$state"
finish

fresh
setup -- --dry-run "${tls[@]}"
start "firewalld, without --enable: the command as a hint"
check has "hint: firewall: with --enable, setup runs: firewall-cmd --permanent --add-rich-rule='$rich'"
check not called "add-rich-rule"
finish

fresh
setup HELIOS_SETUP_EUID=0 -- "${tls[@]}" --enable
start "firewalld: a rich rule for the local subnet, recorded"
check exit_is 0
check line_in "$work/fw" "rich:$rich"
check line_in "$calls" "firewall-cmd --reload"
check line_in "$state" "firewall=firewalld rich-rule $rich"
check line_in "$calls" "systemctl enable --now helios-node.service"
finish

: >"$calls"
setup HELIOS_SETUP_EUID=0 -- "${tls[@]}" --enable
start "firewalld: an identical rule is not added again"
check exit_is 0
check has "firewall: already open"
check not called "add-rich-rule"
check same "$(wc -l <"$work/fw")" 1
check line_in "$state" "firewall=firewalld rich-rule $rich"
finish

setup HELIOS_SETUP_EUID=0 -- --listen tls://0.0.0.0:7880 --enable
start "firewalld: a port change takes the old rule back"
check exit_is 0
check same "$(cat "$work/fw")" "rich:${rich/7879/7880}"
check line_in "$state" "firewall=firewalld rich-rule ${rich/7879/7880}"
finish

: >"$calls"
mkdir -p "$library"
setup HELIOS_SETUP_EUID=0 -- --remove
start "--remove: drop-in, rule and unit gone; config and library kept"
check exit_is 0
check line_in "$calls" "systemctl disable --now helios-node.service"
check same "$(cat "$work/fw")" ""
check absent "$state"
check absent "$dropins/user.conf"
check test -f "$config"
check test -d "$library"
check has "kept: $config"
finish

fresh
echo "rich:$rich" >"$work/fw"
setup HELIOS_SETUP_EUID=0 -- "${tls[@]}" --enable
setup HELIOS_SETUP_EUID=0 -- --remove
start "a rule there before setup is not setup's: kept on --remove"
check exit_is 0
check line_in "$work/fw" "rich:$rich"
finish

fresh
setup FAKE_CIDR=10.1.2.3/16 -- --dry-run "${tls[@]}" --enable
start "the subnet is the network of the default route's interface"
check has 'source address="10.1.0.0/16"'
finish

fresh
setup HELIOS_SETUP_EUID=0 -- "${tls[@]}" --enable --firewall any
start "--firewall any: the port, to anyone"
check exit_is 0
check line_in "$work/fw" "port:7879/tcp"
check line_in "$state" "firewall=firewalld port 7879/tcp"
finish

setup HELIOS_SETUP_EUID=0 -- --enable --firewall off
start "--firewall off: setup's rule taken back, nothing opened"
check exit_is 0
check same "$(cat "$work/fw")" ""
check absent "$state"
check has "hint: firewall: not managed (--firewall off)"
finish

fresh
setup HELIOS_SETUP_EUID=0 HELIOS_SETUP_FIREWALL=ufw -- "${tls[@]}" --enable
start "ufw: allow from the local subnet"
check exit_is 0
check line_in "$calls" "ufw allow from 192.168.1.0/24 to any port 7879 proto tcp"
check line_in "$state" "firewall=ufw rule allow from 192.168.1.0/24 to any port 7879 proto tcp"
finish

: >"$calls"
setup HELIOS_SETUP_EUID=0 HELIOS_SETUP_FIREWALL=ufw -- --remove
start "ufw: --remove deletes setup's rule"
check line_in "$calls" "ufw delete allow from 192.168.1.0/24 to any port 7879 proto tcp"
check same "$(cat "$work/fw")" ""
finish

fresh
setup HELIOS_SETUP_FIREWALL=none -- --dry-run "${tls[@]}" --enable
start "no firewall found: what to open"
check exit_is 0
check has "hint: firewall: no firewalld or ufw found: open TCP port 7879 to 192.168.1.0/24"
check not called "firewall-cmd\|ufw"
finish

fresh
setup -- --dry-run --mode "user:$me" "${common[@]}" --listen tls://127.0.0.1:7879 --enable
start "a loopback tls:// address: no firewall"
check not has "firewall"
finish

# --- The library root's rights --------------------------------------------

fresh
mkdir -p "$library"
setup HELIOS_SETUP_EUID=0 "FAKE_DENY_WRITE=$me:$library" -- --mode "user:$me" "${common[@]}" --yes
start "an empty library root is given to the service's user with --yes"
check exit_is 0
check has "chown $me:staff $library (empty"
check test -f "$config"
finish

fresh
setup HELIOS_SETUP_EUID=0 "FAKE_DENY_WRITE=$me:$work/data/srv" -- --mode "user:$me" "${common[@]}" --enable
start "a missing library root is created for the service's user with --enable"
check exit_is 0
check has "create $library, owned by $me:staff"
check test -d "$library"
finish

fresh
mkdir -p "$library"
setup HELIOS_SETUP_EUID=0 "FAKE_DENY_WRITE=$me:$library" -- --mode "user:$me" "${common[@]}"
start "an empty library root without --yes: the fix, nothing written"
check exit_is 1
check has "fix: chown $me:staff $library"
check absent "$config"
finish

fresh
mkdir -p "$library"
touch "$library/someone-else.txt"
setup HELIOS_SETUP_EUID=0 "FAKE_DENY_WRITE=helios:$library" FAKE_MOUNT_OPTIONS=rw,noacl,xattr -- \
    --mode system "${common[@]}" --yes
start "noacl mount, a library root not empty: chown or user mode, never setfacl"
check exit_is 1
check has "fix: chown -R helios:helios $library"
check not has "setfacl"
if ((my_uid >= 1000)); then check has "fix: or run the service as the folder's owner: --mode user:$me"; fi
check absent "$config"
finish

fresh
mkdir -p "$library"
touch "$library/someone-else.txt"
setup HELIOS_SETUP_EUID=0 "FAKE_DENY_WRITE=helios:$library" -- --mode system "${common[@]}"
start "ACLs available: the setfacl fix stays"
check exit_is 1
check has "fix: setfacl -R -m u:helios:rwX $library"
finish

# --- Enrolment ------------------------------------------------------------

host=$(uname -n)
host=${host%%.*}
fresh
setup -- --dry-run "${tls[@]}" --enable
start "--enable: the enrolment commands, as the service's user"
check has "sudo -u $me $stubs/helios run nodes.enrolment.create --vault $library/library.helios --json '{\"out\": \"$library/node.enrol\", \"name\": \"$host\"}'"
check has "sudo -u $me $stubs/helios-node --vault $library/library.helios enrol --out $library/node.enrol --name $host"
check has "sudo systemctl stop helios-node.service"
finish

start "--version names the setup and the node it goes with"
fresh
setup -- --version
check exit_is 0
check has "helios-node-setup dev"
check has "node: helios-node 9.9.9"
finish

start "a stamped setup says its release"
fresh
stamped=$work/stamped-setup
sed -e "s|@VERSION@|1.2.3|g" "$setup" >"$stamped" && chmod 755 "$stamped"
status=0
out=$(env PATH="$stubs:$PATH" HELIOS_NODE="$stubs/helios-node" "$stamped" --version 2>&1) || status=$?
check exit_is 0
check has "helios-node-setup 1.2.3"
finish

start "firewall-cmd's yes/no answers never leak into the output"
fresh
setup -- --mode system "${common[@]}" --listen tls://0.0.0.0:7879 --enable
check not grep -qxE "yes|no" <<<"$out"
finish

start "a user mode gives the config and its folder to the service's group"
fresh
mkdir -p "$etc/helios" && printf 'library_root = "%s"\n' "$library" >"$config"
setup -- --mode user:helios --library-root "$library" --scan "$photos" --no-support --dry-run
check exit_is 0
check has "rights: $etc/helios $config to group helios"
finish

start "the config already the service's group: no rights change"
fresh
setup -- --mode "user:$me" --library-root "$library" --scan "$photos" --no-support --dry-run
check exit_is 0
check not has "rights:"
finish

start "--enrol, node stopped: helios-node enrol, the file moved to the caller's home"
fresh
mkdir -p "$library"
setup HELIOS_SETUP_EUID=0 -- --mode "user:$me" --library-root "$library" --scan "$photos" --no-support --enable
out_file=$work/home/cloudy.enrol
setup HOME="$work/home" -- --enrol --name cloudy --out "$out_file"
check exit_is 0
check called "helios-node --vault $library/library.helios enrol --out"
check line_in "$out_file" enrolment
check same "$(stat -c %a "$out_file")" 600
check has "scp "
check not has "--json"
finish

start "--enrol, node running: nodes.enrolment.create, nothing to type"
fresh
mkdir -p "$library"
setup HELIOS_SETUP_EUID=0 -- --mode "user:$me" --library-root "$library" --scan "$photos" --no-support --enable
setup FAKE_ACTIVE=1 -- --enrol --name nas --out "$work/home/nas.enrol"
check exit_is 0
check called "helios run nodes.enrolment.create --vault $library/library.helios"
check line_in "$work/home/nas.enrol" enrolment
finish

start "--enrol with no setup: a plain refusal"
fresh
setup -- --enrol
check not exit_is 0
check has "run helios-node-setup --enable first"
finish

start "--enrol --out a folder: NAME.enrol in it"
fresh
mkdir -p "$library" "$work/home/drop"
setup HELIOS_SETUP_EUID=0 -- --mode "user:$me" --library-root "$library" --scan "$photos" --no-support --enable
setup -- --enrol --name nas --out "$work/home/drop"
check exit_is 0
check line_in "$work/home/drop/nas.enrol" enrolment
finish

start "--enrol --out in a missing folder: refused"
fresh
setup HELIOS_SETUP_EUID=0 -- --mode "user:$me" --library-root "$library" --scan "$photos" --no-support --enable
setup -- --enrol --out "$work/nowhere/x.enrol"
check not exit_is 0
check has "no such folder"
finish

start "--enable restarts a node that keeps failing (the owner's case)"
fresh
mkdir -p "$library"
setup HELIOS_SETUP_EUID=0 FAKE_STATE=activating -- --mode "user:$me" --library-root "$library" --scan "$photos" --no-support --enable
check exit_is 0
check called "systemctl restart helios-node.service"
finish

start "--enable on a running node with nothing changed: no restart"
fresh
mkdir -p "$library"
setup HELIOS_SETUP_EUID=0 -- --mode "user:$me" --library-root "$library" --scan "$photos" --no-support --enable
: >"$calls"
setup HELIOS_SETUP_EUID=0 FAKE_ACTIVE=1 -- --mode "user:$me" --library-root "$library" --scan "$photos" --no-support --enable
check exit_is 0
check not called "systemctl restart"
finish

start "--enable on a running node whose config changed: restarted"
fresh
mkdir -p "$library"
setup HELIOS_SETUP_EUID=0 -- --mode "user:$me" --library-root "$library" --scan "$photos" --no-support --enable
: >"$calls"
setup HELIOS_SETUP_EUID=0 FAKE_ACTIVE=1 -- --mode "user:$me" --library-root "$library" --scan "$photos" --no-support --listen tls://0.0.0.0:7880 --enable
check exit_is 0
check called "systemctl restart helios-node.service"
finish

start "--no-restart leaves it, with the hint"
fresh
mkdir -p "$library"
setup HELIOS_SETUP_EUID=0 FAKE_STATE=failed -- --mode "user:$me" --library-root "$library" --scan "$photos" --no-support --enable --no-restart
check exit_is 0
check not called "systemctl restart"
check has "--no-restart left it"
finish

start "a first --enable starts the node once (no restart)"
fresh
mkdir -p "$library"
setup HELIOS_SETUP_EUID=0 -- --mode "user:$me" --library-root "$library" --scan "$photos" --no-support --enable
check called "systemctl enable --now helios-node.service"
check not called "systemctl restart"
finish

start "firewalld: the rule goes in the LAN interface's zone, not the default one"
fresh
mkdir -p "$library"
setup HELIOS_SETUP_EUID=0 FAKE_ZONE=home -- --mode system "${common[@]}" --listen tls://0.0.0.0:7879 --enable
check exit_is 0
check called "firewall-cmd --permanent --zone=home --add-rich-rule="
check has "firewall-cmd --permanent --zone=home --add-rich-rule="
finish

start "--firewall-zone overrides the interface's zone"
fresh
mkdir -p "$library"
setup HELIOS_SETUP_EUID=0 FAKE_ZONE=home -- --mode system "${common[@]}" --listen tls://0.0.0.0:7879 --firewall-zone internal --enable
check exit_is 0
check called "firewall-cmd --permanent --zone=internal --add-rich-rule="
check not called "--zone=home --add"
finish

if ((failures)); then
    echo "$failures failure(s)"
    exit 1
fi
echo "all passed"
