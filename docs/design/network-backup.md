# Network backup: one strategy across the nodes

Status: **decided** (2026-11-29) by the owner; this note writes the
decisions up and orders the work. It describes the code on `next` as of
that date. Section 13 lists the questions the code raises that the
decisions do not settle yet.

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
**durability score**. A photo's score is the sum of the scores of the
supports holding a verified copy of it, the original included. The
strategy is an ordered list of **rules**: a Library query, a minimum
score and a target score. Copies go toward the most durable support with
room. When space runs short, Helios frees it in a fixed order and never
goes below a photo's minimum. Background jobs never pop up a question:
what needs the user waits in a **Decisions panel**.

## 2. Nodes and supports

A **node** is a running Helios core: the desktop's embedded one, or a
headless `helios-node` on a NAS or a server. Nodes know each other: the
PC's node knows the NAS's node, and the reverse.

A **support** is a place a node can write copies to:

- a folder on a disk the node sees;
- a mount point the operating system mounted (a share, a USB disk).
  Mounting is the OS's job, never Helios's.

Each support has:

- a **role**: safe (copies there count) or not (a scratch disk, a card);
- a **quota**: how much of it Helios may fill;
- a **durability score**, a small whole number. For example a USB stick
  0, a PC disk 1, a NAS on ZFS or RAID 2;
- a **preference** among supports of equal score.

These options are **library-wide data**, kept in the vault and editable
from any node. A node's own config file only seeds them the first time
the node meets the library; after that, the vault is the reference.

Known nodes, their supports and the verified copies on them persist in
the vault. They **keep counting while the node is offline**: a NAS that
is switched off still holds its copies.

## 3. Scores and rules

**A photo's score** is the sum of the durability scores of the supports
holding a verified copy, the original included. Two copies on one
physical drive count once, as today.

**The strategy** is an ordered list of rules. Each rule has:

- a Library query, in the search grammar (`rating:>=4`,
  `captured:<2015`, `flag:reject`);
- a **minimum** score: below it the photo is at risk;
- a **target** score: what the strategy works toward when there is room;
- what its copies hold (section 6).

The first rule whose query matches a photo wins. A default rule, last,
catches the rest. The owner's examples:

