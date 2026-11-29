kind: internal

A bench box job on an unchanged commit no longer rebuilds helios-i18n, helios-gui, helios-rack and helios-storage-ui: helios-i18n's build script watches each catalogue file instead of their directories, and helios-gui's watches the commit the job passes as `HELIOS_GIT_SHA` instead of git's files, which a fresh clone always makes new.
