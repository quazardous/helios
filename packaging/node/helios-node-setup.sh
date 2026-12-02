#!/usr/bin/env bash
# helios-node-setup: installs a headless Helios node as a systemd service on
# a Linux NAS (docs/cli.md, "Setting up a NAS node"). Installed by the
# packages as /usr/bin/helios-node-setup and shipped in the tarball.
#
# Three modes:
#   system      the package's unit under its dedicated `helios` user; the
#               paths it writes go in a drop-in (paths.conf, ReadWritePaths=);
#   user:NAME   the same system unit under an existing user, through a
#               drop-in (user.conf: User=, Group=, ReadWritePaths=);
#   user-unit   ~/.config/systemd/user/helios-node.service with lingering;
#               no root needed, works from the tarball.
# The default is the owner of the scanned folders: a regular user (uid 1000
# and up) gives user:NAME, anything else gives system.
#
# It checks before writing (rights as the service's user, free space, the
# port, the unit), writes the config, checks it with
# `helios-node --print-config`, then the unit or drop-in, and reloads
# systemd. With --enable it also opens the node's tls:// port in the
# firewall (firewalld or ufw, to the local subnet by default) and records
# that rule in setup.state, next to the config, so a later run or
# --remove takes back what it added. Scanned folders (--scan) are only
# read; storage folders (--storage) are scanned too, and the node files
# the copies it receives there, mirroring the sender's folders, never
# over a file. Setup itself never touches a photo, and --remove never
# touches the library root.
#
# Testing: HELIOS_SETUP_ROOT prefixes every system path (/etc, /usr/lib,
# /etc/passwd, /etc/group); under it, HELIOS_SETUP_EUID stands for the
# effective user id, HELIOS_SETUP_TTY=1 asks as on a terminal, and
# HELIOS_SETUP_FIREWALL (firewalld, ufw or none) names the firewall found.
# packaging/node/test-setup.sh uses them.

set -euo pipefail

readonly SERVICE=helios-node.service
readonly SYSTEM_USER=helios
readonly LOW_SPACE=1000000000
# The field separator of the folder and storage records: not whitespace,
# so an empty field (no quota) stays a field.
readonly SEP=$'\x1f'
# The release this setup belongs to, written in by the packaging
# (packages.sh, tarball.sh); left as is in a source checkout.
readonly SETUP_VERSION="@VERSION@"
readonly USAGE="usage: helios-node-setup [--mode system|user:NAME|user-unit] [--library-root DIR] [--scan DIR]... [--storage DIR:CLASS[:QUOTA]... | --no-storage] [--listen ADDRESS] [--firewall lan|any|off] [--firewall-zone ZONE] [--enable] [--yes] [--dry-run]
       helios-node-setup --remove [--dry-run]
       helios-node-setup --enrol [--name NAME] [--out FILE|DIR]
       helios-node-setup --version"

ROOT=${HELIOS_SETUP_ROOT:-}
if [[ -n $ROOT ]]; then
    EUID_NOW=${HELIOS_SETUP_EUID:-$(id -u)}
else
    EUID_NOW=$(id -u)
fi
SYSTEM_CONFIG="$ROOT/etc/helios/node.toml"
DROPIN_DIR="$ROOT/etc/systemd/system/helios-node.service.d"
USER_CONF="$DROPIN_DIR/user.conf"
PATHS_CONF="$DROPIN_DIR/paths.conf"
if [[ -n ${XDG_CONFIG_HOME:-} && $XDG_CONFIG_HOME == /* ]]; then
    CONFIG_HOME=$XDG_CONFIG_HOME
else
    CONFIG_HOME="${HOME:-/root}/.config"
fi
USER_CONFIG="$CONFIG_HOME/helios/node.toml"
USER_UNIT="$CONFIG_HOME/systemd/user/$SERVICE"

# print_version: this setup's release (stamped by the packaging; "dev"
# from a source checkout, with the commit when git can tell), then the
# helios-node it found.
print_version() {
    local node=${HELIOS_NODE:-} here version=$SETUP_VERSION commit
    here=$(dirname "$(readlink -f "$0")")
    if [[ $version == *@* ]]; then
        version=dev
        commit=$(git -C "$here" describe --always --dirty 2>/dev/null || true)
        [[ -z $commit ]] || version="dev ($commit)"
    fi
    echo "helios-node-setup $version"
    if [[ -z $node ]]; then
        if [[ -x $here/helios-node ]]; then node=$here/helios-node; else node=$(command -v helios-node || true); fi
    fi
    if [[ -n $node ]]; then
        echo "node: $("$node" --version 2>/dev/null || echo "helios-node, version unknown") ($node)"
    else
        echo "node: helios-node not found"
    fi
}

die() {
    printf 'helios-node-setup: %s\n' "$*" >&2
    exit 1
}

usage_error() {
    printf 'helios-node-setup: %s\n%s\n' "$*" "$USAGE" >&2
    exit 2
}

# --- Accounts -------------------------------------------------------------

# passwd_line NAME|UID: the account's /etc/passwd line, empty if none.
passwd_line() {
    local key=$1
    if [[ -n $ROOT && -f $ROOT/etc/passwd ]]; then
        awk -F: -v k="$key" '$1 == k || $3 == k { print; exit }' "$ROOT/etc/passwd"
    else
        getent passwd "$key" || true
    fi
}

# group_name GID: the group's name, or the number when unknown.
group_name() {
    local gid=$1 name
    if [[ -n $ROOT && -f $ROOT/etc/group ]]; then
        name=$(awk -F: -v g="$gid" '$3 == g { print $1; exit }' "$ROOT/etc/group")
    else
        name=$(getent group "$gid" | cut -d: -f1 || true)
    fi
    printf '%s\n' "${name:-$gid}"
}

# --- Paths and values -----------------------------------------------------

absolute() {
    local p=$1
    [[ $p == /* ]] || p="$PWD/$p"
    while [[ $p == */ && $p != / ]]; do p=${p%/}; done
    printf '%s\n' "$p"
}

# nearest_existing PATH: the path itself or its nearest existing parent.
nearest_existing() {
    local p=$1
    while [[ ! -e $p ]]; do
        p=$(dirname "$p")
    done
    printf '%s\n' "$p"
}

