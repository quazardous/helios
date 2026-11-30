kind: added

Linux: each release ships `.deb` (Debian 12, Ubuntu 22.04 and later) and `.rpm` (Fedora, RHEL 10 and its rebuilds) packages in three that install side by side: `helios-cli` (the `helios` command), `helios` (the desktop, in `/opt/helios`, with `helios-gui` on the PATH and Helios in the desktop's menu) and `helios-node` (the headless node). The desktop and the node each require `helios-cli` of the same version; upgrading the 0.94.0 `helios-node`, which held `/usr/bin/helios` itself, hands the command over to `helios-cli`. All need glibc 2.35.
