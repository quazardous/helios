# File layout and naming

Where Helios writes its files, and how it names them. The rule behind it is
in the ROADMAP ("Caches live in an obvious cache folder", decided
2026-12-03): whatever Helios can regenerate lives in a folder named for
what it is, so deleting it is simple, evident and loses nothing but time.

This page is the policy. The table at the end lists what the code writes
today and where each item belongs; the rows marked **moves** do not follow
the policy yet.

## The five kinds

Every file Helios writes is of exactly one kind. The kind decides where it
lives and what deleting it costs.

| Kind | What it is | Deleting it |
|---|---|---|
| **config** | What the user chose: settings, workspaces, profiles, plugins they installed. | Loses the user's choices. Never deleted by Helios. |
| **data** | What the user cannot get back: the catalogue (the library file), a volume's identity. | Loses work. Never deleted, never swept, never counted as a cache. |
| **state** | What Helios remembers to run better: logs, crash reports, call histories. | Safe; loses history only. |
| **cache** | What Helios can regenerate from data: thumbnails of every size, fetched originals, previews, unpacked bundled plugins. | Safe at any time Helios is not running; costs time (and bandwidth for fetched originals). |
| **runtime** | What exists only while a process runs: sockets, locks, rendezvous files. | Gone when nothing runs; a stale one is told apart by its lock. |

## The user side

Every kind has one folder per user, named `helios` inside the platform's
folder for that kind (`helios-bench` for the bench tools). On Linux and the
BSDs these are the XDG base directories, each falling back to its standard
default when its variable is unset or not absolute.

| Kind | Linux (XDG) | macOS | Windows |
|---|---|---|---|
| config | `$XDG_CONFIG_HOME/helios` (`~/.config/helios`) | `~/.config/helios` today | `%HOME%\.config\helios` today |
| data | `$XDG_DATA_HOME/helios` (`~/.local/share/helios`) | `~/Library/Application Support/helios` | `%LOCALAPPDATA%\helios` |
| state | `$XDG_STATE_HOME/helios` (`~/.local/state/helios`) | `~/Library/Application Support/helios`; logs in `~/Library/Logs/helios` | `%LOCALAPPDATA%\helios` |
| cache | `$XDG_CACHE_HOME/helios` (`~/.cache/helios`) | `~/.cache/helios` today | `%LOCALAPPDATA%\helios` |
| runtime | a private folder in `$XDG_RUNTIME_DIR`, else the temp folder | the temp folder | the temp folder (TCP on loopback instead of sockets) |

The macOS and Windows columns say what the code does today. Two cells
are still Linux paths on every platform: the configuration folder (read
from `XDG_CONFIG_HOME` or `HOME` only) and the macOS cache folder (`HOME`
then `.cache`). Their native homes are `~/Library/Application Support` and
`~/Library/Caches` on macOS, `%APPDATA%` for the Windows configuration;
moving them is a later step, with a migration.

On Windows the data, state and cache folders are one `%LOCALAPPDATA%\helios`
today. Each kind then keeps its own sub-folder there, so the cache is still
one folder to delete.

### Profiles

A launch on a profile other than `default` (`--profile NAME`, see
[profiles.md](./profiles.md)) moves the four user folders above into
`helios-profiles/NAME/` in each XDG base directory:
`$XDG_CONFIG_HOME/helios-profiles/NAME/helios`,
`$XDG_DATA_HOME/helios-profiles/NAME/helios` (its own library),
`$XDG_STATE_HOME/helios-profiles/NAME/helios` and
`$XDG_CACHE_HOME/helios-profiles/NAME/helios`. The folder is a sibling of
`helios`, not inside it: the configuration's `profiles/` already holds the
layout profiles, and deleting a profile stays one folder per kind. The
runtime folder is not moved; the single instance's socket takes the
profile's name instead. The default profile keeps the folders above,
unchanged.

## The library side

A library is the folder that holds its catalogue file (`library.db` by
default, in the user's data folder; any file a user opens with `--vault`).
Helios keeps two hidden folders beside the catalogue, one per family of
kinds:

- **`.helios/`** keeps data, state and runtime: the files the library cannot
  lose or that say who uses it now. Today:
  - the node's lock `NAME.node.lock` and start lock `NAME.start.lock`
    (runtime), held by the process that owns the catalogue `NAME`;
  - the node's rendezvous file `NAME.node.json` (runtime), written while
    it serves and removed as it stops;
  - the node's log `NAME.node.log` (state);
  - plugins installed for this project only, `plugins/` (config).
  A volume's root (a disk, a card, a share) also carries
  `.helios/volume.json`, its identity (data). It is written only on an
  explicit request, never by a scan.
- **`.cache/helios/`** holds only regenerable caches, and every library
  cache lives there:
  - `thumbs/`: the thumbnails, in shards;
  - `thumbs/nodes/`: the thumbnails fetched from other nodes;
  - `originals/`: the originals fetched from other nodes, kept up to a
    size limit.

  Nothing else goes there: no lock, no log, no setting, no write in
  progress of anything that is not a cache. Deleting `.cache/helios/` while
  Helios is stopped loses nothing but time.

Sockets do not live in `.helios/`: a Unix socket path is short and a
library's folder may be deep, so a node's sockets (`inspect.sock`,
`batch.sock`, `batch.sock.objects`) go in a private runtime folder that
only its user can read.

### Migration

Today the caches still live in `.helios/thumbs/`, `.helios/thumbs/nodes/`
and `.helios/originals/`. A later step moves them to `.cache/helios/`, once,
with the photo-access layer's single cache owner (see
[design/photo-access.md](./design/photo-access.md)): the move is a rename
on the same disk, it is tested interrupted halfway, and an old folder found
afterwards is read as a cache (used or deleted), never as data.

