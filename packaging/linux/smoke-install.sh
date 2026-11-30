#!/usr/bin/env bash
# Installs Helios's Linux packages in a clean distribution container, as a
# user gets them, then checks and removes them; run as root by
# packaging/linux/smoke-containers.sh:
#
#   packaging/linux/smoke-install.sh VERSION PACKAGE... -- PICTURE...
#   packaging/linux/smoke-install.sh --upgrade-from OLD VERSION helios-node -- PICTURE...
#   packaging/linux/smoke-install.sh --refused VERSION PACKAGE...
#
# /pkg holds the packages of VERSION: helios-cli, helios (the desktop) and
# helios-node, as .deb and .rpm. They are put in a local apt or dnf
# repository, and each PACKAGE named (helios, helios-node or both) is
# installed by name, so the distribution's tool resolves every dependency,
# helios-cli at the same version included, which must come in unnamed.
# Then: the three packages at one version, /usr/bin/helios owned by
# helios-cli, the desktop's checks (packaging/linux/smoke-desktop.sh, on the
# first PICTURE) and the node's (packaging/node/smoke-node.sh, on all of
# them); removal, with none of their files left behind.
#
# --upgrade-from OLD first installs helios-node OLD from /old (the
# release's own file, whose package shipped /usr/bin/helios), then upgrades
# it from the repository: helios-cli must take the file over.
# --refused: the install of each PACKAGE, and of helios-cli, must fail on
# glibc (a system below the floor), installing nothing.
# On an .rpm system, each .rpm must first require glibc >= 2.35 and
# libc.so.6(GLIBC_2.35)(64bit).
set -euo pipefail

fail() {
  echo "FAIL: $*"
  exit 1
}

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
mode=install
old=""
case "${1:-}" in
  --refused)
    mode=refused
    shift
    ;;
  --upgrade-from)
    mode=upgrade
    old="$2"
    shift 2
    ;;