toml_str() {
    local s=$1
    s=${s//\\/\\\\}
    s=${s//\"/\\\"}
    printf '"%s"' "$s"
}

is_class() {
    case $1 in temporary | unsafe | normal | protected) return 0 ;; esac
    return 1
}

# A storage folder's fields, SEP separated: path, role (always
# "storage": no role any more, the field kept for the record's shape),
# class, quota, preferred.
parse_support() {
    local text=$1 path class quota=""
    local shape="--storage '$text': DIR:CLASS[:QUOTA], such as /srv/photo:protected:2TB"
    [[ $text == *:* ]] || usage_error "$shape"
    local last=${text##*:} head=${text%:*}
    local classes="temporary, unsafe, normal or protected"
    if is_class "$last"; then
        path=$head class=$last
    else
        # DIR:WORD with WORD no class: an unknown class, not a quota.
        [[ $head == *:* ]] || usage_error "--storage '$text': unknown class '$last': $classes"
        quota=$last class=${head##*:} path=${head%:*}
        is_class "$class" || usage_error "--storage '$text': unknown class '$class': $classes"
        [[ $quota =~ ^[0-9]+(\.[0-9]+)?\ *([KMGTPkmgtp][Ii]?[Bb]?|[Bb])?$ ]] ||
            usage_error "--storage '$text': bad quota '$quota': a size such as 500GB or 2TB"
    fi
    [[ -n $path ]] || usage_error "--storage '$text': the folder comes first"
    printf '%s%sstorage%s%s%s%s%sfalse\n' "$(absolute "$path")" "$SEP" "$SEP" "$class" "$SEP" "$quota" "$SEP"
}

# quota_bytes TEXT: the quota in bytes (the node's own units).
quota_bytes() {
    awk -v q="$1" 'BEGIN {
        n = q; sub(/[^0-9.].*$/, "", n); u = toupper(q); sub(/^[0-9. ]*/, "", u)
        s["B"] = 1; s[""] = 1
        s["K"] = s["KB"] = 1e3; s["M"] = s["MB"] = 1e6; s["G"] = s["GB"] = 1e9
        s["T"] = s["TB"] = 1e12; s["P"] = s["PB"] = 1e15
        s["KIB"] = 1024; s["MIB"] = 1024^2; s["GIB"] = 1024^3; s["TIB"] = 1024^4; s["PIB"] = 1024^5
        printf "%.0f\n", n * s[u]
    }'
}

human() {
    awk -v b="$1" 'BEGIN {
        split("B KB MB GB TB PB", u, " "); i = 1
        while (b >= 1000 && i < 6) { b /= 1000; i++ }
        printf (b == int(b) ? "%d%s\n" : "%.1f%s\n"), b, u[i]
    }'
}

free_bytes() {
    df -Pk "$1" 2>/dev/null | awk 'NR == 2 { printf "%.0f\n", $4 * 1024 }'
}

# --- The current setup ----------------------------------------------------

current_mode() {
    if [[ -f $USER_CONF ]]; then
        local name
        name=$(sed -n 's/^User=//p' "$USER_CONF" | head -n 1)
        [[ -n $name ]] && printf 'user:%s\n' "$name"
    elif [[ -f $USER_UNIT ]]; then
        echo user-unit
    elif [[ -f $SYSTEM_CONFIG ]]; then
        echo system
    fi
}

config_of() {
    if [[ $1 == user-unit ]]; then echo "$USER_CONFIG"; else echo "$SYSTEM_CONFIG"; fi
}

# read_config FILE: the values setup writes, one per line, tab separated:
#   root PATH | listen ADDR | folder PATH IMPORT | support PATH storage CLASS QUOTA PREFERRED
# A [[folders]] entry with storage = true is a storage record; so is an
# old [[supports]] entry (its role dropped).
read_config() {
    awk -v t="$SEP" '
    function unq(v,   m) {
        sub(/^[ \t]+/, "", v)
        if (match(v, /^"([^"\\]|\\.)*"/)) {
            v = substr(v, 2, RLENGTH - 2); gsub(/\\"/, "\"", v); gsub(/\\\\/, "\\", v); return v
        }
        sub(/[ \t]*#.*$/, "", v); sub(/[ \t]+$/, "", v); return v
    }
    function flush() {
        store = (sec == "supports" || (sec == "folders" && f["storage"] == "true"))
        if (sec == "folders" && !store && f["path"] != "")
            print "folder" t f["path"] t (f["import"] == "" ? "in-place" : f["import"])
        if (store && f["path"] != "")
            print "support" t f["path"] t "storage" t \
                (f["class"] == "" ? "normal" : f["class"]) t f["quota"] t \
                (f["preferred"] == "" ? "false" : f["preferred"])
        delete f
    }
    /^[ \t]*(#|$)/ { next }
    /^[ \t]*\[\[folders\]\]/ { flush(); sec = "folders"; next }
    /^[ \t]*\[\[supports\]\]/ { flush(); sec = "supports"; next }
    /^[ \t]*\[/ { flush(); sec = "other"; next }
    {
        k = $0; sub(/[ \t]*=.*$/, "", k); sub(/^[ \t]+/, "", k)
        v = $0; sub(/^[^=]*=/, "", v); v = unq(v)
        if (sec == "") {
            if (k == "library_root") print "root" t v
            if (k == "listen") print "listen" t v
        } else if (sec == "folders" || sec == "supports") f[k] = v
    }
    END { flush() }' "$1"
}

# section FILE NAME: the [NAME] table of FILE, header included, verbatim.
section() {
    awk -v want="[$2]" '
    /^[ \t]*\[/ { h = $0; gsub(/[ \t]/, "", h); on = (h == want) }
    on { print }' "$1" | sed -e :a -e '/^[[:space:]]*$/{$d;N;ba' -e '}'
}

# --- Flags ----------------------------------------------------------------

need() { (($1 > 0)) || usage_error "$arg needs a value"; }

MODE="" LIBRARY_ROOT="" LISTEN="" ENABLE=0 DRY_RUN=0 YES=0 REMOVE=0 NO_RESTART=0 FW_ZONE="" ENROL=0 ENROL_NAME="" ENROL_TO=""
LISTEN_SET=0 NO_SUPPORT=0 FIREWALL=lan
FOLDERS=() SUPPORTS=()
while (($#)); do
    arg=$1
    shift
    case $arg in
    --mode) need $#; MODE=$1; shift ;;
    --library-root) need $#; LIBRARY_ROOT=$(absolute "$1"); shift ;;
    --scan) need $#; FOLDERS+=("$(absolute "$1")${SEP}in-place"); shift ;;
    --storage) need $#; SUPPORTS+=("$(parse_support "$1")"); shift ;;
    --support)
        # Deprecated: a storage folder (no role any more).
        need $#
        echo "helios-node-setup: --support is deprecated: write --storage $1 (a storage folder, scanned, copies filed there)" >&2
        SUPPORTS+=("$(parse_support "$1")")
        shift
        ;;
    --no-storage | --no-support) NO_SUPPORT=1 ;;
    --listen) need $#; LISTEN=$1; LISTEN_SET=1; shift ;;
    --firewall)
        need $#
        case $1 in lan | any | off) FIREWALL=$1 ;; *) usage_error "--firewall '$1': lan, any or off" ;; esac
        shift
        ;;
    --enable) ENABLE=1 ;;
    -y | --yes | --non-interactive) YES=1 ;;
    --remove) REMOVE=1 ;;
    --enrol) ENROL=1 ;;
    --no-restart) NO_RESTART=1 ;;
    --firewall-zone) need $#; FW_ZONE=$1; shift ;;
    --name) need $#; ENROL_NAME=$1; shift ;;
    --out) need $#; ENROL_TO=$1; shift ;;
    --dry-run) DRY_RUN=1 ;;
    -h | --help) echo "$USAGE"; exit 0 ;;
    -V | --version) print_version; exit 0 ;;
    *) usage_error "unknown flag '$arg'" ;;
    esac
