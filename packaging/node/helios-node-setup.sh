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
# port, the firewall, the unit), writes the config, checks it with
# `helios-node --print-config`, then the unit or drop-in, and reloads
# systemd. Scanned folders are only read: setup never touches a photo.
#
# Testing: HELIOS_SETUP_ROOT prefixes every system path (/etc, /usr/lib,
# /etc/passwd, /etc/group); under it, HELIOS_SETUP_EUID stands for the
# effective user id. packaging/node/test-setup.sh uses both.

set -euo pipefail

readonly SERVICE=helios-node.service
readonly SYSTEM_USER=helios
readonly LOW_SPACE=1000000000
# The field separator of the folder and support records: not whitespace,
# so an empty field (no quota) stays a field.
readonly SEP=$'\x1f'
readonly USAGE="usage: helios-node-setup [--mode system|user:NAME|user-unit] [--library-root DIR] [--scan DIR]... [--support DIR:CLASS[:QUOTA]]... [--listen ADDRESS] [--enable] [--dry-run]"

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

# A support's fields, tab separated: path, role, class, quota, preferred.
parse_support() {
    local text=$1 path class quota=""
    local shape="--support '$text': DIR:CLASS[:QUOTA], such as /mnt/backup:protected:2TB"
    [[ $text == *:* ]] || usage_error "$shape"
    local last=${text##*:} head=${text%:*}
    local classes="temporary, unsafe, normal or protected"
    if is_class "$last"; then
        path=$head class=$last
    else
        # DIR:WORD with WORD no class: an unknown class, not a quota.
        [[ $head == *:* ]] || usage_error "--support '$text': unknown class '$last': $classes"
        quota=$last class=${head##*:} path=${head%:*}
        is_class "$class" || usage_error "--support '$text': unknown class '$class': $classes"
        [[ $quota =~ ^[0-9]+(\.[0-9]+)?\ *([KMGTPkmgtp][Ii]?[Bb]?|[Bb])?$ ]] ||
            usage_error "--support '$text': bad quota '$quota': a size such as 500GB or 2TB"
    fi
    [[ -n $path ]] || usage_error "--support '$text': the folder comes first"
    printf '%s%sbackup%s%s%s%s%sfalse\n' "$(absolute "$path")" "$SEP" "$SEP" "$class" "$SEP" "$quota" "$SEP"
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
#   root PATH | listen ADDR | folder PATH IMPORT | support PATH ROLE CLASS QUOTA PREFERRED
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
        if (sec == "folders" && f["path"] != "")
            print "folder" t f["path"] t (f["import"] == "" ? "in-place" : f["import"])
        if (sec == "supports" && f["path"] != "")
            print "support" t f["path"] t (f["role"] == "" ? "backup" : f["role"]) t \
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

MODE="" LIBRARY_ROOT="" LISTEN="" ENABLE=0 DRY_RUN=0
LISTEN_SET=0
FOLDERS=() SUPPORTS=()
while (($#)); do
    arg=$1
    shift
    case $arg in
    --mode) need $#; MODE=$1; shift ;;
    --library-root) need $#; LIBRARY_ROOT=$(absolute "$1"); shift ;;
    --scan) need $#; FOLDERS+=("$(absolute "$1")${SEP}in-place"); shift ;;
    --support) need $#; SUPPORTS+=("$(parse_support "$1")"); shift ;;
    --listen) need $#; LISTEN=$1; LISTEN_SET=1; shift ;;
    --enable) ENABLE=1 ;;
    --dry-run) DRY_RUN=1 ;;
    -h | --help) echo "$USAGE"; exit 0 ;;
    *) usage_error "unknown flag '$arg'" ;;
    esac
done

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
    local question=$1 default=$2 answer
    read -r -p "$question [$default]: " answer
    printf '%s\n' "${answer:-$default}"
}

