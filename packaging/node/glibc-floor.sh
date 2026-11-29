#!/bin/sh
# Prints the newest GLIBC_x.y symbol version the programs given use: the
# oldest glibc they run on. packaging/node/packages.sh refuses programs
# above the packages' declared floor.
#
#   packaging/node/glibc-floor.sh PROGRAM...
set -eu
for p in "$@"; do objdump -T "$p"; done |
  grep -o 'GLIBC_[0-9][0-9.]*' | sed 's/^GLIBC_//' | sort -uV | tail -n1