done
((!NO_SUPPORT || ${#SUPPORTS[@]} == 0)) || usage_error "--no-storage and --storage: give one"
((!REMOVE || !ENABLE)) || usage_error "--remove and --enable: give one"
((!ENROL || (!REMOVE && !ENABLE))) || usage_error "--enrol runs alone (after setup): no --enable nor --remove"
((ENROL)) || [[ -z $ENROL_NAME && -z $ENROL_TO ]] || usage_error "--name and --out go with --enrol"

check_mode() {
    case $1 in
    system | user-unit) ;;
    user:?*) ;;
    *) usage_error "unknown mode '$1': system, user:NAME or user-unit" ;;
    esac
}
[[ -z $MODE ]] || check_mode "$MODE"

# --- What was there -------------------------------------------------------

WAS_MODE=$(current_mode || true)
WAS_CONFIG=""
WAS_ROOT="" WAS_LISTEN=""
WAS_FOLDERS=() WAS_SUPPORTS=()
if [[ -n $WAS_MODE ]]; then
    WAS_CONFIG=$(config_of "$WAS_MODE")
    if [[ -f $WAS_CONFIG ]]; then
        while IFS=$SEP read -r kind rest; do
            case $kind in
            root) WAS_ROOT=$rest ;;
            listen) WAS_LISTEN=$rest ;;
            folder) WAS_FOLDERS+=("$rest") ;;
            support) WAS_SUPPORTS+=("$rest") ;;
            esac
        done < <(read_config "$WAS_CONFIG")
    else
        WAS_CONFIG=""
    fi
fi

# --- What setup did outside its files (setup.state) -----------------------

# The state file sits next to the config of a mode: the firewall rule
# setup added, one `firewall=TOOL KIND VALUE` line, so a port change or
# --remove takes it back. A rule that was there before setup is not its.
state_of() { echo "$(dirname "$(config_of "$1")")/setup.state"; }
WAS_FW=""
if [[ -n $WAS_MODE && -f $(state_of "$WAS_MODE") ]]; then
    WAS_FW=$(sed -n 's/^firewall=//p' "$(state_of "$WAS_MODE")" | head -n 1)
fi

VERB=""
((!DRY_RUN)) || VERB="would "
CHANGED=0 UNIT_CHANGED=0

# run CMD...: runs CMD, or says it would.
run() {
    echo "${VERB}run: $*"
    ((DRY_RUN)) || "$@"
}

drop() {
    [[ -f $1 ]] || return 0
    echo "${VERB}remove $1"
    CHANGED=1 UNIT_CHANGED=1
    ((DRY_RUN)) || rm -f "$1"
}

# --- The firewall ---------------------------------------------------------

# with_sbin CMD...: CMD found in the sbin folders too (sudo's PATH may
# lack them).
with_sbin() { PATH="$PATH:/usr/sbin:/sbin" "$@"; }

# firewall_tool: firewalld (running), ufw, or none.
firewall_tool() {
    if [[ -n $ROOT && -n ${HELIOS_SETUP_FIREWALL:-} ]]; then
        echo "$HELIOS_SETUP_FIREWALL"
    elif with_sbin command -v firewall-cmd >/dev/null && with_sbin firewall-cmd --state >/dev/null 2>&1; then
        echo firewalld
    elif with_sbin command -v ufw >/dev/null; then
        echo ufw
    else
        echo none
    fi
}

# lan_dev: the default route's interface (enp0s31f6); fails when none.
lan_dev() {
    local dev
    dev=$(ip -o -4 route show default 2>/dev/null |
        awk '{ for (i = 1; i < NF; i++) if ($i == "dev") { print $(i + 1); exit } }')
    [[ -n $dev ]] || return 1
    echo "$dev"
}

# lan_zone: the firewalld zone of the default route's interface (empty:
# the default zone). A rule in another zone than the interface's never
# applies: a NAS's LAN card is often in `home` or `internal` while the
# default zone is FedoraServer.
lan_zone() {
    local dev
    dev=$(lan_dev) || return 0
    with_sbin firewall-cmd --get-zone-of-interface="$dev" 2>/dev/null || true
}

# lan_subnet: the network of the default route's interface, in CIDR form
# (192.168.1.0/24); fails when there is none.
lan_subnet() {
    local dev cidr ip bits mask net
    dev=$(lan_dev) || return 1
    cidr=$(ip -o -4 addr show dev "$dev" 2>/dev/null |
        awk '{ for (i = 1; i < NF; i++) if ($i == "inet") { print $(i + 1); exit } }')
    [[ $cidr =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)\.([0-9]+)/([0-9]+)$ ]] || return 1
    ip=$(((BASH_REMATCH[1] << 24) | (BASH_REMATCH[2] << 16) | (BASH_REMATCH[3] << 8) | BASH_REMATCH[4]))
    bits=${BASH_REMATCH[5]}
    mask=$((bits == 0 ? 0 : (0xFFFFFFFF << (32 - bits)) & 0xFFFFFFFF))
    net=$((ip & mask))
    printf '%d.%d.%d.%d/%d\n' $((net >> 24 & 255)) $((net >> 16 & 255)) $((net >> 8 & 255)) $((net & 255)) "$bits"
}

# A rule is "TOOL KIND VALUE": firewalld rich-rule RULE, firewalld port
# PORT/tcp, or ufw rule ARGS (the words after `ufw`). A firewalld KIND
# may carry its zone, `rich-rule@home`; without one, the default zone.

# fw_zone_opt KIND: firewall-cmd's --zone= option for KIND (empty: none).
fw_zone_opt() { [[ $1 != *@* ]] || echo "--zone=${1#*@} "; }

# fw_shown add|remove RULE: the command, as one would type it.
fw_shown() {
    local op=$1 tool kind value
    read -r tool kind value <<<"$2"
    local zone
    zone=$(fw_zone_opt "$kind")
    case $tool/${kind%@*} in
    firewalld/rich-rule) echo "firewall-cmd --permanent $zone--$op-rich-rule='$value'" ;;
    firewalld/port) echo "firewall-cmd --permanent $zone--$op-port=$value" ;;
    ufw/rule)
        if [[ $op == add ]]; then echo "ufw $value"; else echo "ufw delete $value"; fi
        ;;
    esac
}

# fw_do add|remove|query RULE: runs it on the firewall.
fw_do() {
    local op=$1 tool kind value
    read -r tool kind value <<<"$2"
    local zone=()
    [[ $kind != *@* ]] || zone=("--zone=${kind#*@}")
    case $tool/${kind%@*} in
    firewalld/rich-rule) with_sbin firewall-cmd --permanent ${zone[@]+"${zone[@]}"} "--$op-rich-rule=$value" >/dev/null ;;
    firewalld/port) with_sbin firewall-cmd --permanent ${zone[@]+"${zone[@]}"} "--$op-port=$value" >/dev/null ;;
    ufw/rule)
        local -a words
        read -ra words <<<"$value"
        case $op in
        add) with_sbin ufw "${words[@]}" ;;
        remove) with_sbin ufw delete "${words[@]}" ;;
        query) with_sbin ufw show added 2>/dev/null | grep -qxF "ufw $value" ;;
        esac
        ;;
    esac
}