if [[ -t 0 ]]; then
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
    if ((${#SUPPORTS[@]} == 0)); then
        was=""
        for s in "${WAS_SUPPORTS[@]}"; do
            IFS=$SEP read -r sp _ sc sq _ <<<"$s"
            was="$was $sp:$sc${sq:+:$sq}"
        done
        for s in $(ask "backup supports DIR:CLASS[:QUOTA] (space separated)" "${was# }"); do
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
((${#SUPPORTS[@]})) || SUPPORTS=(${WAS_SUPPORTS[@]+"${WAS_SUPPORTS[@]}"})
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
    echo "support: $sp class $sc${sq:+ quota $sq}"
done
[[ -z $LISTEN ]] || echo "listen: $LISTEN"

# --- The service's user ---------------------------------------------------

case $MODE in
system) SVC_USER=$SYSTEM_USER ;;
user:*) SVC_USER=${MODE#user:} ;;
user-unit) SVC_USER=$(id -un) ;;
esac
SVC_LINE=$(passwd_line "$SVC_USER")
SVC_UID="" SVC_GROUP=""
if [[ -z $SVC_LINE ]]; then
    problem "no such user: $SVC_USER"
    if [[ $MODE == system ]]; then
        fix "install the helios-node package (it creates the user)"
    else
        fix "check the name, or pick another mode"
    fi
else
    SVC_UID=$(cut -d: -f3 <<<"$SVC_LINE")
    SVC_GROUP=$(group_name "$(cut -d: -f4 <<<"$SVC_LINE")")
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

# check_right PATH read|write
check_right() {
    local path=$1 want=$2 target flag verb rc=0 up
    target=$(nearest_existing "$path")
    if [[ $want == read ]]; then flag=-r verb=read; else flag=-w verb=write; fi
    as_service test "$flag" "$target" -a -x "$target" || rc=$?
    if ((rc == 2)); then
        WARNINGS+=("cannot check $SVC_USER's rights on $target without root: run setup as root")
        return
    fi
    ((rc != 0)) || return 0
    problem "$SVC_USER: cannot $verb $target"
    if [[ $want == write && ! -e $path ]]; then
        fix "install -d -o $SVC_USER -g $SVC_GROUP $path"
        return
    fi
    local perm=rX
    [[ $want == read ]] || perm=rwX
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
    check_right "$LIBRARY_ROOT" write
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
        WARNINGS+=("support $sp: quota $sq but $(human "$free") free")
    fi
done

# --- The port and the firewall --------------------------------------------

if [[ $LISTEN =~ ^(tcp|tls)://(.+):([0-9]+)$ ]]; then
    port=${BASH_REMATCH[3]}
    if [[ -n $(ss -ltnH "sport = :$port" 2>/dev/null) ]]; then
        WARNINGS+=("port $port is in use (by a running helios-node, or another service)")
    fi
    if PATH="$PATH:/usr/sbin:/sbin" command -v firewall-cmd >/dev/null; then
        HINTS+=("firewall: firewall-cmd --permanent --add-port=$port/tcp && firewall-cmd --reload")
    elif PATH="$PATH:/usr/sbin:/sbin" command -v ufw >/dev/null; then
        HINTS+=("firewall: ufw allow $port/tcp")
    fi
fi

# --- Report, then stop on a problem or without root -----------------------

for p in ${PROBLEMS[@]+"${PROBLEMS[@]}"}; do echo "problem: $p"; done
for w in ${WARNINGS[@]+"${WARNINGS[@]}"}; do echo "warning: $w"; done
((${#PROBLEMS[@]} == 0)) || die "${#PROBLEMS[@]} check(s) failed: nothing written"
if ((!DRY_RUN && NEEDS_ROOT)) && [[ $EUID_NOW != 0 ]]; then
    die "mode $MODE writes under /etc: run setup as root (with sudo), or pick --mode user-unit"
fi

# --- The files ------------------------------------------------------------

render_config() {
    local f s path import role class quota preferred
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
        IFS=$SEP read -r path role class quota preferred <<<"$s"
        printf '\n[[supports]]\npath = %s\nrole = "%s"\nclass = "%s"\n' "$(toml_str "$path")" "$role" "$class"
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

VERB=""
((!DRY_RUN)) || VERB="would "
CHANGED=0 UNIT_CHANGED=0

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

drop() {
    [[ -f $1 ]] || return 0
    echo "${VERB}remove $1"
    CHANGED=1 UNIT_CHANGED=1
    ((DRY_RUN)) || rm -f "$1"
}

# validate FILE: the node reads it as it will at start.
validate() {
    local out
    if ! out=$("$NODE" --print-config --config "$1" 2>&1); then
        printf '%s\n' "$out" >&2
        return 1
    fi
}

content=$(render_config)
if [[ -f $CONFIG && "$(cat "$CONFIG")" == "$content" ]]; then
    echo "unchanged: $CONFIG"
elif ((DRY_RUN)); then
    show "$CONFIG" "$content"
    CHANGED=1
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

# --- The commands ---------------------------------------------------------

run() {
    echo "${VERB}run: $*"
    ((DRY_RUN)) || "$@"
}

if [[ $MODE == user-unit ]]; then
    ((!UNIT_CHANGED)) || run systemctl --user daemon-reload
    run loginctl enable-linger "$SVC_USER"
    ((!ENABLE)) || run systemctl --user enable --now "$SERVICE"
    user_flag=" --user"
else
    ((!UNIT_CHANGED)) || run systemctl daemon-reload
    ((!ENABLE)) || run systemctl enable --now "$SERVICE"
    user_flag=""
fi
if ((!ENABLE)); then
    HINTS+=("start: systemctl$user_flag enable --now $SERVICE (or restart it, if it runs)")
elif ((CHANGED)); then
    HINTS+=("restart: systemctl$user_flag restart $SERVICE, if it already ran")
fi
for h in ${HINTS[@]+"${HINTS[@]}"}; do echo "hint: $h"; done

# --- Enrolment ------------------------------------------------------------

VAULT="$LIBRARY_ROOT/library.helios"
ENROL_OUT="$LIBRARY_ROOT/node.enrol"
pc_step="then on the PC: copy the file over and open it (File, Add a node..., or drop it on Helios)"
enrol_says=$("$NODE" enrol 2>&1 || true)
if [[ $enrol_says == *"missing --out"* ]]; then
    enrol=("$NODE" --vault "$VAULT" enrol --out "$ENROL_OUT")
    if ((DRY_RUN)) || [[ ! -f $VAULT ]] || ((ENABLE)); then
        # No vault yet, or the started node holds it: it is a step for later.
        echo "next: once the node has started and is stopped, run: ${enrol[*]}"
        echo "      (or ask the running node: nodes.enrolment.create); $pc_step"
    elif as_service "${enrol[@]}"; then
        echo "next: enrolment file written: $ENROL_OUT; $pc_step"
    else
        echo "next: the enrolment above failed; run it again: ${enrol[*]}"
    fi
else
    echo "next: start the node, then add it from the desktop (Storage, Nodes, \"Add a node\")"
fi