| Rule | Query | Minimum | Target | Why |
|---|---|---|---|---|
| Preferred | `rating:>=4` | 3 | 4 | the best photos get the most copies |
| Old | `captured:<2015` | 2 | 2 | one NAS copy is enough; the original may live only on the NAS |
| Rejected | `flag:reject` | 1 | 1 | the original alone is enough |
| Default | (all) | 2 | 3 | the original plus one copy (the PC's second disk), then a NAS copy |

## 4. Placement

Copies go toward the **most durable support with room**: from the PC to
the NAS, not from the NAS to the PC. Among equal scores, the preference
decides. Quotas are filled toward each photo's target, at-risk photos
(below their minimum) first. A full support is skipped, and the
shortfall is reported: "38 photos below their minimum: no safe support
has room".

**The owner's worked example.** A PC with two disks, and a NAS.

1. P1 is imported on disk 1 (score 1). The default rule asks for 2.
2. A copy on disk 2 brings P1 to 2: its minimum is met.
3. A copy on the NAS brings P1 to 4: its target of 3 is passed.
4. Later disk 2 fills. A new photo P2 sits at 1, below its minimum.
5. P1's copy on disk 2 is deleted to make room for P2's copy. P1 stays
   at 3 (disk 1 plus the NAS), above its minimum, **even while the NAS is
   offline**: the NAS's copy keeps counting until the NAS is declared
   lost (section 7).

## 5. Space pressure

When a support runs short, Helios frees space in this order. Each step
runs only when the one before is not enough.

**(a) Surplus copies.** Delete copies above a photo's minimum. Never
below the minimum, and never a photo's last verified copy.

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

## 6. What a copy holds

A rule says what its copies hold: **full** (every file of the photo),
**raw only**, **JPEG only**, or **low res**. A low-res copy counts toward
a "kept for viewing" level, not toward durability: a photo with only
low-res copies is viewable, not backed up, and its score does not rise.

## 7. Disaster: a support or a node lost

The user **declares** a support or a node lost. Its copies count 0 at
once, and the strategy rebuilds them elsewhere, at-risk photos first.

The declaration:

- is confirmed with its counts ("NAS lost: 12 400 photos lose a copy,
  310 fall below their minimum");
- is journaled and undoable: "it's back" verifies the copies again;
- never deletes a file.

A node that is not seen keeps counting until it is declared lost. After
N days without a sighting, a warning says so.

## 8. Decisions, not popups

Background jobs do everything they can without asking. When a setting
says `ask`, the job does not stop on a dialog: the question becomes a
**pending decision** and the job moves on.

- The **Decisions panel** groups similar decisions by kind, support and
  rule ("Delete 120 surplus copies on disk 2, default rule"), accepted or
  refused in batches.
- A refused decision is remembered until something changes (the
  photo's rule, the support's room, the copies).
- A **status-bar indicator** shows how many decisions wait. No toast per
  decision: the user opens the panel when they want.
- **One small recap toast** ends a strategy run: "240 photos copied, 12
  decisions waiting".
- A headless node exposes the same queue over the bus and the CLI:
  `decisions.list` and `decisions.answer`.

## 9. The Storage page

The Storage page lists every known node's supports, grouped by node. A
support of an offline node is greyed out and still editable: role,
durability, quota, preference, "declare lost". Edits are library-wide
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

## 12. What is reused, what changes

**Reused as it is:**

- **Verified copies and locations** (`helios_storage::strategy`:
  `record_verified`, `storage/verified`; `helios_vault::Location`): a copy
  counts once read back and matched by hash, on a strongly identified
  volume, one per physical drive.
- **The `Helios Backup/` layout and the write permission**
  (`may_write`): Helios writes only there, never to a card.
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
  library copy. It becomes an ordered list of rules with scores, and the
  original counts.
- **Roles.** Today only the backup and archive roles count, and the
  library copy never does. Now a support is safe or not, and every safe
  support counts with its score, the original's included.
- **Deletion.** Today Helios never deletes a copy; sync.md's reclaim is
  a separate, hand-started job that needs live confirmation of the other
  copies. Space pressure (section 5) deletes surplus copies by rule, with
  `ask` by default, and counts an offline node's copies.
- **Scope.** Today supports are this machine's volumes. Now they belong
  to nodes, and the vault knows every node's.

**Relation to sync.md.** Network backup uses sync's pieces rather than
its own: the transport abstraction (the SSH tunnel is a link-shaped
`SyncTransport`), the object transfer (`want` / `get`, the binary frame,
part file and hash) for copies made on another node, and the replicated
documents for supports and verified copies (`storage/volumes` and
`storage/verified` are already on sync's list). It replaces sync.md's
answer to "only backup and archive roles count" (its question 3) with
scores, and its reclaim rules (section 7) for surplus copies with
section 5 of this note.

## 13. Open questions

These come from the code; the owner's decisions do not settle them yet.

1. **Migrating today's strategy.** A library has at most one `Strategy`
   with `copies: n`. Proposed: it becomes the default rule with minimum
   and target both `1 + n` (the original on a score-1 disk, plus n
   copies), every existing backup or archive volume seeded at score 1.
   `destinations` (a role or one volume) becomes the preference among
   supports. `off_site_required` has no place in a score: drop it, keep
   it as a rule condition, or seed off-site volumes with a higher score?
2. **The `backup:` filter.** The vault measures every photo against one
   `Backups` rule (`strategy::rule`, one `copies` number for all photos),
   which feeds `backup:met`, the badges and "safe to format". With rules,
   a photo's minimum depends on which rule's query matches it, so the
   vault filter must take the rule list. A rule's own query must then not
   use `backup:` (it would depend on itself): refuse that key in rules?
3. **Safe to format.** Today a card is safe once its photos meet the
   strategy counting backup copies only. With the original counted, the
   card must never be the original that counts: a card is never a
   support, and its photos need their minimum from other supports.
4. **One disk seen by two nodes.** The NAS's disk is a local volume for
   the NAS node, and may also be a share mounted on the PC
   (`VolumeKind::Share`). It must be one support, counted once.
   `Volume::drive` ties partitions on one machine; it does not tie a
   share to the disk behind it on another node.
5. **RAID and scores.** Today a volume marked `raid` counts as one copy,
   on purpose (redundancy does not guard against deletion). A score of 2
   for a NAS on ZFS or RAID changes that. Proposed: the `raid` flag only
   seeds the score, the user sets it.
6. **Offline copies and deletion.** sync.md (section 7) refuses to remove
   a copy on the strength of an offline replica's old record; the owner's
   example deletes P1's disk 2 copy while the NAS is offline. Should a
   surplus deletion that relies on an offline copy ask for a recent
   verification (for example within the re-check period), or is "declare
   lost" enough?
7. **Sharing the storage data before sync.** Supports, rules and verified
   copies are library-wide, but the change log of sync.md (its slices 1
   to 4) is not built. Does S2 wait for it, or exchange only the storage
   documents over the link, last writer per key, until it lands?
8. **The low-res version.** Is it a new file role of the photo (beside
   raw-jpeg-pairs' master and rendering), stored in the library like an
   original, or a separate object? It is durable, so it is not a cache
   entry (`thumb.1024`).
9. **The "keep" album.** Albums carry no such mark today: a new album
   field, replicated as a register.

## 14. Slices

Each slice is small, keeps every existing test and is tested headless:
nodes in one process first, then two `helios-node` processes over a
socket pair.

- **S0, this note.**
- **B0, the config.** The headless node's config file and flags
  (section 11), seeding the supports.
- **S1, scores, rules and quotas on one node.** Durability, quota and
  preference on volumes; the rule list and its migration; the score and
  the `backup:` filter against rules; placement toward the target on one
  node.
- **B1, the link.** The SSH tunnel to a node's socket; two nodes see each
  other.
- **S2, supports known across nodes.** Nodes and their supports in the
  vault, counted while offline; the lost declaration.
- **B2, object transfer.** sync.md's `want` / `get`, so a node writes a
  copy it received from another.
- **S3, network placement.** Copies go from the PC to the NAS by score
  and room; shortfalls reported.
- **S2b, the Storage page across nodes.** Supports grouped by node,
  greyed out when offline, editable.
- **S4, space pressure.** Surplus deletion, degrading (JPEG twin, low
  res), expendable photos; the trash and the journal.
- **S5, the decisions queue and panel.** Pending decisions, grouping,
  remembered refusals, the status-bar indicator, the recap toast,
  `decisions.list` and `decisions.answer`.
- **B3 to B5.** The NAS's image map and thumbnails; the "Helios node"
  import connector; duplicates across nodes.
- **B7, packaging.** The headless node as something a NAS can run.