# fw_apply add|remove RULE: changes the firewall, or says it would.
fw_apply() {
    echo "${VERB}run: $(fw_shown "$1" "$2")"
    ((DRY_RUN)) || fw_do "$1" "$2" >/dev/null
}

fw_reload() {
    [[ $1 == firewalld* ]] || return 0
    echo "${VERB}run: firewall-cmd --reload"
    ((DRY_RUN)) || with_sbin firewall-cmd --reload >/dev/null
}

# write_state FIREWALL_RULE: setup.state for MODE, removed when empty.
write_state() {
    local file
    file=$(state_of "$1")
    if [[ -z $2 ]]; then
        drop "$file"
        return
    fi
    local content
    content=$(printf '# Written by helios-node-setup: what it added outside its files.\nfirewall=%s' "$2")
    [[ -f $file && "$(cat "$file")" == "$content" ]] && return
    echo "${VERB}record in $file: firewall=$2"
    ((DRY_RUN)) || {
        mkdir -p "$(dirname "$file")"
        printf '%s\n' "$content" >"$file"
        chmod 644 "$file"
    }
}

# --- Enrol ----------------------------------------------------------------

# --enrol: the node writes a one-time enrolment file (24 hours, one use)
# as the service's user, into the library root it can write; setup moves
# it to the caller's home (or --out), readable by them alone, and says how
# to carry it to the PC. A running node writes it itself
# (nodes.enrolment.create); a stopped one through `helios-node enrol`.
if ((ENROL)); then
    root=${LIBRARY_ROOT:-$WAS_ROOT}
    mode=${MODE:-$WAS_MODE}
    [[ -n $root && -n $mode ]] || die "no setup found: run helios-node-setup --enable first"
    case $mode in
    system) svc=$SYSTEM_USER ;;
    user:*) svc=${mode#user:} ;;
    *) svc=$(id -un) ;;
    esac
    caller=${SUDO_USER:-$(id -un)}
    caller_home=$(getent passwd "$caller" | cut -d: -f6)
    caller_home=${caller_home:-$HOME}
    name=${ENROL_NAME:-$(uname -n)}
    name=${name%%.*}
    # --out: a file, or a folder that gets NAME.enrol; the caller's home
    # by default.
    to=${ENROL_TO:-$caller_home}
    [[ ! -d $to ]] || to="${to%/}/$name.enrol"
    [[ -d $(dirname "$to") ]] || die "--out $ENROL_TO: no such folder $(dirname "$to")"
    node=${HELIOS_NODE:-}
    cli=${HELIOS_CLI:-}
    here=$(dirname "$(readlink -f "$0")")
    [[ -n $node ]] || { if [[ -x $here/helios-node ]]; then node=$here/helios-node; else node=$(command -v helios-node || true); fi; }
    [[ -n $cli ]] || { if [[ -x $here/helios ]]; then cli=$here/helios; else cli=$(command -v helios || true); fi; }
    run_as() {
        if [[ $(id -un) == "$svc" ]]; then "$@"; else runuser -u "$svc" -- "$@"; fi
    }
    user_flag=""
    [[ $mode != user-unit ]] || user_flag=" --user"
    tmp="$root/.enrol-$$"
    json=$(printf '{"out": "%s", "name": "%s"}' "$tmp" "$name")
    echo "enrol: node $name, as $svc"
    sysctl=(systemctl)
    [[ -z $user_flag ]] || sysctl+=(--user)
    if "${sysctl[@]}" is-active --quiet "$SERVICE" 2>/dev/null; then
        [[ -n $cli ]] || die "the helios command is missing (package helios-cli): it asks the running node"
        out=$(run_as "$cli" run nodes.enrolment.create --vault "$root/library.helios" --json "$json" 2>&1) ||
            die "the running node did not write the file: $out"
    else
        [[ -n $node ]] || die "helios-node not found"
        out=$(run_as "$node" --vault "$root/library.helios" enrol --out "$tmp" --name "$name" 2>&1) ||
            die "helios-node enrol failed: $out"
    fi
    [[ -s $tmp ]] || die "no enrolment file was written"
    install -m 600 -o "$caller" -g "$(id -gn "$caller")" "$tmp" "$to"
    rm -f "$tmp"
    host=$(uname -n)
    echo "wrote $to (valid 24 hours, one use; readable by $caller only)"
    echo "on the PC: scp ${host%%.*}:$to /tmp/ && ssh ${host%%.*} rm $to"
    echo "then in Helios: File, Add a node..., and open /tmp/$(basename "$to") (or drop it on the window)"
    exit 0
fi

# --- Remove ---------------------------------------------------------------

if ((REMOVE)); then
    [[ -n $WAS_MODE ]] || die "nothing to remove: no setup found"
    echo "current setup: mode $WAS_MODE"
    if ((!DRY_RUN)) && [[ $WAS_MODE != user-unit && $EUID_NOW != 0 ]]; then
        die "mode $WAS_MODE wrote under /etc: run --remove as root (with sudo)"
    fi
    if [[ $WAS_MODE == user-unit ]]; then
        run systemctl --user disable --now "$SERVICE"
        drop "$USER_UNIT"
        ((!UNIT_CHANGED)) || run systemctl --user daemon-reload
    else
        run systemctl disable --now "$SERVICE"
        drop "$USER_CONF"
        drop "$PATHS_CONF"
        ((!UNIT_CHANGED)) || run systemctl daemon-reload
    fi
    if [[ -n $WAS_FW ]]; then
        if fw_do query "$WAS_FW"; then
            fw_apply remove "$WAS_FW"
            fw_reload "$WAS_FW"
        else
            echo "firewall: the rule setup added is gone already: $(fw_shown add "$WAS_FW")"
        fi
    fi
    write_state "$WAS_MODE" ""
    echo "kept: ${WAS_CONFIG:-the config}, the library root${WAS_ROOT:+ $WAS_ROOT} and every photo"
    exit 0
fi

