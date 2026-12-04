# Installing a headless node on a NAS

A NAS or a home server runs Helios's node with no window: `helios-node`
holds the photo library, imports folders, keeps copies of the photos in
its storage folders and serves the library to the Helios desktops paired
with it.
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

Then set the node up with `helios-node-setup`, which the package
installs. It writes `/etc/helios/node.toml` and the service's drop-in,
checks the rights of the user the service runs as, opens the node's
port in the firewall and starts the service. Look first with
`--dry-run`, which prints every file, rule and command and changes
nothing:

```bash
sudo helios-node-setup --mode system \
    --library-root /tank/helios/library \
    --storage /tank/photos:protected:2TB \
    --listen tls://0.0.0.0:7879 \
    --dry-run
```

When it reads right, run the same line with `--enable` in place of
`--dry-run`. The flags are in
[cli.md](cli.md#setting-up-a-nas-node); the ones that matter here:

- `--library-root DIR`: the node's own folder (see
  [Choosing the library root](#choosing-the-library-root)). Missing or
  empty, `--enable` creates it and gives it to the service's user.
- `--scan DIR`: a photo folder, only read. Repeat it for each folder.
- `--storage DIR:CLASS[:QUOTA]`, or `--no-storage`: a storage folder,
  or none. A storage folder is the node's photo tree as the library's
  storage: scanned like a `--scan` folder, and where the node files the
  copies other nodes send it, mirroring their folders (see
  [Storage folders](#storage-folders)). `--support` is its deprecated
  alias.
- `--listen tls://0.0.0.0:7879`: the port the PCs and the other nodes
  reach the node on. With `--enable`, setup opens it in firewalld or ufw
  to the local subnet only (`--firewall lan`, the default), to anyone
  (`--firewall any`), or leaves the firewall alone (`--firewall off`).
- `--yes`: never asks. Without it, a run on a terminal asks for what the
  flags leave out.

Running it again is safe: a file or a rule that would not change is
left alone. `sudo helios-node-setup --remove` takes away what it added
(the drop-in, the firewall rule) and disables the service. It keeps the
config, the library root and every photo.

### Which mode

| Mode | The service runs as | Pick it when |
|---|---|---|
| `system` | the package's `helios` user | the photos are shared, or belong to several users; you want a service account that owns nothing but Helios's folders |
| `user:NAME` | the existing user `NAME`, through a drop-in | everything on the NAS belongs to one user (often the admin's own account), and you would rather not hand the folders to another account |
| `user-unit` | you, from `~/.config/systemd/user` with lingering | no package and no root: the tarball |

`user:NAME` is fine on a NAS where one user owns everything, but know
what it gives the service: the rights of that user. The node can then
write wherever that user can, within the folders the drop-in lists in
`ReadWritePaths=` (the unit's `ProtectSystem=strict` keeps the rest read
only). In `system` mode the service can only read the photos it was
given and write its own folders.

The package ships `/etc/helios` and `node.toml` to the `helios` group
(`0750`/`0640`). In a user mode, setup gives both to the service's group,
so the node can read its config; root alone still writes it, and a package
upgrade keeps that group. Setup checks the config as the service's user,
so a config the service cannot read stops setup instead of the service.

Without `--mode`, setup keeps the current mode; on a first run, the
owner of the scanned folders picks it (`user:NAME` for one regular user,
else `system`).

### Rights on ZFS and other mounts without ACLs

Setup checks every folder as the service's user. When that user cannot
write the library root and the root is missing or empty, `--enable` (or
`--yes`) creates it or `chown`s it to the service's user: it is Helios's
own folder. For any other folder it prints the fix and stops. On a
mount with ACLs, the fix is a `setfacl` line. On a mount without them (a
ZFS dataset with `acltype=off`, mounted `noacl`, or no `setfacl`), it is
`chown -R USER:GROUP DIR`, or `--mode user:OWNER` to run the service as
the folder's owner instead.

### Pairing it with the PC

Once the node runs, one command writes its one-time enrolment file:

```bash
sudo helios-node-setup --enrol                       # NAME.enrol in your home
sudo helios-node-setup --enrol --name nas --out /tmp # a folder: /tmp/nas.enrol
sudo helios-node-setup --enrol --out ~/nas.enrol     # a file
```

It runs as the service's user, asks the running node
(`nodes.enrolment.create`) or a stopped one (`helios-node enrol`), moves
the file to `--out` (your home by default), readable by you alone, and
prints the `scp` line for the PC. The name defaults to the host's. By
hand, the same is `helios run nodes.enrolment.create --vault ROOT/library.helios
--json '{"out": …, "name": …}'` as the service's user. The
file is valid for 24 hours and one use. Copy it to the PC and open it in
Helios (File › Add a node…, or drop it on a Helios window), check the
name, addresses and certificate fingerprint against what the NAS
printed, then click Add.

### Checking it

Once the node has scanned its folders, check the library from a shell
on the NAS:

```bash
helios report summary,scan --vault ROOT/library.helios
```

`summary` counts the photos per node, volume and file type, present or
offline, with the last scan; `scan` gives the scan's counters and the
files that failed with their reasons. It exits with 1 when a report
finds a problem. See [cli.md](cli.md#reports).

## Upgrading

Install the new packages as above, with `dnf` or `apt`. The service
restarts by itself if it was running, so the node runs the new version;
a service that was stopped or never enabled stays so. The config, the
drop-ins and the library are kept.

## Choosing the library root

The library root is the node's own folder. It holds:

- the catalogue (`library.helios`): every photo's record, its edits,
  tags, ratings, and the node's settings;
- its caches (`.cache/helios`): the thumbnails, and the thumbnails and
  originals fetched from other nodes, all of which Helios can rebuild;
- the node's identity: the certificate and key other nodes pinned when
  they paired with it (inside `library.helios`);
- its state: the socket (`node.sock`, unless `listen` says otherwise),
  the catalogue snapshots, and the photos a `copy` import brings in.

It does not hold the photos of the folders imported in place (they stay
in their declared folder), nor the copies other nodes send (they go to
the storage folders).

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

## Docker

Each release publishes the node's image, for linux/amd64 and linux/arm64,
as `ghcr.io/quazardous/helios-node:X.Y.Z` and `:latest`
(`packaging/node/Dockerfile`): the static (musl) `helios-node` and
`helios` on a distroless base, running as a non-root user. The library,
the node's socket and the storage folders are volumes (`/library`,
`/run/helios`, `/supports`, for the storage folders); the config is read from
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

## Appendix: setting it up by hand

What `helios-node-setup` does, for a NAS where you would rather write
the files yourself.

### Edit the config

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

[[folders]]
path = "/red_leader/nas/photo" # the NAS's photo tree: the library's storage
storage = true                 # scanned, and copies are filed here
class = "protected"            # a ZFS or RAID pool
quota = "2TB"                  # what Helios may add here
```

- Each folder the node **writes** to (the library root, every storage
  folder)
  must be writable by the `helios` user and listed in the service's
  `ReadWritePaths`: the unit runs with `ProtectSystem=strict`, so the
  rest of the system is read only to it.

  ```bash
  sudo chown -R helios:helios /srv/photos/library /red_leader/nas/photo
  sudo systemctl edit helios-node
  # [Service]
  # ReadWritePaths=/srv/photos/library /red_leader/nas/photo
  ```

- Declared folders without `storage = true` are only read, even with
  `import = "copy"`: they need to be readable by `helios`.

### Storage folders

There is no backup folder. The library *is* the backup: Helios keeps
enough copies of each photo across the nodes' storage folders and
disks, and every copy has the same weight (there is no original, backup
or archive copy). A storage folder is both:

- **scanned**, like any declared folder: its photos are recorded where
  they are;
- **written**: a copy another node sends lands at
  `<storage folder>/<the photo's folders at the source>/<file name>`.
  A photo at `2024/Iceland/DSC_0042.NEF` in a PC's library lands at
  `/red_leader/nas/photo/2024/Iceland/DSC_0042.NEF`; a whole folder goes
  to one storage place (`keep_folders_together`).

Helios never writes over a file: a name already taken by other content
gets a number (`DSC_0042 (2).NEF`); a file there with the same content
is the copy already, nothing is sent. A copy is written to a hidden part
file on the same storage folder, its BLAKE3 hash checked, then renamed
into place and recorded; the node's own scan then sees it as a file it
knows (the same photo, no second import). Helios never modifies or
deletes a file it did not write without asking (the Decisions panel,
the trash and its journal); the copies it wrote are freed only when
surplus to the strategy, and only once another verified copy exists.

The class says how safe the folder is (`temporary`, `unsafe`, `normal`,
`protected`) and the quota how much Helios may add there; the strategy
counts copies by class and node.

**From `[[supports]]`.** A config written before storage folders still
loads: each `[[supports]]` entry (and each `--support` flag) is a
storage folder with its class, quota and preference, its `role` ignored,
and the node says so once at start. Copies already in its
`Helios Backup/` folder stay where they are and still count. To migrate,
write the entry as `[[folders]]` with `storage = true` (or run
`helios-node-setup` again, which rewrites it).
- Check the result before starting it: each value is printed with where
  it came from.

  ```bash
  sudo -u helios helios-node --config /etc/helios/node.toml --print-config
  ```

### Enable the service

```bash
sudo systemctl enable --now helios-node
systemctl status helios-node
journalctl -u helios-node -f
```

The unit restarts the node when it fails, and runs it at `Nice=10` with
the idle I/O class, so the NAS serves its files first.

### Open the TLS port

A node listening on `tls://0.0.0.0:7879` needs that port open to the
local network only. With firewalld (put your subnet in place of
`192.168.1.0/24`; `ip -o -4 addr` shows it):

```bash
sudo firewall-cmd --permanent --add-rich-rule='rule family="ipv4" source address="192.168.1.0/24" port port="7879" protocol="tcp" accept'
sudo firewall-cmd --reload
```

With ufw: `sudo ufw allow from 192.168.1.0/24 to any port 7879 proto tcp`.