## Naming rules

- **Lowercase, words joined by `-`**, for folders and files:
  `node-thumbs`, never `NodeThumbs` or `node_thumbs`. A name that holds an
  identifier (a catalogue's file name, a photo's hex id, a process id)
  keeps the identifier as it is.
- **The extension says the format**: `.json`, `.toml`, `.jsonl` (one JSON
  object per line), `.log`, `.db`. A file with a role and no format of its
  own says its role: `.lock`, `.sock`. A cached original keeps its
  original's extension, for the readers that go by it.
- **A write in progress is a `.part` file beside its target**, in the same
  folder (so the final rename stays on one disk), named after the target
  and the writer (`ID.PID.part`, `volume.json.part`), then renamed over
  the target. A `.part` file belongs to its writer: no other process, and
  no cache sweep, ever deletes it; only its writer (or a later run of the
  same writer, recognising its own name pattern) cleans it. This is the lesson
  of a cache race: a thumbnail cache that swept every file it did not
  know deleted the node thumbnails and the fetches still in flight that
  another part of Helios was writing in a sub-folder; the cache now lists
  only its own shards.
- **Staging folders say they are**: `.helios-part/` beside a library (or in
  a temporary folder) holds an import's files until they are renamed into
  place, one sub-folder per job. Only that job removes it.
- **Bus names** follow the crate-prefix rule of the `bus-contract` crate's
  README (github.com/quazardous/bus-contract): each library prefixes its
  points with its own name (`stack.`, `pop.`), and Helios's points and
  fact kinds take `helios.` (`helios.<subject>.<moment>`, see the ROADMAP,
  2026-11-19).

## What the code writes today

| Folder or file | Kind | Today | Target | Status |
|---|---|---|---|---|
| Workspaces, `profiles/`, `machine/compute.toml` | config | `$XDG_CONFIG_HOME/helios/` | same | stays |
| A profile's four folders (`--profile NAME`) | config, data, state, cache | `$XDG_*_HOME/helios-profiles/NAME/helios/` | same | stays |
| Installed plugins | config | `$XDG_CONFIG_HOME/helios/plugins/` | same | stays |
| AI settings and prompts | config | `$XDG_CONFIG_HOME/helios/ai/` | same | stays |
| Project plugins | config | `<project>/.helios/plugins/` | same | stays |
| Default library `library.db` | data | `$XDG_DATA_HOME/helios/` | same | stays |
| Volume identity `volume.json` | data | `<volume>/.helios/` | same | stays |
| Logs | state | `$XDG_STATE_HOME/helios/logs/` | same | stays |
| Crash reports | state | `$XDG_STATE_HOME/helios/crashes/` | same | stays |
| AI call history `calls.jsonl` | state | `$XDG_STATE_HOME/helios/ai/` | same | stays |
| Bench failures `failures.jsonl` | state | `$XDG_STATE_HOME/helios-bench/` | same | stays |
| Node log `NAME.node.log` | state | `<library>/.helios/` | same | stays |
| The cache service's disk tiers (thumbnails, render steps, import glances) | cache | `$XDG_CACHE_HOME/helios/` | same | stays |
| AI cache | cache | `$XDG_CACHE_HOME/helios/ai/` | same | stays |
| Unpacked bundled plugins | cache | `$XDG_CACHE_HOME/helios/plugins/` | same | stays |
| Temporary support (import overflow) | not a cache: photos wait there to leave the machine | `$XDG_CACHE_HOME/helios/spool/` (Linux) | data: `$XDG_DATA_HOME/helios/spool/` (the platform data folder elsewhere) | **moves** |
| Library thumbnails | cache | `<library>/.helios/thumbs/` | `<library>/.cache/helios/thumbs/` | **moves** |
| Node-fetched thumbnails | cache | `<library>/.helios/thumbs/nodes/` | `<library>/.cache/helios/thumbs/nodes/` | **moves** |
| Fetched originals | cache | `<library>/.helios/originals/` | `<library>/.cache/helios/originals/` | **moves** |
| Node lock, start lock | runtime | `<library>/.helios/NAME.node.lock`, `NAME.start.lock` | same | stays |
| Node rendezvous | runtime | `<library>/.helios/NAME.node.json` | same | stays |
| Node sockets | runtime | private temp folder `helios-node-*` | a private folder in `$XDG_RUNTIME_DIR` | **moves** (later) |
| Desktop sockets (live workspace, agent) | runtime | `$XDG_RUNTIME_DIR` | same | stays |
| Import staging | runtime (writes in progress) | `<library>/.helios-part/` | same | stays |
| `.part` files | runtime (writes in progress) | beside their target | same | stays |
| Write probe `.helios-write-check` | runtime | a new library's folder, removed at once | same | stays |

The spool row is the one place where a cache folder holds what is not a
cache: a photo can wait there before any other copy meets its backup
level. Deleting it can lose photos, so it moves to the data folder
(`$XDG_DATA_HOME/helios/spool/` on Linux, the platform data folder
elsewhere), decided 2026-12-03.

A check that every path the code writes comes from the layout's helpers
(one function per kind and side) is planned for `cargo xtask check`, so a
new folder cannot appear outside this table.
