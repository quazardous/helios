# Network backup: one strategy across the nodes

Status: **decided** (2026-11-29) by the owner; this note writes the
decisions up and orders the work. It describes the code on `next` as of
that date. The owner replaced summed durability scores with levels made
of conditions on 2026-11-29; section 13 records the technical decisions
taken since, and the owner's answers to the two questions left open.

Related notes: [sync.md](sync.md) (replicas, change log, transport,
object transfer, reclaim), [node-client-split.md](node-client-split.md)
(what runs on a node), [image-map.md](image-map.md) (sightings, the
Library flag), [raw-jpeg-pairs.md](raw-jpeg-pairs.md) (a photo with
several files), [library-search.md](library-search.md) (the query
grammar), [../storage-backup-research.md](../storage-backup-research.md)
(volumes, roles, today's strategy).

## 1. In short

Helios is distributed. A node on a PC knows a node on a NAS, and the
backup strategy belongs to the network of nodes, not to one desktop with
a share mounted on it.

Each node declares the **supports** it sees. Each support has a
**class**: `unsafe`, `normal` or `protected`. The strategy is an ordered
list of **rules**: a Library query, a **minimum** and a **target**. Each
level is a set of alternatives, and each alternative asks for a number of
verified copies per class, the original included. A photo meets a level
when one of its alternatives holds. Copies go first to protected supports
with room. When space runs short, Helios frees it in a fixed order and never
goes below a photo's minimum. Background jobs never pop up a question:
what needs the user waits in a **Decisions panel**.

## 2. Nodes and supports

> **Storage folders (decided 2026-12-02).** There is no backup folder
> and no backup or archive role: the library *is* the backup, through
> automatic copy management, and every copy of a photo has the same
> weight. A node's **photo tree is the library's storage**: a declared
> folder with `storage = true` (with its `class` and `quota`) is both
> scanned and written. A copy a node receives lands at
> `<storage folder>/<the photo's folders at the source>/<file name>`,
> its folders relative to the source's library folder or storage
> folder, a whole folder to one place (`keep_folders_together`). Never
> over a file: a name holding other content gets ` (2)`, the same
> content is the copy already. It is written to a hidden part file on
> the same storage place, its hash checked, then renamed and recorded;
> the node's own scan meets it as a file it knows. The only distinction
> between copies to come is **proximity** (how fast a copy displays on
> the calling node), a later slice. A "support" below is a storage
> place: a storage folder, or a disk given the storage role on the
> Storage page. An old `[[supports]]` entry loads as a storage folder,
> its role ignored; old copies under `Helios Backup/` stay and count.

A **node** is a running Helios core: the desktop's embedded one, or a
headless `helios-node` on a NAS or a server. Nodes know each other: the
PC's node knows the NAS's node, and the reverse.

A **support** is a place a node can write copies to:

- a folder on a disk the node sees;
- a mount point the operating system mounted (a share, a USB disk).
  Mounting is the OS's job, never Helios's.

Each support has:

- a **class**, which says how much a copy there is worth:
  - `unsafe`: a USB stick, a card, a scratch disk. A copy there never
    counts;
  - `normal`: a PC disk, an external disk. The default;
  - `protected`: the support already protects its data (ZFS or RAID, a
    NAS with redundancy). A volume's RAID or ZFS flag only seeds this
    class; the user sets it;
- an **off-site** mark, for rules that ask for a copy away from home;
- a **quota**: how much of it Helios may fill;
- a **preference** among supports of the same class.

These options are **library-wide data**, kept in the vault and editable
from any node. A node's own config file only seeds them the first time
the node meets the library; after that, the vault is the reference.

Known nodes, their supports and the verified copies on them persist in
the vault. They **keep counting while the node is offline**: a NAS that
is switched off still holds its copies.

## 3. Levels and rules

Copies differ in quality, so they are not summed. A level is a **union
of conditions**.

**A photo's copies** are its verified copies, the original included: the
original counts as a copy on its own support. Each is counted under its
support's class. Two copies on one physical drive count once, as today,
and a disk seen by two nodes counts once (section 13, decision 4). Copies
on `unsafe` supports and low-res copies (section 6) are not counted.

**A level** (a rule's minimum or its target) is a set of
**alternatives**, read as OR. Each alternative is a set of copy counts
per class, read as AND, for example `1 × normal + 1 × protected`. An
alternative may add a condition on the supports, such as "at least one
copy on a support marked off-site", or that its copies sit on a number
of **distinct nodes** (below). A photo **meets** a level when at least
one of its alternatives is satisfied by the photo's copies.

**Distinct nodes** (owner, 2026-11-29). An alternative may require its
copies to be spread over distinct nodes, for example `2 × normal on 2
nodes`, written `{normal: 2, distinct_nodes: 2}`. Such a rule survives
the loss of one whole machine: two disks of the same PC do not satisfy
it. Without the field, any supports count, whatever node they are on.

**The strategy** is an ordered list of rules. Each rule has:

- a Library query, in the search grammar (`rating:>=4`,
  `captured:<2015`, `flag:reject`);
- a **minimum**: below it the photo is at risk;
- a **target**: what the strategy works toward when there is room;
- what its copies hold (section 6).

The first rule whose query matches a photo wins. A default rule, last,
catches the rest. The owner's examples:

| Rule | Query | Minimum | Target | Why |
|---|---|---|---|---|
| Favourites | `rating:>=4` | as the default | `2 × normal + 1 × protected` | the best photos get the most copies |
| Old | `captured:<2015` | `1 × protected` OR `2 × normal` | the same | one NAS copy is enough; the original may live only on the NAS |
| Rejected | `flag:reject` | `1 × normal` | the same | the original alone is enough |
| Default | (all) | `2 × normal` OR `1 × protected` | `1 × normal + 1 × protected` OR `2 × protected` | the original plus a second disk, or one NAS copy; then the PC and the NAS |

The default rule's minimum, both ways:

- any supports: `2 × normal` OR `1 × protected`, that is
  `[{normal: 2}, {protected: 1}]`; two disks of one PC meet it;
- distinct machines: `2 × normal on 2 nodes` OR `1 × protected`, that is
  `[{normal: 2, distinct_nodes: 2}, {protected: 1}]`; the original's PC
  plus a second machine meet it, two disks of one PC do not.

S1 (the classes and rules slice) did not have `distinct_nodes`; S1b
added it on 2026-12-02 (section 5, "The copy quorum").

## 4. Placement

For a photo below a level, placement looks at that level's unmet
alternatives and picks the one that needs the **fewest new copies**.
Among those, it prefers the one that uses **protected supports with
room**: copies go from the PC to the NAS, not from the NAS to the PC.
Among supports of one class, the preference decides. Quotas are filled
toward each photo's target, at-risk photos (below their minimum) first.
A full support is skipped, and the shortfall is reported: "38 photos
below their minimum: no safe support has room".

**The owner's worked example.** A PC with two `normal` disks, and a
`protected` NAS; the default rule.

1. P1 is imported on disk 1: one normal copy. Its minimum is not met.
2. Both minimum alternatives need one more copy; `1 × protected` uses
   the NAS, so P1 is copied there. That one copy meets the minimum and
   the target (`1 × normal + 1 × protected`).
3. If the NAS is out of reach, P1 is copied to disk 2 instead
   (`2 × normal`): the minimum is met, and the NAS copy follows when the
   NAS returns. The disk 2 copy is then surplus (section 5).
4. Later disk 2 fills. A new photo P2 has one normal copy, below its
   minimum, and the NAS is out of reach.
5. P1's copy on disk 2 is surplus and is deleted to make room for P2's
   copy. P1 still meets its target (disk 1 plus the NAS), **even while
   the NAS is offline**: the NAS's copy keeps counting until the NAS is
   declared lost (section 7). Because the deletion relies on the offline
   NAS copy, it is proposed as a pending decision, never done silently,
   and only if that copy was verified within the last 30 days (section
   5, offline copies); with an older record the disk 2 copy stays, and P2
   is reported short of room.

**Across the nodes (S3, as built).** `helios_library::backup::plan_across`
places with the supports of other nodes beside the local disks:

- **Targets.** A support whose shared `support` document names a known
  node as its owner is a candidate like a local disk: role backup or
  archive, a class that counts, room under its quota less Helios's copies
  there (its free space is the other machine's to know). Only a node
  reached last time it was asked (`state: online`) offers targets; an
  offline node's supports never are.
- **Any number of nodes.** Every known node reached now offers its
  supports, a laptop and a desktop as much as a NAS. Each node places the
  photos it holds a library copy of and sends them itself; a photo
  several reached nodes hold is placed by the one with the smallest vault
  id (the first holder online, a rule every node reads alike; a measure
  of the best-connected holder may replace it).
- **Node preference** (owner, 2026-11-29). Each node has a placement
  preference, `preferred`, `normal` (the default) or `avoid`: a laptop,
  often away and small, is `avoid`. It is library-wide data
  (`storage/node_placement`, by vault id, exchanged as `node` documents);
  S4 reads it to free copies on `avoid` nodes first. An `avoid` node
  takes a copy only when nothing else can meet a photo's minimum, never
  toward its target. Seeding it from a node's config file and editing it
  on the Storage page come with S2b.
- **Order.** One order for all candidates: the class the alternative
  needs (protected first), then the node's preference, then the
  support's own preferred mark, then the most room, then by id. A NAS
  whose support is set `protected` (a ZFS pool, through its config or the
  Storage page) takes the copy before a second PC disk.
- **Execution.** A copy for another node is sent from the photo's
  library copy with `nodes::push` over the node's object link,
  resumable; the receiver verifies and records it, and the sender
  records the same copy, verified, as a place on that node
  (`helios-node:<vault id>/<support>/<path>`), so the level is met at
  once, before the next exchange. One job per target support; its report
  names the node and says the bytes sent, the copies made and the
  shortfall.
- **Offline copies.** A copy on an offline node counts while it was
  verified within `backup.offline_copy.max_age_days` (30 by default;
  read as that constant until the setting exists). Placement leaves an
  older one out and places as if it were not there; the report counts
  them per node (`stale_offline`), and names the nodes the plan relies on
  (`relies_offline`: photos whose minimum is met only through a copy on
  that node). Nothing is deleted (S4).
- **Distinct nodes** (S1b, 2026-12-02). An alternative's
  `distinct_nodes` counts the nodes of its copies (`Volume::node`; a disk
  that moves reads as one unknown node): two disks of one PC do not meet
  `{normal: 2, distinct_nodes: 2}`, and placement sends the copy it still
  needs to a node holding none.

**Folder affinity (S3b, as built).** Physical placement never fragments
a virtual folder when it can help it (owner, 2026-11-29). The strategy's
`keep_folders_together` (on by default) holds for imports (S7, section
5) and for backup copies and frees:

- **Copies.** `helios_library::backup::place_with` places each virtual
  folder under the root whole: each pass, the first support in the
  order above that takes a copy of every photo of the folder still
  needing one takes them all. A photo is grouped by its photo's first
  virtual folder (the smallest folder id it is linked to); the root's
  own photos, and photos in no folder, go one by one.
- **Splits.** A folder no single eligible support can take splits along
  its sub-folders first (its own photos form one more part), each part
  placed whole on its own; only a folder with no sub-folder parts its
  photos, the last resort. The plan and every backup report list each
  split folder with how it was split (`splits`: `sub_folders` or
  `photos`), so the health check or the Activity can say why a folder
  sits on two supports.
- **Frees.** The temporary support empties by whole folders: a folder's
  temp copies are freed together, once every photo of the folder
  waiting on temp meets its minimum elsewhere (`temp::release`).
  `backup::frees` picks the copies to drop to free a number of bytes by
  whole folders, the least recently touched folder first (a folder is
  as recent as its latest photo), ties by path, a started folder never
  cut short; S4's surplus deletion calls it.
- **Pairs.** A RAW+JPEG pair is one photo either way: never parted
  between supports (6b), never freed apart.
- **Off.** With `keep_folders_together` off, copies are placed and freed
  photo by photo, as before S3b (temp: each file as soon as it is safe).

## 5. Space pressure

When a support runs short, Helios frees space in this order. Each step
runs only when the one before is not enough.

**(a) Surplus copies.** A copy is **surplus** when, without it, at least
one alternative of the photo's minimum is still satisfied. Copies whose
removal also keeps the target met go first. Never remove the last copy
of a class that the remaining alternative still needs, and never a
photo's last verified copy.

**Offline copies** (owner, 2026-11-29). A copy may be deleted on the
strength of a copy on an offline node **only if that copy was verified
within N days**: `backup.offline_copy.max_age_days`, 30 by default. An
older record still counts toward the levels (the photo still meets its
minimum and target), but it cannot justify removing a copy elsewhere.
When the node comes back, its copies are verified again, and their
records are fresh.

**Relying on an offline copy asks** (owner, 2026-11-29). An action that
relies on a copy held by an offline node, deleting or degrading a copy
elsewhere because the offline node's copy keeps the level met, is never
done silently, even with `backup.surplus.delete = auto`. It becomes a
pending decision (section 8). Only a copy verified within
`backup.offline_copy.max_age_days` lets it be proposed at all.

**Deleting a photo** (owner, 2026-12-02): "Deleting a photo in the
interface is not the same as deleting a copy: it removes the photo from
the whole system, every copy included. But the delete is logical: the
photo goes to the trash, which has a quota. While there is room we keep
them; the oldest leave first (unless the trash is emptied, or Helios
needs the space for something else)." As built
(`helios_library::photo_trash`): a photo deleted leaves the Library for
its trash, no file touched and no quorum asked; the trash holds
`library.trash.quota_gb` (20 GB by default), the oldest purged first
past it, on Empty Trash, or when Helios needs room (a backup run short
of room purges the trash, oldest first, before any surplus copy of a
live photo, the step (a) below). A purge deletes this node's files (the
system trash, else for good), journaled, and records the photo in
`library/purged`, a replicated document (kind `purged`): each other node
deletes its copies when it receives it, at once when reached, else at
its next exchange. A copy on a volume not plugged in at the purge stays
until a later purge of it (follow-up: a scan meeting a purged photo's
file deletes it).

**The copy quorum** (owner, 2026-12-02), for removing a copy of a photo
that stays: "As long as the copy quorum is
met for the storage types, and we are reasonably sure we are not
deleting the last copy, a storage place has no particular protective
value." Every copy has the same weight; what protects a photo is its
quorum, never the place. One check answers for removing copies
(`library.copies.trash`) and for the strategy's own freeing (`helios_storage::quorum::check`, through
`helios_library::quorum`), replacing the trash's blanket refusal of
storage places and of the old `Helios Backup/` and `Helios Archive/`
folders:

- the quorum is the photo's rule minimum (an OR of alternatives, copies
  per class, off site, `distinct_nodes`); without a strategy, one
  verified copy;
