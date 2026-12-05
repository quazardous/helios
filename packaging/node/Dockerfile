# The headless Helios node as a container image, for appliance NASes
# (Synology, QNAP, Unraid...) and servers: the static (musl) `helios-node`
# and `helios` of a release, on a base with no libc to depend on.
#
# Multi-arch through buildx: the context holds the binaries already built
# (docs/cli.md, "Appliance NAS"), one folder per Docker architecture:
#
#   ctx/amd64/helios-node  ctx/amd64/helios
#   ctx/arm64/helios-node  ctx/arm64/helios
#
#   docker buildx build --platform linux/amd64,linux/arm64 \
#     -f packaging/node/Dockerfile -t helios-node:X.Y.Z ctx
#
# Nothing is compiled here: the image carries exactly the binaries the
# release tarballs carry.

# Only to lay out the folders the node writes to, owned by its user: the
# final base has no shell to make them.
FROM --platform=$BUILDPLATFORM alpine:3.22 AS layout
RUN mkdir -p /out/library /out/run/helios /out/etc/helios /out/supports \
  && chown -R 65532:65532 /out/library /out/run/helios /out/supports

# distroless/static: CA certificates, tzdata, /etc/passwd with the
# `nonroot` user (65532), no libc, no shell.
FROM gcr.io/distroless/static-debian12:nonroot
ARG TARGETARCH
ARG VERSION=dev
LABEL org.opencontainers.image.title="helios-node" \
  org.opencontainers.image.description="The headless Helios node: a photo library served from a NAS or a server" \
  org.opencontainers.image.source="https://github.com/quazardous/helios" \
  org.opencontainers.image.licenses="GPL-3.0-or-later" \
  org.opencontainers.image.version="$VERSION"

COPY --from=layout --chown=65532:65532 /out/ /
COPY --chmod=0755 $TARGETARCH/helios-node $TARGETARCH/helios /usr/local/bin/

# The library (the vault and what imports copy in), the node's socket, and
# the storage folders (scanned, copies filed there) mounted under /supports/NAME. Photo folders
# the node only reads are mounted wherever node.toml says, read-only.
VOLUME ["/library", "/run/helios", "/supports"]

# `helios inspect` (the health check, `docker exec`) finds the node's
# socket here; node.toml keeps `listen = "/run/helios/node.sock"`.
ENV HELIOS_SOCKET=/run/helios/node.sock
# The package the node runs from, so it says how to update it (a new
# image, crates/helios-update).
ENV HELIOS_PACKAGE=container

USER 65532:65532
WORKDIR /library

# The node's endpoint is its Unix socket (/run/helios/node.sock); TCP is
# served on loopback only, so the image exposes no port.

# Healthy when the node answers its state on its socket.
HEALTHCHECK --interval=60s --timeout=10s --start-period=30s --retries=3 \
  CMD ["/usr/local/bin/helios", "inspect", "state"]

# The config at /etc/helios/node.toml (mounted read-only); any flag given
# to `docker run` replaces this default, as `--library-root /library
# --listen /run/helios/node.sock --folder /photos`.
ENTRYPOINT ["/usr/local/bin/helios-node"]
CMD ["--config", "/etc/helios/node.toml"]
