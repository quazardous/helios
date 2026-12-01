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
| `/usr/bin/helios-node-setup` | the setup helper |
| `/usr/lib/systemd/system/helios-node.service` | the service, installed **disabled** |
| `/usr/lib/sysusers.d/helios-node.conf` | the `helios` system user the service runs as |
| `/etc/helios/node.toml` | the example config, `root:helios`, mode `0640`, kept on upgrade |
| `/var/lib/helios` | the `helios` user's folder, the example's suggested library root |

- The programs link only the C library and `libgcc_s`: no GPU, no
  display library. The processing modules run on the CPU.
- They need glibc 2.35 or newer. RHEL 9 and its rebuilds (glibc 2.34)
  refuse the `.rpm` with a dependency error.
- The command line, `/usr/bin/helios` (see [cli.md](cli.md)), comes from
  the `helios-cli` package, which `helios-node` requires at the same
  version and the package manager installs with it. The desktop package
  `helios` requires it too: the node and the desktop install side by
  side.
- Upgrading from 0.94.0, whose `helios-node` shipped `/usr/bin/helios`
  itself, hands the file to `helios-cli` (the `.deb` replaces and breaks
  the older `helios-node`; the `.rpm` moves it in the upgrade's
  transaction).
- Removing it stops and disables the service; the library, the config and
  the `helios` user stay.

## Install

The packages are attached to each GitHub Release. Install `helios-node`
with `helios-cli` of the same version, in one command:

```bash
sudo dnf install ./helios-node-VERSION-1.x86_64.rpm ./helios-cli-VERSION-1.x86_64.rpm  # Fedora, Rocky, Alma
sudo apt install ./helios-node_VERSION_amd64.deb ./helios-cli_VERSION_amd64.deb        # Debian, Ubuntu
```

## Edit the config

`/etc/helios/node.toml` ships with every key commented, the library root
included: the node refuses to start until you choose one (see
[Choosing the library root](#choosing-the-library-root)). Set it in the
file, or in `/etc/helios/node.env`, which the service reads when it
exists:

```bash
echo 'HELIOS_LIBRARY_ROOT=/srv/photos/library' | sudo tee /etc/helios/node.env
```

Every key and its flag are in
[cli.md](cli.md#running-a-headless-node-from-a-config-file).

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

## Choosing the library root

The library root is the node's own folder. It holds:

- the catalogue (`library.helios`): every photo's record, its edits,
  tags, ratings, and the node's settings;
- the previews and thumbnails (`.helios/thumbs`);
- the node's identity: the certificate and key other nodes pinned when
  they paired with it (inside `library.helios`);
- its state: the socket (`node.sock`, unless `listen` says otherwise),
  the catalogue snapshots, and the photos a `copy` import brings in.

It does not hold the photos of the folders imported in place (they stay
in their declared folder, only read), nor the backup copies (they go to
the supports).

**How big.** Per 10,000 photos, about 0.5 GB: some 100–200 MB of
catalogue, 150–250 MB of thumbnails (256 px JPEGs), and the larger
1024 px previews, kept within a 2 GB cache whatever the library's size.
Count the photos a `copy` import brings in on top, at their own size.

**Where.** On the data array, next to the photos, not on the system
disk: the catalogue grows with the library, and a system disk is often
small and the first one replaced. Never inside a declared folder (or
holding one): a declared folder is only read, and the node refuses a
root there, so that a scan never imports Helios's own previews and a
cleanup of the photos never takes the catalogue with it. An empty or
missing folder is a new node, made on the first start; a folder that
already holds other files, another node's root or a desktop library is
refused with its reason. The folder must be writable by the `helios`
user and listed in the service's `ReadWritePaths`.

**Setting it.** One of, the first given wins:

1. `--library-root DIR` on the command line;
2. `HELIOS_LIBRARY_ROOT=DIR` in the environment (for the service:
   `/etc/helios/node.env`);
3. `library_root = "DIR"` in `/etc/helios/node.toml`.

`helios-node --print-config` says which one was used. With none, the
node exits with an error that lists these three ways, and systemd shows
the unit as failed.

**Moving it.** Stop the node, move the whole folder, point the source
at the new place, start it again:

```bash
sudo systemctl stop helios-node
sudo mv /var/lib/helios/library /srv/photos/library
echo 'HELIOS_LIBRARY_ROOT=/srv/photos/library' | sudo tee /etc/helios/node.env
sudo systemctl edit helios-node   # ReadWritePaths=/srv/photos/library
sudo systemctl start helios-node
```

The identity is in the folder, so it follows: the paired desktops and
nodes still know this node.

**A fresh root is a new node.** Pointing the node at an empty folder
makes a new catalogue and a new identity: the desktops and nodes paired
with the old one no longer recognise its certificate, and each must
enrol it again. Keep the root, and back it up, as you keep the photos.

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

Each release publishes the node's image, for linux/amd64 and linux/arm64,
as `ghcr.io/quazardous/helios-node:X.Y.Z` and `:latest`
(`packaging/node/Dockerfile`): the static (musl) `helios-node` and
`helios` on a distroless base, running as a non-root user. The library,
the node's socket and the supports are volumes (`/library`,
`/run/helios`, `/supports`); the config is read from
`/etc/helios/node.toml`, mounted read-only:

The library root is never implied: give it, as `library_root =
"/library"` in the mounted `node.toml` or `-e HELIOS_LIBRARY_ROOT=/library`:

```bash
docker run -d --name helios-node \
  -e HELIOS_LIBRARY_ROOT=/library \
  -v /srv/helios/node.toml:/etc/helios/node.toml:ro \
  -v /srv/helios/library:/library -v /srv/helios/run:/run/helios \
  -v /srv/photos:/photos:ro \
  ghcr.io/quazardous/helios-node:latest
```

Its health check runs `helios inspect state` on the node's socket.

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
  needing a glibc above the floor. `packaging/cli/packages.sh` makes
  `helios-cli` from the same `helios`.
- `packaging/linux/smoke-containers.sh VERSION PKG_DIR LOG_DIR`, in the
  release's smoke job (docker and network), puts the packages in a local
  repository in clean containers and installs them by name
  (`packaging/linux/smoke-install.sh`), so `helios-cli` must come in as a
  dependency. Each `.rpm` must first require `glibc >= 2.35` and
  `libc.so.6(GLIBC_2.35)(64bit)`. The node alone on Debian 12, Fedora 42
  and Rocky Linux 10, and with the desktop on Fedora 44 and Debian 13:
  the layout is checked, the example config printed, and a node started
  as `helios` on a fresh library root imports a folder of three pictures
  and stops on SIGTERM (`packaging/node/smoke-node.sh`), then the
  packages are removed. `helios-node` 0.94.0 is upgraded on Debian 12 and
  Fedora 42 (`helios-cli` takes `/usr/bin/helios` over); Rocky Linux 9
  must refuse the packages.
- The bench box's `node-files` job checks the package's own files on any
  branch without building a package: the unit, the sysusers file,
  `nfpm.yaml`, and the example config read by the branch's `helios-node`
  (`packaging/node/check-files.sh`). The box's image has a newer glibc
  than the floor, so the packages are built only by the release.