- only **verified** copies count (read back by hash, or hashed when
  seen); a copy on an offline node counts only if verified within
  `backup.offline_copy.max_age_days`;
- removing the **last verified copy**, or a copy whose removal breaks
  the minimum, is **refused**, with a plain reason and the counts;
- a removal the minimum survives only through an **offline node's copy
  asks**, even under `auto`;
- else it is **allowed**.

Copy removal checks a photo's files in turn, the weakest copy first,
each removal counted for the next. A refused or asked file may still go when
the user says **"Delete anyway"** (the expendable flow,
`backup.expendable.delete`, `ask` by default); the job's journal marks
it. The strategy's freeing (temp copies today, surplus copies with S4)
frees only what the check allows: never below a minimum, never on the
strength of an offline copy. `distinct_nodes` is now part of the levels
(S1b): a copy's node is its support's (`Volume::node`), and placement
sends a copy a spread still needs to a node holding none.

**(b) Degrade.** Keep the photo, in a lighter form:

- drop the JPEG twin of a RAW+JPEG pair;
- or render a **low-res version on demand**: the developed rendition
  (for example 2048 px, JPEG, with its metadata), written next to the
  original and verified. Only then are the full files freed.

**(c) Expendable photos.** Delete photos marked **expendable**, the
original included. Expendable is an explicit flag, set by hand or by a
rule; nothing becomes expendable by itself. The oldest and lowest rated
go first, and their low-res version stays when their rule asks for one.
A photo in an album marked "keep" is never expendable.