esac
version="$1"
shift
names=()
while [ $# -gt 0 ] && [ "$1" != -- ]; do
  names+=("$1")
  shift
done
[ $# -gt 0 ] && shift
pictures=("$@")
pkgversion="$(sh "$here/pkg-version.sh" "$version")"

echo "== system"
grep PRETTY_NAME /etc/os-release
echo "glibc $(getconf GNU_LIBC_VERSION)"
repo=/tmp/helios-repo
mkdir -p "$repo"
if command -v dnf >/dev/null; then
  kind=rpm
  for p in helios-cli helios helios-node; do cp "/pkg/$p-$version-1.x86_64.rpm" "$repo/"; done
  dnf install -y -q createrepo_c >/dev/null
  createrepo_c -q "$repo"
  cat >/etc/yum.repos.d/helios-local.repo <<REPO
[helios-local]
name=Helios packages under test
baseurl=file://$repo
gpgcheck=0
enabled=1
REPO
  install() { dnf install -y -q "$@"; }
  upgrade() { dnf upgrade -y -q "$@"; }
  remove() { dnf remove -y -q "$@"; }
  installed() { rpm -q "$1" >/dev/null 2>&1; }
  pkg_version() { rpm -q --qf '%{VERSION}-%{RELEASE}' "$1"; }
  owner() { rpm -qf --qf '%{NAME}' "$1"; }
  files() { rpm -ql "$1"; }
  old_file="/old/helios-node-$old-1.x86_64.rpm"
else
  kind=deb
  export DEBIAN_FRONTEND=noninteractive
  for p in helios-cli helios helios-node; do cp "/pkg/${p}_${version}_amd64.deb" "$repo/"; done
  apt-get update -q >/dev/null
  apt-get install -y -q apt-utils >/dev/null
  (cd "$repo" && apt-ftparchive packages . >Packages)
  echo "deb [trusted=yes] file:$repo ./" >/etc/apt/sources.list.d/helios-local.list
  apt-get update -q >/dev/null
  install() { apt-get install -y -q "$@"; }
  upgrade() { apt-get install -y -q "$@"; }
  remove() { apt-get purge -y -q "$@"; }
  installed() { [ "$(dpkg-query -W -f '${db:Status-Status}' "$1" 2>/dev/null)" = installed ]; }
  pkg_version() { dpkg-query -W -f '${Version}' "$1"; }
  owner() { dpkg -S "$1" | cut -d: -f1; }
  files() { dpkg -L "$1"; }
  old_file="/old/helios-node_${old}_amd64.deb"
fi

if [ "$kind" = rpm ]; then
  echo "== the .rpm's glibc requirements"
  for f in "$repo"/*.rpm; do
    rpm -qp --requires "$f" >/tmp/requires.txt
    # The floor by the glibc package's version (RHEL 9 backports GLIBC_2.35
    # symbols into its 2.34) and by the soname's symbol version.
    grep -qx 'glibc >= 2.35' /tmp/requires.txt || fail "$(basename "$f") does not require glibc >= 2.35"
    grep -qxF 'libc.so.6(GLIBC_2.35)(64bit)' /tmp/requires.txt ||
      fail "$(basename "$f") does not require libc.so.6(GLIBC_2.35)(64bit)"
    echo "$(basename "$f"): glibc >= 2.35, libc.so.6(GLIBC_2.35)(64bit)"
  done
fi

if [ "$mode" = refused ]; then
  for p in helios-cli "${names[@]}"; do
    echo "== install $p, which must be refused"
    if install "$p" >/tmp/install.log 2>&1; then
      cat /tmp/install.log
      fail "$p installed on a system below its glibc floor"
    fi
    cat /tmp/install.log
    grep -qi 'glibc\|libc6' /tmp/install.log || fail "$p refused, but not for glibc"
  done
  for p in helios-cli helios helios-node; do
    ! installed "$p" || fail "$p is installed"
  done
  [ ! -e /usr/bin/helios ] || fail "/usr/bin/helios was left behind"
  echo "packages refused as expected ($kind): glibc below the floor"
  exit 0
fi

# The node's scripts and checks need tools a minimal image may lack
# (useradd, runuser, setpriv, pkill).
for p in "${names[@]}"; do
  if [ "$p" = helios-node ]; then
    case "$kind" in
      rpm) dnf install -y -q shadow-utils util-linux procps-ng >/dev/null ;;
      deb) apt-get install -y -q passwd util-linux procps >/dev/null ;;
    esac
  fi
done

if [ "$mode" = upgrade ]; then
  echo "== install helios-node $old"
  install "$old_file"
  [ "$(owner /usr/bin/helios)" = helios-node ] || fail "helios-node $old does not own /usr/bin/helios"
  ! installed helios-cli || fail "helios-cli is installed before the upgrade"
  echo "== upgrade to $version"
  upgrade "${names[@]}"
else
  echo "== install ${names[*]}"
  install "${names[@]}"
fi

echo "== packages"
all=(helios-cli "${names[@]}")
for p in "${all[@]}"; do
  installed "$p" || fail "$p is not installed"
  v="$(pkg_version "$p")"
  echo "$p $v"
  [ "$v" = "$pkgversion" ] || fail "$p is at $v, not $pkgversion"
done
for p in helios helios-node; do
  case " ${names[*]} " in
    *" $p "*) ;;
    *) ! installed "$p" || fail "$p came in unasked" ;;
  esac
done
[ "$(owner /usr/bin/helios)" = helios-cli ] || fail "/usr/bin/helios is owned by $(owner /usr/bin/helios), not helios-cli"
helios --version | tee /tmp/helios-version.txt
grep -q '^helios [0-9]' /tmp/helios-version.txt || fail "helios --version"
: >/tmp/helios-files.txt
for p in "${all[@]}"; do files "$p" >>/tmp/helios-files.txt; done
echo "$(wc -l </tmp/helios-files.txt) paths installed"

for p in "${names[@]}"; do
  case "$p" in
    helios)
      echo "== the desktop"
      bash "$here/smoke-desktop.sh" "${pictures[0]}"
      ;;
    helios-node)
      echo "== the node"
      bash "$root/packaging/node/smoke-node.sh" "${pictures[@]}"
      ;;
  esac
done

echo "== remove"
remove "${names[@]}"
# dnf removes helios-cli with the last package that needed it; apt keeps it.
if installed helios-cli; then remove helios-cli; fi
for p in "${all[@]}"; do
  ! installed "$p" || fail "$p is still installed"
done
left=""
while IFS= read -r f; do
  case "$f" in
    # The node's config stays where the package manager keeps edited ones.
    /etc/helios | /etc/helios/*) continue ;;
  esac
  # Shared folders (/usr/bin, /usr/share/...) stay; anything else goes.
  if [ -L "$f" ] || { [ -e "$f" ] && [ ! -d "$f" ]; }; then left="$left $f"; fi
done </tmp/helios-files.txt
[ ! -e /opt/helios ] || left="$left /opt/helios"
[ -z "$left" ] || fail "left behind:$left"
echo "nothing left behind"
echo "package smoke test passed ($kind, $mode: ${names[*]})"
