# Installing a headless node on a NAS

A NAS or a home server runs Helios's node with no window: `helios-node`
holds the photo library, imports folders, keeps backup copies on its
supports and serves the library to the Helios desktops paired with it.
This page installs it from the `helios-node` package on a Linux NAS (an
x86_64 machine with systemd), with no Rust toolchain and no GPU.

## What the package holds

The `.rpm` (Fedora, RHEL / Rocky / Alma 10) and the `.deb` (Debian 12,
Ubuntu 22.04 and later) are built from one nfpm config
(`packaging/node/nfpm.yaml`):

| Path | What |
|---|---|
| `/usr/bin/helios-node` | the headless node |
| `/usr/bin/helios` | the command line (see [cli.md](cli.md)) |
| `/usr/lib/systemd/system/helios-node.service` | the service, installed **disabled** |
| `/usr/lib/sysusers.d/helios-node.conf` | the `helios` system user the service runs as |
| `/etc/helios/node.toml` | the example config, `root:helios`, mode `0640`, kept on upgrade |
| `/var/lib/helios` | the `helios` user's folder, the example's library root |

- The programs link only the C library and `libgcc_s`: no GPU, no
  display library. The processing modules run on the CPU.
- They need glibc 2.35 or newer. RHEL 9 and its rebuilds (glibc 2.34)
  refuse the `.rpm` with a dependency error.
- The package conflicts with the desktop package `helios`, which ships
  its own `/usr/bin/helios` and `helios-node`.
- Removing it stops and disables the service; the library, the config and
  the `helios` user stay.

## Install

Both packages are attached to each GitHub Release.

```bash
sudo dnf install ./helios-node-VERSION-1.x86_64.rpm     # Fedora, Rocky, Alma
sudo apt install ./helios-node_VERSION_amd64.deb        # Debian, Ubuntu
```

## Edit the config

`/etc/helios/node.toml` starts with a library root under
`/var/lib/helios` and every other key commented. Every key and its flag
are in [cli.md](cli.md#running-a-headless-node-from-a-config-file).

```toml
library_root = "/srv/photos/library"

[[folders]]
path = "/srv/photos/archive"   # imported in place, never written

[[folders]]
path = "/srv/photos/incoming"
import = "copy"                # copied into the library root

[[supports]]
path = "/mnt/backup"
role = "backup"
class = "protected"
```

- Each folder the node **writes** to (the library root, every support)
  must be writable by the `helios` user and listed in the service's
  `ReadWritePaths`: the unit runs with `ProtectSystem=strict`, so the
  rest of the system is read only to it.

  ```bash
  sudo chown -R helios:helios /srv/photos/library /mnt/backup
  sudo systemctl edit helios-node
  # [Service]
  # ReadWritePaths=/srv/photos/library /mnt/backup
  ```

- Declared folders (`[[folders]]`) are only read, even with
  `import = "copy"`: they need to be readable by `helios`.
- Check the result before starting it: each value is printed with where
  it came from.

  ```bash
  sudo -u helios helios-node --config /etc/helios/node.toml --print-config
  ```

## Enable the service

```bash
sudo systemctl enable --now helios-node
systemctl status helios-node
journalctl -u helios-node -f
```

The unit restarts the node when it fails, and runs it at `Nice=10` with
the idle I/O class, so the NAS serves its files first.

## Pair it from the PC

The node listens on a Unix socket under its library root (`node.sock`)
unless `listen` names another place. From the PC, a desktop reaches it
over SSH (the NAS's SSH server, with a key for an account that may use
the socket): the desktop's Nodes page asks the node for a pairing code
(`nodes.pairing`) and adds it with that code (`nodes.add`), the NAS then
listed among the known nodes. Pairing comes with the node link over SSH;
until it is in, run the command line on the NAS itself
(`helios commands --vault /var/lib/helios/library/library.helios`, as
the `helios` user).

## TLS port and firewall

A node reached without SSH will listen on TLS, `listen =
"tls://0.0.0.0:7879"`, the node's certificate pinned by the desktop at
pairing. Open that port to the local network only:

```bash
sudo firewall-cmd --permanent --add-rich-rule='rule family=ipv4 source address=192.168.1.0/24 port port=7879 protocol=tcp accept'
sudo firewall-cmd --reload
```

This release refuses `tls://` with a clear message (TLS listening comes
with the TLS transport); use SSH until then. `tcp://` takes a loopback
address only.

## Docker

No image is published yet. The programs need only glibc 2.35: a
`debian:12-slim` base with the `.deb` installed, the library root and the
supports mounted as volumes, runs the same node.

## Not in this release yet

- `listen = "tls://…"` (see above).
- Pairing from the desktop (`nodes.pairing`, `nodes.add`).
- Thumbnails made on the node from the embedded previews after each
  import.

## How the package is built and tested

- The release workflow builds `helios-node` and `helios` on Ubuntu 22.04
  (glibc 2.35, the packages' floor), and `packaging/node/release.sh`
  makes the `.rpm` and `.deb` from them: stripped, refused if either links
  a GPU or display library, then `packages.sh`, which refuses programs
  needing a glibc above the floor.
- `packaging/node/smoke-containers.sh VERSION PKG_DIR LOG_DIR`, in the
  release's smoke job (docker and network), first checks the `.rpm`
  requires `glibc >= 2.35` and `libc.so.6(GLIBC_2.35)(64bit)`, then
  installs each in a clean container: the `.rpm` on Fedora 42
  and Rocky Linux 10, the `.deb` on Debian 12, where the layout is
  checked, the example config printed, and a node started as `helios` on
  a fresh library root imports a folder of three pictures and stops on
  SIGTERM; and the `.rpm` on Rocky Linux 9, which must refuse it.
- The bench box's `node-files` job checks the package's own files on any
  branch without building a package: the unit, the sysusers file,
  `nfpm.yaml`, and the example config read by the branch's `helios-node`
  (`packaging/node/check-files.sh`). The box's image has a newer glibc
  than the floor, so the packages are built only by the release.