Two settings say whether a step asks first:
`backup.surplus.delete = ask|auto` and
`backup.expendable.delete = ask|auto`, both `ask` by default.

**Every deletion:**

- touches only Helios's own copies under `Helios Backup/`, or an
  expendable original;
- goes through the support's trash first;
- is journaled, with the photo, the support and the rule that allowed it.

**Temporary supports (S7, as built).** An import never fails on quota
(owner, 2026-11-29). `helios_library::temp`:

- **One per node by default**, of class `temporary`, in the OS temp
  area: `$XDG_CACHE_HOME/helios/spool`, else `/var/tmp/helios`, never the
  tmpfs `/tmp` (Linux); `%TEMP%\Helios` (Windows);
  `~/Library/Caches/Helios` (macOS). No quota by default, one may be set;
  a node may declare several folders, each `fast` or `large`, and a floor
  of free space (1 GiB by default). They are this node's: a local
  setting of the vault (`settings/temp_folders`).
- **Never the default path.** An import that fits the library folder's
  room (its support's quota less the Library's files there, no more than
  the disk's free space) goes straight there, one write. Only the
  overflow goes to temp, filed by the same virtual folder
  (`<temp>/2024/2024-06-03/...`).
- **Whole folders** (`keep_folders_together`, on by default). In import
  order, each virtual folder goes whole to the library folder while it
  fits, else whole to temp; a folder is split only when it alone exceeds
  every room. The folder each file lands in is read before the copy (a
  raw's capture time, else the file's time, as signals date a picture).
- **Counts for nothing.** A temp copy meets no level, wherever the temp
  folder sits. Placement pushes the photos only on temp first, and an
  `avoid` node does not hold them back. Once a photo meets its minimum
  elsewhere through verified copies, its temp file (and sidecars) is
  deleted at the end of the backup run: safe by construction, so no
  decision is asked. A card stays "not safe to format" while one of its
  photos is only on temp.
- **One API.** `temp::reserve(purpose, bytes)` (or `Spool::reserve`)
  books bytes, preferring the purpose's kind (`fast` for staging,
  `large` for an import's overflow or a remote-original cache), and
  answers a guard that frees them when dropped; bytes booked are counted
  per purpose. The import books its overflow for its whole run.
- **Disk-full guard.** Below the floor on a temp disk nothing is booked
  there: the import pauses, its job saying why, until room is back or it
  is cancelled. Never a failure. The Decisions queue does not exist yet
  (S5): the paused job is the state shown.

## 6. What a copy holds

A rule says what its copies hold: **full** (every file of the photo),
**raw only**, **JPEG only**, or **low res**. A low-res copy counts only
toward a "kept for viewing" level, never toward a rule's minimum or
target: a photo with only low-res copies is viewable, not backed up.
The low-res version is a durable file role of the photo,
`rendition:low` (section 13, decision 6).
What each of these means for a photo with several files (a RAW+JPEG
pair), how degrading drops a JPEG twin, and how a pair is placed whole:
[raw-jpeg-pairs.md](raw-jpeg-pairs.md), section 6 (analysis, not
decided, 2026-11-30).

## 7. Disaster: a support or a node lost

The user **declares** a support or a node lost. Its copies stop counting
at once, and the strategy rebuilds them elsewhere, at-risk photos first.

The declaration:

- is confirmed with its counts ("NAS lost: 12 400 photos lose a copy,
  310 fall below their minimum");
- is journaled and undoable: "it's back" verifies the copies again;
- never deletes a file.

A node that is not seen keeps counting until it is declared lost. After
N days without a sighting, a warning says so.

### What a lost node loses

Losing a whole node must lose nothing of the vault but that node's own
data. Every table and document namespace of the vault is classified
once, in `helios_vault::scope::SCOPES`, as **library-wide** (replicated
to the other nodes, backed up across them) or **node-local** (stays on
its node, its loss accepted). Replication (sync.md) and the cross-node
backup of the vault ask `helios_vault::scope::scope_of(name)` for a table
or a document's namespace. A name nobody declared answers library-wide.

Two guards keep the list whole. One opens a fresh SQLite vault with every
migration applied and fails on a table with no scope, or on a declared
table that no migration creates. The other reads every namespace the
workspace's code writes and fails on one with no scope. A new table or
namespace is added with its scope and a one-line reason; when unsure,
library-wide.

Per-machine settings (the GPU chosen, window layouts, local tool paths)
and caches (thumbnails, previews) are not in the vault: they live in the
node's own files, node-local by construction, rebuilt or set again.

| Name | Kind | Scope | What it holds |
|---|---|---|---|
| `images` | table | library | photo records, Library flag |
| `fields` | table | library | ratings, flags, labels, keywords, capture metadata |
| `audit` | table | library | every field change: the library's history |
| `versions` | table | library | edits and develop histories |
| `photo_files` | table | library | the files of a photo (pairs, attachments) |
| `sightings` | table | library | where each file is, by volume: copies, placement |
| `folders` | table | library* | folders listed or forgotten by the user |
| `documents` | table | per namespace | the container of the namespaces below |
| `vault_state` | table | node | facts about this database file (clean shutdown) |
| `library/collections`, `library/quick` | namespace | library* | albums, smart albums, quick collections |
| `stacks`, `signals` | namespace | library | stacks and the import signals they come from |
| `content`, `snapshots` | namespace | library | changed-outside content, edit snapshots |
| `config` | namespace | library | user and project configuration layers |
| `storage/volumes`, `storage/verified`, `storage/strategies` | namespace | library | supports, verified copies, backup rules |
| `import/accounts`, `import/claims` | namespace | library | import accounts (no secrets), checked hashes |
| `workshops/sessions`, `/books`, `/runs` | namespace | library | workshop records and decisions |
| `calibration/profiles`, `/defaults`, `look/defaults` | namespace | library | camera profiles and looks |
| `library/trash`, `/import/history`, `/decisions`, `/darktable-orphans`, `/meta` | namespace | library | trash jobs, import history, pending decisions, orphan sidecars, metadata templates |
| `library/filters` | namespace | library* | pinned and recent filters |
| `library/capture`, `library/cull` | namespace | library* | backfill progress (rebuildable) |
| `extract/<extractor>` | family | library | extractor results kept on the photos |
| `journal/<run>`, `workflow/<...>` | family | library* | workflow runs in progress, their records |
| `library/settings` | namespace | node* | the library folder's absolute path here |
| `node/promises`, `node/promise-sequence` | namespace | node | this node's long commands and their ids |
| `nodes/known` | namespace | library | the nodes of the library and their options, kept across a node's loss |
| `nodes/secrets` | namespace | node | this node's pairing secrets for its peers; never replicated |
| `nodes/self` | namespace | node | this node's own identity and role |

`*` marks a doubtful case. By the rule, a doubtful case is library-wide
unless noted. `folders` is partly a scan cache, but "forgotten" is the
user's choice. The quick-collection target and the filters are UI habits
a user expects on every machine. Backfill progress can be rebuilt, and
replicating it does no harm. Another node may take over a workflow run in
progress. `library/settings` is node-local because it holds an absolute
path, which means nothing on another machine. It turns library-wide when
the library folder becomes a volume and a relative path.

## 8. Decisions, not popups

Background jobs do everything they can without asking. When a setting
says `ask`, the job does not stop on a dialog: the question becomes a
**pending decision** and the job moves on.

- The **Decisions panel** groups similar decisions by kind, support and
  rule ("Delete 120 surplus copies on disk 2, default rule"), accepted or
  refused in batches.
- A refused decision is remembered until something changes (the
  photo's rule, the support's room, the copies).
- An action that relies on a copy held by an **offline node** (deleting
  or degrading a copy elsewhere) is always a pending decision, whatever
  the `ask|auto` setting, and says so: "relies on NAS's copy, last
  verified 2026-11-20". It is proposed only when that copy was verified
  within `backup.offline_copy.max_age_days` (section 5).
- A **status-bar indicator** shows how many decisions wait. No toast per
  decision: the user opens the panel when they want.
- **One small recap toast** ends a strategy run: "240 photos copied, 12
  decisions waiting".
- A headless node exposes the same queue over the bus and the CLI:
  `decisions.list` and `decisions.answer`.

## 9. The Storage page

The Storage page lists every known node's supports, grouped by node. A
support of an offline node is greyed out and still editable: class,
off-site mark, quota, preference, "declare lost". Edits are library-wide
data, so they reach the node when it comes back.

## 10. Browsing while a node is offline

**Imported photos** whose copies sit on an offline node's supports
behave like photos on an unplugged disk today. Their presence is
`offline`; their record and thumbnail come from the cache; they are
greyed with the offline badge, and still searchable, filterable and
ratable. Only the full-size view, develop and export wait for the node.

**Photos only mapped on a remote node**, not imported, are in no
Library yet. The desktop keeps a local cache of the remote map it has
browsed: the listings and their thumbnails. While the node is down, that
cache can still be browsed and searched, greyed, with "offline, last
seen …". Import and fetch are queued until the node returns.

**Greyed means the support is not at hand,** and it looks the same
everywhere: the grid, the folder tree, the Storage page and the import
window's sources.

## 11. The headless NAS node

A NAS runs `helios-node` without a window. It takes one config file, or
the matching flags:

- the library root;
- read-only mapped folders (photos already on the NAS that Helios reads
  but never writes);
- auto-import folders;
- its supports (seeding section 2's options);
- the listen address.

The first transport between nodes is an **SSH tunnel to the node's
socket**: the PC forwards the NAS node's control socket over SSH, and
the two nodes talk the protocol they already speak locally.
Authentication and encryption are SSH's.
How a node is paired and linked is in
[protocol.md](../protocol.md), "Linking a NAS node over SSH".
The transport is a pluggable driver, chosen by the reach's scheme
(decided 2026-11-29): **TLS is the preferred one**, as it depends on no
system program; SSH stays as a second driver, and `local` serves tests
and nodes on one machine. Over TLS, pairing pins the remote node's
self-signed certificate by its SHA-256 fingerprint, and one port carries
the control and objects channels: [protocol.md](../protocol.md),
"Linking nodes over TLS".
**Enrolment** (decided 2026-11-29): the listening node writes a
one-time file (name, vault id, addresses, certificate fingerprint, a
token it keeps the hash of, expiry, uses); the PC adds the node with it,
the certificate checked against the file before the token is sent, and
the node joins the PC's library in the same step. Whether a node listens
is a separate per-node option (`listen`), not given by enrolment:
[protocol.md](../protocol.md), "Enrolling with a one-time file".
How photos move between nodes (slice B2) is in the same file,
"Moving photos between nodes".

**Copies between nodes that do not listen** (slice B8, owner decision
2026-11-29, option C). Two PCs that do not listen and a NAS that does:
a copy from PC-A to a support only PC-B holds cannot be dialed. The
listening node **brokers a direct link**: PC-B calls in at it (a
long-poll), PC-A asks it for a link to PC-B, the NAS passes the offer
on, PC-B opens a temporary listener with a short-lived ticket, and PC-A
dials it directly over TLS, PC-B's certificate pinned to the
fingerprint PC-A recorded when it paired. When that dial fails (NAT, a
firewall), the copy goes through a **live relay** on the NAS, two hops,
TLS end to end inside it, **nothing stored**: there is no transit
spool. Gentle on resources: one long-poll per PC and listener at rest,
the relay pump at rest wakes a few times a second. Copies stay in the
placement and backup flow (`nodes::push`); losing a node loses nothing,
as a copy cut mid-way resumes from the target's part file and counts
only once verified. How, in [protocol.md](../protocol.md), "Links
brokered by a listening node".
Follow-ups (2026-11-30): calling in and asking a link are bound to the
node's own TLS certificate, so a node paired with the NAS cannot wait
under another's vault id; a PC the NAS says called in lately counts as
reachable for placement (`reachable_via` on its record, set by the
ping), so the backup flow itself places copies on PC-B's supports; a PC
follows the listening nodes it knows at runtime (read again every
30 s). Pairing two PCs through the NAS is still to do.

## 12. What is reused, what changes

**Reused as it is:**

- **Verified copies and locations** (`helios_storage::strategy`:
  `record_verified`, `storage/verified`; `helios_vault::Location`): a copy
  counts once read back and matched by hash, on a strongly identified
  volume, one per physical drive.
- **The write permission** (`may_write`): Helios writes only inside a
  storage place, never to a card. (The `Helios Backup/` layout is gone
  since storage folders, 2026-12-02: copies mirror the source's folders;
  only the catalogue snapshots still go there.)
- **The backup job** (`helios_library::backup`): part file, hash while
  writing, read back, rename, never overwrite, pause when the destination
  goes away. Placement calls it per support.
- **Node jobs** (`helios_node_core::jobs`): runs on the node's threads,
  visible in the Queue panel, triggers after import and on connect.
- **The query grammar** (`helios_vault::rules`): a rule's query is a
  search text, parsed and printed by the same code as the search field.
- **Volumes known offline** (`helios_storage::Volume`, `LastSeen`, the
  node a fixed disk belongs to): a support is a volume, or a folder on
  one, with more options.

**Changed:**

- **The strategy.** Today one `Strategy` (`copies`, `destinations`,
  `off_site_required`, `triggers`) counts backup copies besides the
  library copy. It becomes an ordered list of rules whose levels are
  alternatives of copies per class, and the original counts.
- **Roles.** The backup and archive roles are gone (2026-12-02): one
  `storage` role says Helios may write a disk, and every copy on a
  `normal` or `protected` place counts under its class, the original's
  included. A vault from before reads `backup` and `archive` as
  `storage`.
- **RAID.** Today a volume marked `raid` counts as one copy, on purpose
  (redundancy does not guard against deletion). It still counts as one
  copy, now of class `protected`; the flag only seeds the class.
- **Deletion.** Today Helios never deletes a copy; sync.md's reclaim is
  a separate, hand-started job that needs live confirmation of the other
  copies. Space pressure (section 5) deletes surplus copies by rule, with
  `ask` by default, and counts an offline node's copies; it relies on an
  offline copy only when that copy was verified within
  `backup.offline_copy.max_age_days` (section 5).
- **Scope.** Today supports are this machine's volumes. Now they belong
  to nodes, and the vault knows every node's.

**Relation to sync.md.** Network backup uses sync's pieces rather than
its own: the transport abstraction (the SSH tunnel is a link-shaped
`SyncTransport`), the object transfer (`want` / `get`, the binary frame,
part file and hash) for copies made on another node, and the replicated
documents for supports and verified copies (`storage/volumes` and
`storage/verified` are already on sync's list). It replaces sync.md's
answer to "only backup and archive roles count" (its question 3) with
support classes, and its reclaim rules (section 7) for surplus copies with
section 5 of this note.

## 13. Technical decisions

Taken on 2026-11-29, after the owner's model of levels as conditions.
Decisions 8 and 9 are the owner's answers, the same day, to the two
questions this section left open.

1. **Migrating today's strategy.** A library has at most one `Strategy`
   with `copies: n`. It becomes the default rule with minimum = target =
   `(1 + n) × normal` (the original plus n copies). Existing Backup and
   Archive volumes start as `normal`. `destinations` (a role or one
   volume) becomes the preference among supports. `off_site_required`
   becomes a condition on each alternative: at least one copy on a
   support marked off-site.
2. **The `backup:` filter.** It measures each photo against its own
   rule (the first rule whose query matches it), which feeds
   `backup:met`, the badges and "safe to format". A rule's query may not
   use `backup:` (it would depend on itself): validation refuses it.
3. **Cards and safe to format.** A card never counts as a copy, nor as
   the original. A card is safe to format once its photos reach their
   minimum without it.
4. **One disk seen by two nodes.** A NAS's disk is a local volume for
   the NAS node and may also be a share mounted on the PC
   (`VolumeKind::Share`). It counts once, through a support identity
   shared across nodes: the `.helios/volume.json` marker, or else the
   filesystem UUID. (`Volume::drive` only ties partitions on one
   machine.)
5. **Sharing the storage data before sync.** Until sync.md's change log
   (its slices 1 to 4) exists, S2 exchanges only the storage documents
   (supports, copies, rules) over the link: last writer per key,
   journaled. The photo records a headless node imported travel the
   same way, with their thumbnails, so the desktop sees a NAS's photos
   through the shared library (no remote import connector). How, in
   [protocol.md](../protocol.md), "Sharing the library between nodes".
6. **The low-res version** is a durable file role of the photo,
   `rendition:low`, beside raw-jpeg-pairs' master and rendering. It is
   not a cache entry (`thumb.1024`).
7. **The "keep" album** needs a new album field, added in S4.

8. **Offline copies and deletion** (owner). sync.md (section 7) refuses
   to remove a copy on the strength of an offline replica's old record.
   Here a copy may be deleted on the strength of a copy on an offline
   node only if that copy was verified within N days,
   `backup.offline_copy.max_age_days`, 30 by default. An older record
   still counts toward the levels, but cannot justify removing a copy
   elsewhere; it is verified again when the node comes back. An action
   that relies on an offline node's copy is never silent, even with
   `auto`: it waits in the Decisions panel, naming the node and the
   copy's last verification (sections 5 and 8).
9. **Distinct machines** (owner). An alternative may require its copies
   on distinct nodes, `{normal: 2, distinct_nodes: 2}` ("2 × normal on 2
   nodes"), so that it survives the loss of one whole machine and two
   disks of one PC do not satisfy it (section 3). S1 does not have the
   field; it comes in S1b.

## 14. Slices

Each slice is small, keeps every existing test and is tested headless:
nodes in one process first, then two `helios-node` processes over a
socket pair.

- **S0, this note.**
- **B0, the config.** The headless node's config file and flags
  (section 11), seeding the supports.
- **S1, classes, rules and quotas on one node.** Class, off-site mark,
  quota and preference on volumes; the rule list, its levels as
  alternatives and its migration; meeting a level and the `backup:`
  filter against rules; placement toward the target on one node.
- **S1b, distinct nodes.** The `distinct_nodes` field of an alternative
  (section 3), counted over the nodes of the copies' supports.
- **B1, the link.** The SSH tunnel to a node's socket; two nodes see each
  other.
- **S2, supports known across nodes.** Nodes and their supports in the
  vault, counted while offline; the lost declaration.
- **B2, object transfer.** sync.md's `want` / `get`, so a node writes a
  copy it received from another.
- **S3, network placement.** Copies go from the PC to the NAS by class
  and room; shortfalls reported.
- **S2b, the Storage page across nodes.** Supports grouped by node,
  greyed out when offline, editable.
- **S4, space pressure.** Surplus deletion, degrading (JPEG twin, low
  res as `rendition:low`), expendable photos and the "keep" album field;
  the trash and the journal; `backup.offline_copy.max_age_days` (section
  5).
- **S5, the decisions queue and panel.** Pending decisions, grouping,
  remembered refusals, the status-bar indicator, the recap toast,
  `decisions.list` and `decisions.answer`.
- **B3 to B5.** The NAS's image map and thumbnails; the "Helios node"
  import connector; duplicates across nodes.
- **B7, packaging.** The headless node as something a NAS can run.
- **B8, brokered links.** Copies between two nodes that do not listen,
  through a listening one: a brokered direct link, else a live relay
  (section 11).
- **S3b, folder affinity.** Backup copies and frees by whole virtual
  folders (`keep_folders_together`), splits along sub-folders first and
  reported (section 4).
- **S7, temporary supports.** An import's overflow on a temp support,
  pushed first, freed once it meets its minimum elsewhere (section 5).