# default_mode: the owner of the scanned folders.
default_mode() {
    local owners="" f uid line
    for f in "$@"; do
        f=${f%%"$SEP"*}
        [[ -d $f ]] || continue
        uid=$(stat -c %u "$f")
        [[ " $owners " == *" $uid "* ]] || owners="$owners $uid"
    done
    owners=${owners# }
    if [[ -n $owners && $owners != *" "* && $owners -ge 1000 ]]; then
        line=$(passwd_line "$owners")
        if [[ -n $line ]]; then
            printf 'user:%s\n' "${line%%:*}"
            return
        fi
    fi
    echo system
}

# --- Questions, on a terminal ---------------------------------------------

ask() {
    local question=$1 default=$2 answer=""
    printf '%s [%s]: ' "$question" "$default" >&2
    read -r answer || true
    printf '%s\n' "${answer:-$default}"
}

# On a terminal, setup asks for what the flags leave out, unless --yes.
interactive() {
    ((!YES)) || return 1
    [[ -n $ROOT && -n ${HELIOS_SETUP_TTY:-} ]] && return 0
    [[ -t 0 ]]
}

if interactive; then
    if ((${#FOLDERS[@]} == 0)); then
        was=""
        for f in "${WAS_FOLDERS[@]}"; do was="$was ${f%%"$SEP"*}"; done
        for p in $(ask "photo folders to scan, read only (space separated)" "${was# }"); do
            FOLDERS+=("$(absolute "$p")${SEP}in-place")
        done
    fi
    if [[ -z $MODE ]]; then
        MODE=$(ask "mode: system, user:NAME or user-unit" "${WAS_MODE:-$(default_mode "${FOLDERS[@]}")}")
        check_mode "$MODE"
    fi
    if [[ -z $LIBRARY_ROOT ]]; then
        r=$(ask "library root (the vault is created there)" "$WAS_ROOT")
        [[ -z $r ]] || LIBRARY_ROOT=$(absolute "$r")
    fi
    if ((${#SUPPORTS[@]} == 0 && !NO_SUPPORT)); then
        was=""
        for s in "${WAS_SUPPORTS[@]}"; do
            IFS=$SEP read -r sp _ sc sq _ <<<"$s"
            was="$was $sp:$sc${sq:+:$sq}"
        done
        for s in $(ask "storage folders, scanned and where copies are filed, DIR:CLASS[:QUOTA] (space separated)" "${was# }"); do
            SUPPORTS+=("$(parse_support "$s")")
        done
    fi
    if ((!LISTEN_SET)); then
        LISTEN=$(ask "listen address (empty: the local socket)" "$WAS_LISTEN")
        LISTEN_SET=1
    fi
fi

# --- The answers, with the current setup as defaults ----------------------

((${#FOLDERS[@]})) || FOLDERS=(${WAS_FOLDERS[@]+"${WAS_FOLDERS[@]}"})
((${#SUPPORTS[@]} || NO_SUPPORT)) || SUPPORTS=(${WAS_SUPPORTS[@]+"${WAS_SUPPORTS[@]}"})
# A folder given both to --scan and --storage is a storage folder.
if ((${#FOLDERS[@]} && ${#SUPPORTS[@]})); then
    kept=()
    for f in "${FOLDERS[@]}"; do
        stored=0
        for s in "${SUPPORTS[@]}"; do [[ ${f%%"$SEP"*} != "${s%%"$SEP"*}" ]] || stored=1; done
        ((stored)) || kept+=("$f")
    done
    FOLDERS=(${kept[@]+"${kept[@]}"})
fi
[[ -n $LIBRARY_ROOT ]] || LIBRARY_ROOT=$WAS_ROOT
[[ -n $LIBRARY_ROOT ]] || usage_error "--library-root is required"
((LISTEN_SET)) || LISTEN=$WAS_LISTEN
[[ -n $MODE ]] || MODE=${WAS_MODE:-$(default_mode ${FOLDERS[@]+"${FOLDERS[@]}"})}

CONFIG=$(config_of "$MODE")
PROBLEMS=() WARNINGS=() HINTS=()
problem() { PROBLEMS+=("$*"); }
fix() { PROBLEMS[${#PROBLEMS[@]} - 1]+=$'\n'"  fix: $*"; }

[[ -z $WAS_MODE ]] || echo "current setup: mode $WAS_MODE"
echo "mode: $MODE"
echo "library root: $LIBRARY_ROOT"
for f in ${FOLDERS[@]+"${FOLDERS[@]}"}; do echo "scan (read only): ${f%%"$SEP"*}"; done
for s in ${SUPPORTS[@]+"${SUPPORTS[@]}"}; do
    IFS=$SEP read -r sp _ sc sq _ <<<"$s"
    echo "storage (scanned, copies filed here): $sp class $sc${sq:+ quota $sq}"
done
((${#SUPPORTS[@]})) || echo "storage: none (this node takes no copies)"
[[ -z $LISTEN ]] || echo "listen: $LISTEN"

# --- The service's user ---------------------------------------------------

case $MODE in
system) SVC_USER=$SYSTEM_USER ;;
user:*) SVC_USER=${MODE#user:} ;;
user-unit) SVC_USER=$(id -un) ;;
esac
SVC_LINE=$(passwd_line "$SVC_USER")
SVC_UID="" SVC_GID="" SVC_GROUP=""
if [[ -z $SVC_LINE ]]; then
    problem "no such user: $SVC_USER"
    if [[ $MODE == system ]]; then
        fix "install the helios-node package (it creates the user)"
    else
        fix "check the name, or pick another mode"
    fi
else
    SVC_UID=$(cut -d: -f3 <<<"$SVC_LINE")
    SVC_GID=$(cut -d: -f4 <<<"$SVC_LINE")
    SVC_GROUP=$(group_name "$SVC_GID")
fi

NEEDS_ROOT=1
[[ $MODE != user-unit ]] || NEEDS_ROOT=0
if [[ $MODE == user-unit && $EUID_NOW == 0 ]]; then
    problem "user-unit runs as the user itself, not root"
    fix "run 'helios-node-setup --mode user-unit' as that user"
fi
if ((NEEDS_ROOT)); then
    unit_found=0
    for u in /usr/lib/systemd/system /lib/systemd/system /etc/systemd/system; do
        [[ -f $ROOT$u/$SERVICE ]] && unit_found=1
    done
    if ((!unit_found)); then
        problem "the system unit $SERVICE is not installed"
        fix "install the helios-node package (its unit: packaging/node/helios-node.service)"
        fix "or, from the tarball: --mode user-unit"
    fi
fi

# The node binary: beside this script (the tarball), else on PATH.
NODE=${HELIOS_NODE:-}
if [[ -z $NODE ]]; then
    here=$(dirname "$(readlink -f "$0")")
    if [[ -x $here/helios-node ]]; then
        NODE=$here/helios-node
    else
        NODE=$(command -v helios-node || true)
    fi
fi
if [[ -z $NODE ]]; then
    problem "helios-node not found (on PATH or beside this script)"
    fix "install the helios-node package, or set HELIOS_NODE=/path/to/helios-node"
fi

# --- Rights, as the service's user (ACLs count) ---------------------------

# as_service CMD...: runs CMD as the service's user; 2 when it cannot.
as_service() {
    if [[ $EUID_NOW == 0 && $SVC_UID != 0 ]]; then
        runuser -u "$SVC_USER" -- "$@"
    elif [[ $SVC_USER == "$(id -un)" ]]; then
        "$@"
    else
        return 2
    fi
}

# acls_work DIR: ACLs can be set on DIR's file system (setfacl is there
# and the mount has no `noacl`, as a ZFS dataset may).
acls_work() {
    local options
    with_sbin command -v setfacl >/dev/null || return 1
    options=$(findmnt -no OPTIONS --target "$1" 2>/dev/null || true)
    [[ ",$options," != *,noacl,* ]]
}

# owner_name PATH: the name of PATH's owner when a regular user (uid 1000
# and up), else empty.
owner_name() {
    local uid line
    uid=$(stat -c %u "$1")
    ((uid >= 1000)) || return 0
    line=$(passwd_line "$uid")
    [[ -z $line ]] || printf '%s\n' "${line%%:*}"
}

# empty_or_missing DIR
empty_or_missing() {
    [[ ! -e $1 ]] || [[ -d $1 && -z $(ls -A "$1" 2>/dev/null) ]]
}

# ROOT_ACTION: create or chown, when setup gives the library root to the
# service's user itself (missing or empty, with --enable or --yes, as root).
ROOT_ACTION=""

# check_right PATH read|write [library]
check_right() {
    local path=$1 want=$2 role=${3:-} target flag verb rc=0 up owner
    target=$(nearest_existing "$path")
    if [[ $want == read ]]; then flag=-r verb=read; else flag=-w verb=write; fi
    as_service test "$flag" "$target" -a -x "$target" || rc=$?
    if ((rc == 2)); then
        WARNINGS+=("cannot check $SVC_USER's rights on $target without root: run setup as root")
        return
    fi
    ((rc != 0)) || return 0
    # The library root is Helios's own folder: missing or empty, setup
    # gives it to the service's user, if that user can reach it.
    if [[ $role == library ]] && ((ENABLE || YES)) && [[ $EUID_NOW == 0 ]] && empty_or_missing "$path"; then
        local blocked=""
        up=$(dirname "$path")
        while [[ $up != / ]]; do
            [[ ! -e $up ]] || as_service test -x "$up" || blocked=$up
            up=$(dirname "$up")
        done
        if [[ -z $blocked ]]; then
            if [[ -e $path ]]; then ROOT_ACTION="chown"; else ROOT_ACTION="create"; fi
            return 0
        fi
    fi
    problem "$SVC_USER: cannot $verb $target"
    if [[ $want == write && ! -e $path ]]; then
        fix "install -d -o $SVC_USER -g $SVC_GROUP $path"
        [[ $role != library ]] || fix "or run again with --enable or --yes: setup creates it"
        return
    fi
    if [[ $role == library ]] && empty_or_missing "$path"; then
        fix "chown $SVC_USER:$SVC_GROUP $path"
        fix "or run again with --enable or --yes: setup gives it to $SVC_USER"
        return
    fi
    local perm=rX
    [[ $want == read ]] || perm=rwX
    if ! acls_work "$target"; then
        # No ACLs here (a `noacl` mount, or no setfacl): ownership or the
        # owner's own account.
        owner=$(owner_name "$target")
        if [[ $want == write ]]; then
            fix "chown -R $SVC_USER:$SVC_GROUP $target"
        else
            fix "usermod -aG $(group_name "$(stat -c %g "$target")") $SVC_USER, with chmod -R g+rX $target"
        fi
        if [[ -n $owner && $owner != "$SVC_USER" ]]; then
            fix "or run the service as the folder's owner: --mode user:$owner"
        fi
        up=$(dirname "$target")
        while [[ $up != / ]]; do
            as_service test -x "$up" || fix "chmod o+x $up"
            up=$(dirname "$up")
        done
        return
    fi
    fix "setfacl -R -m u:$SVC_USER:$perm $target"
    fix "setfacl -R -d -m u:$SVC_USER:$perm $target"
    up=$(dirname "$target")
    while [[ $up != / ]]; do
        as_service test -x "$up" || fix "setfacl -m u:$SVC_USER:x $up"
        up=$(dirname "$up")
    done
}

no_space() {
    [[ $1 != *[[:space:]]* ]] || problem "$1: a path with spaces cannot go in ReadWritePaths="
}

if [[ -n $SVC_LINE ]]; then
    for f in ${FOLDERS[@]+"${FOLDERS[@]}"}; do
        f=${f%%"$SEP"*}
        if [[ ! -d $f ]]; then
            problem "scan folder $f: no such folder"
            continue
        fi
        check_right "$f" read
    done
    no_space "$LIBRARY_ROOT"
    check_right "$LIBRARY_ROOT" write library
    for s in ${SUPPORTS[@]+"${SUPPORTS[@]}"}; do
        sp=${s%%"$SEP"*}
        no_space "$sp"
        check_right "$sp" write
    done
fi

# --- Free space -----------------------------------------------------------

free=$(free_bytes "$(nearest_existing "$LIBRARY_ROOT")")
if [[ -n $free ]] && ((free < LOW_SPACE)); then
    WARNINGS+=("library root $LIBRARY_ROOT: only $(human "$free") free")
fi
for s in ${SUPPORTS[@]+"${SUPPORTS[@]}"}; do
    IFS=$SEP read -r sp _ _ sq _ <<<"$s"
    [[ -n $sq ]] || continue
    free=$(free_bytes "$(nearest_existing "$sp")")
    [[ -n $free ]] || continue
    if (($(quota_bytes "$sq") > free)); then
        WARNINGS+=("storage $sp: quota $sq but $(human "$free") free")
    fi
done

# --- The port and the firewall --------------------------------------------

if [[ $LISTEN =~ (tcp|tls)://(\[[^]]*\]|[^:/\"]+):([0-9]+) ]]; then
    port=${BASH_REMATCH[3]}
    if [[ -n $(ss -ltnH "sport = :$port" 2>/dev/null) ]]; then
        WARNINGS+=("port $port is in use (by a running helios-node, or another service)")
    fi
fi

# WANT_FW: the rule the node's tls:// port needs (empty: none), FW_SAY:
# what to tell when setup cannot open it itself.
WANT_FW="" FW_SAY=""
if [[ $LISTEN =~ tls://(\[[^]]*\]|[^:/\"]+):([0-9]+) ]]; then
    tls_host=${BASH_REMATCH[1]} tls_port=${BASH_REMATCH[2]}
    case $tls_host in
    127.* | localhost | "[::1]") ;;
    *)
        subnet=""
        if [[ $FIREWALL == lan ]] && ! subnet=$(lan_subnet); then
            WARNINGS+=("firewall: no local subnet found (no default route): open TCP port $tls_port by hand, or give --firewall any")
            FIREWALL=none
        fi
        tool=$(firewall_tool)
        fw_zone=""
        if [[ $tool == firewalld ]]; then
            fw_zone=${FW_ZONE:-$(lan_zone)}
        elif [[ -n $FW_ZONE ]]; then
            WARNINGS+=("--firewall-zone $FW_ZONE: zones are firewalld's; ignored with $tool")
        fi
        at=${fw_zone:+@$fw_zone}
        case $FIREWALL/$tool in
        off/*) FW_SAY="not managed (--firewall off): open TCP port $tls_port to the PCs and nodes yourself" ;;
        none/*) ;;
        lan/firewalld)
            WANT_FW="firewalld rich-rule$at rule family=\"ipv4\" source address=\"$subnet\" port port=\"$tls_port\" protocol=\"tcp\" accept"
            ;;
        any/firewalld) WANT_FW="firewalld port$at $tls_port/tcp" ;;
        lan/ufw) WANT_FW="ufw rule allow from $subnet to any port $tls_port proto tcp" ;;
        any/ufw) WANT_FW="ufw rule allow $tls_port/tcp" ;;
        lan/none) FW_SAY="no firewalld or ufw found: open TCP port $tls_port to $subnet" ;;
        any/none) FW_SAY="no firewalld or ufw found: open TCP port $tls_port" ;;
        esac
        ;;
    esac
fi

# --- Report, then stop on a problem or without root -----------------------

for p in ${PROBLEMS[@]+"${PROBLEMS[@]}"}; do echo "problem: $p"; done
for w in ${WARNINGS[@]+"${WARNINGS[@]}"}; do echo "warning: $w"; done
((${#PROBLEMS[@]} == 0)) || die "${#PROBLEMS[@]} check(s) failed: nothing written"
if ((!DRY_RUN && NEEDS_ROOT)) && [[ $EUID_NOW != 0 ]]; then
    die "mode $MODE writes under /etc: run setup as root (with sudo), or pick --mode user-unit"
fi

# --- The library root, given to the service's user ------------------------

case $ROOT_ACTION in
create)
    echo "${VERB}create $LIBRARY_ROOT, owned by $SVC_USER:$SVC_GROUP (Helios's own folder)"
    ((DRY_RUN)) || { mkdir -p "$LIBRARY_ROOT" && chown "$SVC_UID:$SVC_GID" "$LIBRARY_ROOT"; }
    ;;
chown)
    echo "${VERB}chown $SVC_USER:$SVC_GROUP $LIBRARY_ROOT (empty: Helios's own folder)"
    ((DRY_RUN)) || chown "$SVC_UID:$SVC_GID" "$LIBRARY_ROOT"
    ;;
esac

# --- The files ------------------------------------------------------------

render_config() {
    local f s path import class quota preferred
    echo "# Written by helios-node-setup; run it again to change it."
    echo "library_root = $(toml_str "$LIBRARY_ROOT")"
    [[ -z $LISTEN ]] || echo "listen = $(toml_str "$LISTEN")"
    for f in ${FOLDERS[@]+"${FOLDERS[@]}"}; do
        IFS=$SEP read -r path import <<<"$f"
        printf '\n[[folders]]\npath = %s\n' "$(toml_str "$path")"
        [[ $import == in-place ]] || echo "import = $(toml_str "$import")"
    done
    if [[ -n $WAS_CONFIG ]]; then
        s=$(section "$WAS_CONFIG" scan)
        [[ -z $s ]] || printf '\n%s\n' "$s"
    fi
    for s in ${SUPPORTS[@]+"${SUPPORTS[@]}"}; do
        IFS=$SEP read -r path _ class quota preferred <<<"$s"
        printf '\n[[folders]]\npath = %s\nstorage = true\nclass = "%s"\n' "$(toml_str "$path")" "$class"
        [[ -z $quota ]] || echo "quota = \"$quota\""
        [[ $preferred != true ]] || echo "preferred = true"
    done
    if [[ -n $WAS_CONFIG ]]; then
        s=$(section "$WAS_CONFIG" settings)
        [[ -z $s ]] || printf '\n%s\n' "$s"
    fi
}

write_paths() {
    local s out=$LIBRARY_ROOT
    for s in ${SUPPORTS[@]+"${SUPPORTS[@]}"}; do out="$out ${s%%"$SEP"*}"; done
    printf '%s\n' "$out"
}

render_user_dropin() {
    printf '# Written by helios-node-setup --mode %s.\n[Service]\nUser=%s\nGroup=%s\nReadWritePaths=%s\n' \
        "$MODE" "$SVC_USER" "$SVC_GROUP" "$(write_paths)"
}

render_paths_dropin() {
    printf '# Written by helios-node-setup --mode system.\n[Service]\nReadWritePaths=%s\n' "$(write_paths)"
}

render_user_unit() {
    cat <<EOF
# Written by helios-node-setup --mode user-unit.
[Unit]
Description=Helios headless node
Documentation=https://github.com/quazardous/helios/blob/main/docs/cli.md
After=network-online.target

[Service]
Type=simple
ExecStart=$NODE --config $CONFIG
Restart=on-failure
RestartSec=10s
Nice=10
IOSchedulingClass=idle

[Install]
WantedBy=default.target
EOF
}

show() {
    echo "${VERB}write $1:"
    local line
    while IFS= read -r line; do printf '  | %s\n' "$line"; done <<<"$2"
}

# put FILE CONTENT: writes FILE unless it already holds CONTENT.
put() {
    local file=$1 content=$2
    if [[ -f $file && "$(cat "$file")" == "$content" ]]; then
        echo "unchanged: $file"
        return 1
    fi
    show "$file" "$content"
    CHANGED=1
    if ((!DRY_RUN)); then
        mkdir -p "$(dirname "$file")"
        printf '%s\n' "$content" >"$file"
        chmod 644 "$file"
    fi
}

# validate FILE: the node reads it as it will at start, as the service's
# user when setup can run as them (a config the service cannot read fails
# here, not in a restart loop), else as the caller.
validate() {
    local out rc=0
    out=$(as_service "$NODE" --print-config --config "$1" 2>&1) || rc=$?
    if ((rc == 2)) && [[ -z $out ]]; then
        rc=0
        out=$("$NODE" --print-config --config "$1" 2>&1) || rc=$?
    fi
    if ((rc)); then
        printf '%s\n' "$out" >&2
        return 1
    fi
}

# config_rights: the system config and its folder readable by the
# service's group (root keeps writing them): the package ships them to the
# `helios` group, which a user mode does not run in.
config_rights() {
    [[ $MODE != user-unit && -n $SVC_GID ]] || return 0
    local dir path want=()
    dir=$(dirname "$CONFIG")
    for path in "$dir" "$CONFIG"; do
        [[ -e $path ]] || continue
        [[ "$(stat -c %g "$path")" == "$SVC_GID" ]] || want+=("$path")
    done
    ((${#want[@]})) || return 0
    if ((!DRY_RUN)) && [[ $(id -u) != 0 ]]; then
        HINTS+=("rights: chgrp ${SVC_GROUP:-$SVC_GID} ${want[*]} (as root), so the service can read its config")
        return 0
    fi
    echo "${VERB}rights: ${want[*]} to group ${SVC_GROUP:-$SVC_GID} (read only for it)"
    CHANGED=1
    ((DRY_RUN)) && return 0
    chgrp "$SVC_GID" "${want[@]}"
    chmod 0750 "$dir"
    chmod 0640 "$CONFIG"
}

content=$(render_config)
if [[ -f $CONFIG && "$(cat "$CONFIG")" == "$content" ]]; then
    echo "unchanged: $CONFIG"
    config_rights
elif ((DRY_RUN)); then
    show "$CONFIG" "$content"
    CHANGED=1
    config_rights
    tmp=$(mktemp "${TMPDIR:-/tmp}/helios-node-setup.XXXXXX.toml")
    printf '%s\n' "$content" >"$tmp"
    if validate "$tmp"; then
        echo "checked: $NODE --print-config reads it"
    else
        rm -f "$tmp"
        die "helios-node refuses this config (above): nothing written"
    fi
    rm -f "$tmp"
else
    backup=""
    if [[ -f $CONFIG ]]; then
        backup=$(mktemp "$CONFIG.setup.XXXXXX")
        cp -p "$CONFIG" "$backup"
    fi
    put "$CONFIG" "$content" || true
    config_rights
    if validate "$CONFIG"; then
        echo "checked: $NODE --print-config reads it"
        [[ -z $backup ]] || rm -f "$backup"
    else
        if [[ -n $backup ]]; then
            mv -f "$backup" "$CONFIG"
            echo "restored the previous $CONFIG"
        else
            rm -f "$CONFIG"
        fi
        die "helios-node refuses this config (above): stopped before the unit"
    fi
fi

case $MODE in
system)
    put "$PATHS_CONF" "$(render_paths_dropin)" && UNIT_CHANGED=1
    drop "$USER_CONF"
    ;;
user:*)
    put "$USER_CONF" "$(render_user_dropin)" && UNIT_CHANGED=1
    drop "$PATHS_CONF"
    ;;
user-unit)
    put "$USER_UNIT" "$(render_user_unit)" && UNIT_CHANGED=1
    ;;
esac
((CHANGED)) || echo "files: already as planned"

# --- The firewall, with --enable -----------------------------------------

# Setup opens the tls:// port only with --enable and as root (the system
# modes); else it says the command. A rule it added before and no longer
# wants (the port changed, --firewall off) is taken back.
if [[ $MODE != user-unit ]] && ((ENABLE)); then
    keep_fw=""
    if [[ -n $WAS_FW && $WAS_FW != "$WANT_FW" ]]; then
        if fw_do query "$WAS_FW"; then
            fw_apply remove "$WAS_FW"
            fw_reload "$WAS_FW"
        fi
    fi
    if [[ -n $WANT_FW ]]; then
        if fw_do query "$WANT_FW"; then
            echo "firewall: already open: $(fw_shown add "$WANT_FW")"
            # Recorded only when setup added it: one there before is not its.
            [[ $WAS_FW != "$WANT_FW" ]] || keep_fw=$WANT_FW
        else
            fw_apply add "$WANT_FW"
            fw_reload "$WANT_FW"
            keep_fw=$WANT_FW
        fi
    fi
    write_state "$MODE" "$keep_fw"
elif [[ -n $WANT_FW ]] && ! fw_do query "$WANT_FW" 2>/dev/null; then
    if [[ $MODE == user-unit ]]; then
        HINTS+=("firewall: as root, run: $(fw_shown add "$WANT_FW")")
    else
        HINTS+=("firewall: with --enable, setup runs: $(fw_shown add "$WANT_FW")")
    fi
fi
[[ -z $FW_SAY ]] || HINTS+=("firewall: $FW_SAY")

# --- The commands ---------------------------------------------------------

if [[ $MODE == user-unit ]]; then
    sctl=(systemctl --user)
    user_flag=" --user"
    sudo=""
else
    sctl=(systemctl)
    user_flag=""
    sudo="sudo "
fi
# The service's state before: a node that runs, starts or keeps failing
# is restarted with --enable when something changed or it is not up, so
# it runs this setup (unless --no-restart).
was_state=""
((!ENABLE || DRY_RUN)) || was_state=$("${sctl[@]}" is-active "$SERVICE" 2>/dev/null || true)
((!UNIT_CHANGED)) || run "${sctl[@]}" daemon-reload
[[ $MODE != user-unit ]] || run loginctl enable-linger "$SVC_USER"
((!ENABLE)) || run "${sctl[@]}" enable --now "$SERVICE"
restart=0
if ((ENABLE)); then
    case $was_state in
    active) ((!CHANGED && !UNIT_CHANGED)) || restart=1 ;;
    activating | reloading | failed | deactivating) restart=1 ;;
    esac
fi
if ((ENABLE && DRY_RUN && !NO_RESTART)); then
    echo "${VERB}run: ${sctl[*]} restart $SERVICE, if it runs or keeps failing and something changed"
elif ((restart && !NO_RESTART)); then
    run "${sctl[@]}" restart "$SERVICE"
elif ((restart)); then
    HINTS+=("restart: systemctl$user_flag restart $SERVICE, to run this setup (--no-restart left it)")
fi
if ((!ENABLE)); then
    HINTS+=("start: systemctl$user_flag enable --now $SERVICE (or restart it, if it runs)")
fi
for h in ${HINTS[@]+"${HINTS[@]}"}; do echo "hint: $h"; done

# --- Enrolment ------------------------------------------------------------

# The PC adds the node from a one-time enrolment file the node writes, as
# the service's user (the file is readable by that user only). A running
# node writes it (nodes.enrolment.create, through `helios run`, which
# finds the node by the vault's rendezvous file); a stopped one through
# `helios-node enrol`, which refuses a vault a running node holds.
VAULT="$LIBRARY_ROOT/library.helios"
ENROL_OUT="$LIBRARY_ROOT/node.enrol"
HOST_NAME=$(uname -n)
HOST_NAME=${HOST_NAME%%.*}
as_user=""
[[ $MODE == user-unit ]] || as_user="sudo -u $SVC_USER "
CLI=${HELIOS_CLI:-}
if [[ -z $CLI ]]; then
    here=$(dirname "$(readlink -f "$0")")
    if [[ -x $here/helios ]]; then CLI=$here/helios; else CLI=$(command -v helios || true); fi
fi
if ((ENABLE)); then
    echo "next: once the node runs, write its enrolment file: sudo $0 --enrol"
    echo "  (by hand, as $SVC_USER:)"
    if [[ -n $CLI ]]; then
        echo "  ${as_user}$CLI run nodes.enrolment.create --vault $VAULT --json '{\"out\": \"$ENROL_OUT\", \"name\": \"$HOST_NAME\"}'"
        echo "  or, with the node stopped:"
    fi
    echo "  ${sudo}systemctl$user_flag stop $SERVICE"
    echo "  ${as_user}$NODE --vault $VAULT enrol --out $ENROL_OUT --name $HOST_NAME"
    echo "  ${sudo}systemctl$user_flag start $SERVICE"
    echo "then on the PC: copy $ENROL_OUT over and open it (File, Add a node..., or drop it on Helios); it is valid 24 hours, for one use"
else
    echo "next: run again with --enable to start the node; setup then says how to enrol it"
fi
