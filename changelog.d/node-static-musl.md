kind: added

The headless node for appliance NASes (Synology, QNAP, Unraid…) whose glibc is too old for the Linux packages: each release ships `helios-node` and `helios` static (musl) for x86_64 and aarch64, as `helios-node-X.Y.Z-linux-{x86_64,aarch64}-musl.tar.gz`, and as a multi-arch Docker image, `ghcr.io/quazardous/helios-node:X.Y.Z`, running as a non-root user with the library, the socket and the supports as volumes and a health check. `helios-node --version` says its version. See docs/cli.md, "Appliance NAS".
