# RAW+JPEG pairs: one photo, several files

Status: **analysis** (2026-11-14). The model is decided by the owner
(2026-11-14): a RAW+JPEG pair is **one photo with two files**. This
supersedes the Library note's L-C6 decision (B, a stack made at import,
2026-11-11; see [library.md](library.md)): the stacking slice that was
being built for it stops, and its reusable parts move here (section 4).
The slices at the end wait for the owner's go.

Updated 2026-11-30 (analysis, not decided): the network backup
([network-backup.md](network-backup.md)) needs to know what a "copy of
a photo" is when the photo is a pair. Section 6 now answers that,
including the degrade step and whole-folder placement. Section 11
covers duplicates, section 12 gathers one recommendation per question
in a decision table, section 13 lists what the owner still has to
choose, and section 0 records where the code stands. The sources for
section 1 are now cited.

## In short

- **A photo has files, each with a role:** the RAW is the **master**
  (the source of edits and versions), the camera's JPEG or HEIF is the
  **camera rendering**. Room for more roles: in-camera variants (crops,
  picture styles), attachments (voice memos, GPS tracks).
- **The photo's id is its master's content id**, so every field,
  version, stack, album and Library flag keyed on an image today stays
  as it is. The companion file stays a content-hashed image with its own
  locations, out of the Library on its own. A new table says which
  photo each companion file belongs to, and in which role.
- **Pairing** happens at import (the stopped slice's detection, reused)
  and after the fact ("Pair RAW+JPEG Files" / "Unpair", one undo step
  each). Photos already imported as two are merged by the same command,
  offered once.
- **Files, not photos,** for delete ("Delete JPEG Files (Keep RAW)…"),
  backups and "safe to format": every file of a photo counts.
- **Display:** one cell, a RAW+JPEG badge, the JPEG as the fast picture
  until the RAW is rendered, a toggle and a compare between the camera's
  JPEG and the edited RAW.
- **Export** renders the RAW by default, or copies the camera JPEG as is.
- **Workflows:** the item is the photo; its files ride in its envelope;
  a node or an extractor says which file role it reads.
- **Backup** (2026-11-30): copies are counted **per file**, and a
  photo's level is the lowest level among the files its rule's contents
  ask for. Degrading frees camera-file copies only where the rule no
  longer needs them, and never touches an original on its own. A photo's
  files are placed together: same folder, same support.

## 0. Where the code stands (2026-11-30, `next`)

> **Correction (2026-11-30):** before slice 6a, the backup did not see a pair's
> JPEG at all: `Vault::images()` and `all_locations()` list Library images only,
> so the JPEG was never measured, placed, re-tied to its volume or freed from
> temp. Slices 6a/6b fix this (each file takes its photo's rule; the photo is
> the placement unit).

| Part | State |
|---|---|
| Storage: `photo_files`, `FileRole`, `attach_file`, `detach_file`, `holds`, `photo_files_of` (`helios_vault::files`, SQLite migration, contract tests) | built |
| Pair and Unpair with the merge rules (`helios_vault::pairs`), detection (`helios_library::pairs`, HEIF included), "Pair RAW+JPEG Files" (`library.files.pair`), one undo step each | built |
| Health check `library.raw-jpeg-pairs`, offering to pair the pairs shown as two photos | built |
| Pairing at every import (window, folder, node, automatic and rule imports), `Report::paired`; a file already a photo's file counts as known | built |
| "Safe to format" asks `holds`: a card's JPEG of a paired photo counts as held, and is measured on its own copies | built |
| Copy contents per level (`levels::Contents`: `full`, `raw_only`, `jpeg_only`; `low_res` waits for the rendition) in each rule, measured and placed per file (slice 6c) | built |
| "Safe to format" judges each card file by its photo's rule and contents; a file not asked for is kept by its library copy (`Card::kept_single`) | built (a strategy without rules keeps its `copies` count) |
| A JPEG's EXIF (capture time, sub-seconds, offset, maker, model) read through rawler's JFIF reader (`helios_load::jpeg`), so a camera JPEG is dated like a raw; renamed pairs (capture time within 0.5 s, same camera) found after the copy (`pairs::find`) and before placement (`pairs::renamed`), placed whole (slice 6e) | built (HEIF's EXIF not read) |
| Import window: one entry per pair with an "R+J" chip; "Raw only" / "JPEG only" as a type filter of the window (not a profile option) | built |
| `pairs` profile option (`one_photo`, `raw_only`, `jpeg_only`), "left by choice" | not built |
| Library badge, `roles` fact, `has:jpeg`, files list (slice 4) | not built |
| Fast picture from the camera file, "Show Camera JPEG", the camera-look fit reading the camera file (slice 5) | not built |
| Per-file trash, "Delete JPEG Files (Keep RAW)" (slice 7) | not built |
| Export source `render` / `camera` (slice 8) | not built |
| Files in the workflow envelope (slice 9) | not built (the envelope itself is pending) |

Gaps found in what is built (the first two fixed by slices 6a and 6b):

- **The camera file falls to the default rule.**
  `helios_storage::strategy::photo_levels` measures every image of the
  vault on its own. `rule_of_images` takes each image's rule from the
  Library queries, and a camera file is not in the Library, so it gets
  the last (default) rule, whatever rule its photo matches. A photo in
  a "keep 3 copies" rule can have its JPEG measured against "keep 2".
  The fix belongs to slice 6: a file's rule is its photo's rule.
- **A pair can be split at import placement.** The import's overflow
  to temp (`keep_folders_together`) guesses each file's virtual folder
  on its own (`guess_folder`). The RAW is dated by its capture time,
  and the JPEG by the signals a picture has, so near midnight the two
  files can land in two folders. A folder that is too big is split
  file by file, and so is every folder when `keep_folders_together` is
  off: the RAW can go to the library folder and its JPEG to temp.
  Pairing runs after the copy, so the photo is still one, but its files
  sit in two places. The fix is in section 6, under "Whole folders".
- **Pairs renamed apart were never found by time (2026-11-30; fixed
  by slice 6e).** Rule 2 of section 4 (capture time within 0.5 s, same
  camera) needs both files' EXIF time, but `helios_load::look` read
  EXIF from raws only: a JPEG's signals were dated by its file time
  (`taken_from: file`), so `pairs::find` never matched it by moment.
  Now `helios_load::jpeg` reads a JPEG's EXIF from its header only
  (rawler's `Jfif`), `look` and the cheap `helios_load::shot` return
  it, and the import's placement runs `pairs::renamed` over the files
  left unpaired by name, in folders holding both sides, so a renamed
  pair gets one virtual folder and one place. HEIF's EXIF is still not
  read: a renamed RAW+HEIF pair is not found by time.

## 1. What established applications do

| Application | Model | Notes |
|---|---|---|
| Lightroom Classic | One photo, the JPEG a sidecar (default); a preference, "Treat JPEG files next to raw files as separate photos", makes two | The sidecar moves, renames and deletes with the raw; it cannot be edited or exported from the catalogue; the grid shows "CR3+JPG" |
| Capture One | Two images. "Pair RAWs and JPGs" in the import's naming only keeps one base name for both when renaming | Ratings, colour tags and keywords are not synchronised between the two; users hide JPEGs with a global filter. No native stacking of pairs found |
| darktable | Two images, grouped at import when they share a base name; the import dialog can ignore JPEGs (all of them, lone ones included); a Lua filter "prefer raw over jpeg" ignores only paired JPEGs | Group leader shown collapsed; each image has its own history |
| Photo Mechanic | One thumbnail for both files in its combined RAW+JPEG mode | Tags, ratings and deletes apply to both files (third-party description, not checked against the vendor's manual) |
| digiKam | Two items; "Group Selected Files by Filename", by hand after import | No automatic grouping at import; the group puts the JPEG on top |
| Apple Photos | One asset with two resources; the JPEG is the original until "Use RAW as Original" (Image menu, several photos at once since macOS 10.15.4) | One half cannot be deleted on its own; a file imported earlier is not paired with its twin later |
| Google Photos | Keeps both uploads; how a pair shows varies by client | No editing model for the pair (not verified) |

Sources (read 2026-11-30):
[Lightroom Classic import preferences](https://helpx.adobe.com/si/lightroom-classic/help/file-import-formats-settings.html),
[a JPEG imported in another session stays apart](https://community.adobe.com/t5/lightroom-classic/lr-classic-does-not-merge-raw-and-jpeg-while-importing/m-p/9915853),
[Capture One, pairing RAW and JPG](https://support.captureone.com/hc/en-us/articles/30110560619165-Pairing-RAW-and-JPG-files-in-Capture-One)
(refused to automated reading; summary from search excerpts),
[Capture One users asking for a stack](https://support.captureone.com/hc/de/community/posts/7818395962653-any-way-to-stack-raw-jpg-pairs-or-filter-by-multiple-variables),
[darktable import](https://docs.darktable.org/usermanual/4.6/en/module-reference/utility-modules/lighttable/import/),
[darktable grouping](https://docs.darktable.org/usermanual/development/en/lighttable/digital-asset-management/grouping/),
[darktable's import filters script](https://docs.darktable.org/lua/stable/lua.scripts.manual/scripts/official/import_filters),
[Photo Mechanic's combined mode, described by a user](https://www.jmpeltier.com/raw-jpeg-workflow-solutions/),
[digiKam: grouping by hand](https://mail.kde.org/pipermail/digikam-users/2023-May/034953.html),
[digiKam: automatic grouping requested](https://bugs.kde.org/show_bug.cgi?id=510749),
[Apple Photos: use a RAW file as the original](https://support.apple.com/en-kg/guide/photos/phtbb0eb4eb1/7.0/mac),
[Apple Photos: pairs in Catalina, a user's note](https://discussions.apple.com/docs/DOC-250002461).
Not verified: what Lightroom does with the sidecar on delete and
export (the table repeats common knowledge), Photo Mechanic's own
manual, and Google Photos. None of these applications has a backup
model that knows about pairs: they copy files, so section 6 has no
prior art to follow.

Two families: **one object with several files** (Lightroom, Photo
Mechanic, Apple Photos) and **two objects grouped** (Capture One,
darktable, digiKam). The first is what users mean by "the photo"; the
second keeps one file per object (grouped, or not even that in Capture
One), which is Helios's identity model.
The design below takes the first while keeping the second's identity
rule underneath: content ids stay per file, the photo groups them.

## 2. The model

- A **photo** is what the Library shows, marks, edits, stacks, puts in
  albums and flows through workflows. Its id is the content id of its
  **master** file.
- A **file** is a content-hashed image (`images`), with any number of
  **locations** (copies of the same bytes on several volumes, as
  today). Files of one photo are different contents; locations of one
  file are the same content. The words stay distinct in code and UI.
- A **role** says what a file is to its photo:

| Role | What | Edits | Shown |
|---|---|---|---|
| `master` | The RAW (or the only file) | yes: versions, heads | the rendered photo |
| `camera` | The camera's JPEG or HEIF of the same shot | no | fast picture, "camera JPEG" view |
| `variant` (later) | Another in-camera rendering: crop, picture style, several per photo, ranked | no | in the files list |
| `attachment` (later) | A voice memo, a GPS track, anything the shot carries | no | in the files list |

  XMP sidecars stay as today (kept beside a file, read on import): they
  are not contents of their own.
- **Marks and metadata belong to the photo**: rating, flag, labels,
  keywords, albums, rotation, title, captions. There is nothing to sync.
- **Edits belong to the master.** The camera file is read only.
- **A JPEG-only photo** has the JPEG as master. Pairing a RAW to it later
  makes the RAW the master (section 4's merge rules).

The cost of "the photo's id is its master's id": a change of master is
a re-key (pairing two photos, unpairing, deleting the RAW and keeping
the JPEG). Those are rare, explicit commands, each one undoable step,
run with the merge rules below. The alternative, a photo id apart from
any content, would re-key every table of the catalogue for every photo;
it is not worth it for pairs.

## 3. Storage

### The table

```sql
CREATE TABLE photo_files (
    image    TEXT PRIMARY KEY,   -- the companion file (an images.id)
    photo    TEXT NOT NULL,      -- the photo it belongs to (its master's images.id)
    role     TEXT NOT NULL,      -- camera, variant, attachment
    rank     INTEGER NOT NULL DEFAULT 0,
    added_at INTEGER NOT NULL,
    added_by TEXT NOT NULL       -- import, user, pair:<step>
);
CREATE INDEX photo_files_photo ON photo_files (photo);
```

- The master has no row: a photo with no row is a one-file photo, so
  nothing changes for photos without companions and the migration adds
  no row.
- `image` is the key: **a file belongs to one photo at most**. A file
  that is a photo's companion is never a master (the vault refuses).
- A companion file's own Library flag is off (`by: pair`). Every Library
  read already leaves out images not in the Library, so the companion
  disappears from the grid with no change to the queries.
- `remove_image` of a master detaches its companions first (they become
  plain images, out of the Library); of a companion, removes its row.
- The SQLite step is one numbered migration (table and index), nothing
  backfilled. Snapshots and restore carry the table like any other.

### The Store trait and the memory store

New `Store` calls, every engine checked by the vault's `contract`:

- `put_photo_file(photo, image, role, rank, at, by)`,
  `remove_photo_file(image)`;
- `photo_files(photo) -> Vec<PhotoFile>`, `photo_of(image) -> Option<(ImageId, Role)>`;
- `photo_files_of(ids) -> Vec<(ImageId, PhotoFile)>`: the windowed read's
  batch call, one query per window (the `library_scale` guard).

`MemoryStore` keeps a map from file to `(photo, role, rank)` and an index
from photo to files. The undo layer gets one more row kind (`Change`
for a photo-file row), so attaching and detaching join any step.

The vault adds `attach_file` and `detach_file` (one step each, audited),
`files(photo)` (the master first, then roles in order) and **`holds(image)`**:
true when the image is in the Library or is a file of a photo in it.
Every "is this file held by the Library" question asks `holds`, never
`in_library` (import's known check, the import window's `in_library`
fact, "safe to format", backups).

### Contract tests

- attach, read back by photo and by file, rank order;
- a file in two photos refused; a companion made master refused;
- removing a master detaches its companions; removing a companion drops its row;
- `photo_files_of` over a window returns only the window's rows;
- an attach and a detach reverted and replayed by the undo layer;
- a snapshot restored keeps the rows; an old database migrates with no row.

### Photos already imported as two

The SQL migration only adds the table. Merging existing pairs is the
"Pair RAW+JPEG Files" command (section 4) run over the whole Library:
after the upgrade, the health check finds the pairs (the same detection
as import) and offers "N RAW+JPEG pairs are shown as two photos: Pair
them", one undo step, a report of what each merge kept. Nothing is
merged without the user's word, because the merge chooses between marks.

**Merge rules** (the RAW becomes the photo, the JPEG its `camera` file):

| What | Rule |
|---|---|
| Single-valued marks (rating, flag, rotation, title, description) | The RAW's when set, else the JPEG's; a conflict (picked against rejected, two ratings) keeps the RAW's and is listed in the report |
| Set-valued marks (keywords, labels, albums) | Union |
| Stacks | The RAW keeps its stack; a JPEG in a stack is replaced there by the RAW when the RAW is in none, else removed from it |
| Edits | The RAW's versions are the photo's. The JPEG's versions stay in the catalogue under its id, hidden, and come back on Unpair; the report says how many |
| Library flag | The RAW's set (it takes the earlier date), the JPEG's cleared |
| Import history, audit | Kept per file; the merge is audited on both |

**Unpair** reverses it: the companion becomes a photo of its own, in the
Library, with a copy of the photo's marks and its own old versions.
"Delete RAW Files (Keep JPEG)" is an Unpair followed by trashing the RAW
(section 7).

## 4. Pairing

### At import

The stopped stacking slice's `pairs.rs` is reused as it is for
detection: same folder and, in order,
1. the same name apart from the extension, case ignored;
2. else, renamed copies: EXIF capture time within 0.5 s and the same
   camera, with no other candidate at that moment.

Additions:
- **HEIF/HIF** as a camera file (a `Heif` kind in the import profile's
  `Kind`, read by the loader for previews);
- **dual-slot cards:** the RAW on one card, the JPEG on the other. Same
  name and same time across the import's sources, not only the same
  folder, when both cards are in one import; across two imports, the
  after-the-fact command finds them (rule 2 without the folder);
- **several JPEGs per RAW** (in-camera crops, styles): the one with the
  same name is `camera`, the others `variant`, ranked by name. The first
  slices pair one JPEG and leave the others as photos.

The import's post-step (`pairs::brought`, already in the import's undo
step and its report) attaches instead of stacking. A file brought that
is already a companion counts as known.

### The import profile option

`stack_pairs` becomes **`pairs`**: `one_photo` (default), `raw_only`,
`jpeg_only`, and it stays threaded through the profile, the node's
`library.import` schema, automatic and rule imports and the profile
editor. `raw_only` and `jpeg_only` leave the other file where it is: on
a card, those files are listed as **left by choice** and do not stop
"safe to format" (the user chose to drop them); the card's report says
how many.

The option is **connector-declared**: the import window knows only
connectors. A connector whose items carry a `group` (the connector
contract's pair) declares the option; one that never sees pairs (a
cloud service of JPEGs) does not show it.

### After the fact

- **Pair RAW+JPEG Files** (`library.pairs.pair`): on the selection, or
  the whole Library from the health check; finds pairs by the rules
  above, or pairs exactly two selected photos (one RAW, one JPEG or
  HEIF) when told to. One undo step, the merge rules of section 3.
- **Unpair** (`library.pairs.unpair`): the selected photos' companion
  files become photos again. One undo step.

## 5. Display

- **One cell per photo.** A badge declared through the badge contract
  ([thumbnail-badges.md](thumbnail-badges.md)): text "R+J", bottom
  right, neutral, over a new cached fact `roles` (`{ fact = "roles",
  has = "camera" }`), filled by the windowed read's `photo_files_of`.
  The import window's "R+J" keeps its own fact (the item's group).
- **Filter:** `has:jpeg` (photos with a camera file) and `-has:jpeg`
  in the search field, through the vault query.
- **Fast picture:** the thumbnail reads the RAW's embedded preview when
  it is large enough (as today), else the camera file, DCT-scaled. The
  loupe shows the camera file until the RAW render is ready, then the
  render. When the RAW is offline and the JPEG present, the JPEG is
  shown, with the offline badge. The thumbnail cache stays keyed by the
  photo (its master's content and version).
- **Camera JPEG view:** a loupe toggle "Show Camera JPEG" (the file as
  the camera wrote it) and a Compare pair "Camera JPEG | Edited", for a
  photo with a `camera` file. The files list (info panel) shows each
  file with its role, kind, size and presence.
- **Camera look:** the fit reads the `camera` file when there is one
  (full size, the maker's own rendering) and the embedded preview
  otherwise. An in-camera crop frames differently: the fit's framing
  gate already refuses it.

## 6. Storage safety: backups and "safe to format"

Rewritten 2026-11-30 for the network backup (analysis, not decided).
The network backup counts verified copies per class against a rule's
levels, says what a rule's copies hold (full, raw only, JPEG only, low
res), frees space by degrading (S4) and places whole folders (S7). Each
of these has to say what it does with a photo that has two files.

### 6.1 What a copy of a photo is

**Copies are counted per file.** Each file of a photo (the master, the
camera file, later variants and attachments) has its own locations,
verified by its own content id, as every image has today. A rule's
**contents** says which of a photo's files its levels ask for:

| Contents | Files the level asks for | Other files |
|---|---|---|
| `full` (default) | every file of the photo | none |
| `raw_only` | the master | the camera file and variants: no copy made, existing backup copies are surplus |
| `jpeg_only` | the camera file; a photo with none, its master (a JPEG-only photo's master is its JPEG; a RAW-only photo has nothing else to copy) | the master of a pair: no copy made |
| `low_res` | the `rendition:low` file | counts only toward a "kept for viewing" level (network-backup.md, section 6) |

**A photo meets a level when every file the contents ask for meets
it.** Its state is the lowest of those files' states. This is the
earlier "worst of its files", limited to the files the rule asks for.
The badges, the `backup:` filters and "safe to format" read that state.

Options considered:

- **A. Per file, the lowest wins (recommended).** Losing any one support
  loses at most one copy of each file, so the photo's level drops by
  one, exactly as for a one-file photo. Verification, `distinct_nodes`
  and offline copies stay per image, as built.
- **B. Per support: a support counts as one copy of the photo only when
  it holds every asked file.** Stricter, and it makes restoring simple,
  but a RAW on disks 1 and 2 with its JPEG on disks 3 and 4 counts as
  zero copies, while it survives any one loss. It also needs a second
  counting path beside the per-image one.
- **C. The master only; the camera file follows if it can.** Simple,
  but `full` would then mean nothing for the JPEG, and "safe to format"
  could let a card go with a JPEG's only copy.

**A file's rule is its photo's rule.** A camera file is not in the
Library, so a Library query never matches it. `rule_of_images` has to
map each file to its photo (`photo_of`) and take that photo's rule.
Today the camera file falls to the default rule (section 0).

**What a copy does not hold.** Edits, marks and versions are vault
data, and the vault's own backup carries them across nodes
(network-backup.md, section 7). A `raw_only` copy loses no edit. XMP
sidecars travel with the file they sit beside, as today.

**Restoring** a photo from a `raw_only` copy brings back its master.
The camera-file row stays, and the files list shows that file as
missing, so the photo is whole again once a copy of the JPEG turns up.

### 6.2 Degrade: dropping the JPEG twin

Network-backup.md's step (b) "drop the JPEG twin of a RAW+JPEG pair"
needs a rule that says when the twin may go. If the contents are
`full`, the camera file has to meet the minimum like the master, and
dropping its extra copies is only step (a), surplus copies. Degrading
means **asking for less than `full` under pressure**.

- **A. Contents per level (recommended).** The minimum and the target
  each carry their own contents, with `full` / `full` as the default. A
  rule "target full, minimum raw only" lets step (b) free every backup
  copy of the camera files, down to the minimum's contents, while the
  target keeps asking for them when there is room. Nothing degrades
  unless a rule says so, and the result is measured like every other
  level.
- **B. A per-rule switch `degrade: drop_camera`.** Under pressure, the
  rule's contents fall to `raw_only`. This amounts to A with fewer
  words, but the minimum the user sees is no longer the one applied.
- **C. Always allowed.** Under pressure, any pair's camera copies may
  go, whatever the rule. Simple, but `full` would stop being a promise.

What degrade never does, whichever option is picked:

- **It never deletes an original.** Degrading frees only Helios's own
  copies under `Helios Backup/` (the backup note's deletion rule). It
  never deletes the camera JPEG in the library folder. Deleting that
  file is the user's "Delete JPEG Files (Keep RAW)…" (section 7). The
  backup may at most *propose* it in the Decisions panel ("Free 41 GB:
  delete the camera JPEGs of 6 200 photos whose rule asks for none"),
  accepted as a batch and never `auto` (owner choice, section 13).
- **It never removes the last copy of a file,** the same rule as "a
  photo's last verified copy".
- A JPEG-only or RAW-only photo has no twin, and step (b) passes it by.
- Offline copies count as section 5 of the backup note says: an action
  that relies on an offline node's copy waits in the Decisions panel.

**The low-res rendition** (`rendition:low`, decided in the backup note,
section 13) is a file of the photo with its own role. It is rendered
from the master's current head. When the head changes, the rendition
is out of date: it still counts for viewing, and the next backup run
renders it again. When the master is offline, the display uses the
rendition first, because it shows the edit, then the camera file, then
the cached thumbnail.

### 6.3 Placement and whole folders

**The unit of placement is the photo, never a file.**

- **At import (S7).** Pairs are found before placement: detection is
  pure, over paths and EXIF. A pair gets one virtual folder, its
  master's (the RAW's capture time), and `split` gets photos, not
  files, as its units. Even with `keep_folders_together` off, a pair
  then goes whole to the library folder or whole to temp. A folder too
  big for any room is split between photos, never inside one.
  Dual-slot cards in one import pair across sources, and the JPEG
  follows the RAW's folder.
- **Backup runs (S3).** The plan places a photo's asked files together:
  the same support in the same run, under the same folder of
  `Helios Backup/` (the master's library path; each file keeps its
  name). A support short of room for the whole photo is skipped for
  it, and the shortfall names the photo, never half of it. Counting
  stays per file (6.1), so a pair that ended up split (an old copy, a
  file restored by hand) is still counted right.
- **Room** for a photo is the sum of the sizes of the files its
  contents ask for.

### 6.4 "Safe to format"

A card file counts as held when `holds` says so (built). It is then
measured against **what its photo's rule asks of its role**:

- a file the contents ask for must meet the minimum, as today;
- a file the contents do not ask for (the JPEG under `raw_only`) counts
  as kept once its library copy is verified. The card's report adds "N
  camera JPEGs kept in one copy only (rule: raw only)";
- files left on the card by the import profile (`pairs: raw_only`) are
  "left by choice": they never block, and are counted apart (section 4).

### 6.5 What the backup needs from this note

- `photo_of(file)` for the rule, and `files(photo)` for placement (both
  built);
- the contents enum in the rule, per level (S1's rule list gains a
  field);
- detection before the import's placement (`helios_library::pairs`
  already is pure).

## 7. Delete, remove, trash

- **Remove from Library** removes the photo; its companion files go with
  it (they were never in the Library on their own). Undo brings both.
- **Move to Trash…** trashes every file of the photo (every location of
  each, as today), through the same journaled job.
- **Delete JPEG Files (Keep RAW)…** (`library.images.trash` with
  `roles: ["camera"]`): trashes only the camera files of the selection,
  detaches them, and writes the detached rows into the trash job's
  document so a restore can attach them again. Asked first with the
  count, refused on cards and backups as today.
- **Delete RAW Files (Keep JPEG)…**: Unpair, then trash the RAWs; the
  question says the RAWs' edits go with them.
- Trash is not a history step (as today); detaching through Unpair is.
- **Backup copies of a deleted file** are not deleted with it. Once the
  file belongs to no photo, its copies under `Helios Backup/` count for
  no rule, so they are surplus, and the backup's step (a) frees them
  under its own settings (`backup.surplus.delete`, `ask` by default).
- **"Delete deletes both, or asks which"** (2026-11-30): Move to Trash
  takes every file and does not ask which, as in Apple Photos and
  Lightroom's sidecar model. Deleting one side has its own command, so
  the common culling step ("drop the JPEGs") never goes through a
  question on every delete.

## 8. Export

The export settings gain a **source**: `render` (default: the master's
current head, as today) or `camera` ("Export camera JPEG as is": the
camera file's bytes copied, named by the pattern, its own extension).
A photo with no camera file under `camera`: its master is copied when
it is a JPEG with no edit, else rendered; the report counts each case.

## 9. Workflows and extractors

- **The item that flows is the photo** (one envelope per photo, the
  diagram-items model). Its envelope carries its files:
  `files: [{ role, image, kind }]`, so no node splits or joins a pair.
- A node or an extractor declares **which file it reads**: `master`,
  `camera`, or a preference (`fast`: the camera file, else the master's
  preview; `accurate`: the master). The run's read order then picks a
  location of that file, as `read_order` does today.
- Extractor results are cached by the **file's** content id and the
  extractor's version: valid whatever the pairing, and two photos never
  share a cache by accident.
- Routers get facts over files: `roles has camera`, `master kind raw`.
- The camera file is the reference a look fit reads: it is in the
  envelope, so no register is needed for it.

## 10. Node and MCP

- `library.*` reads of a photo (the windowed read, `library.fields.get`)
  add `files: [{ role, image, kind, ext, size, presence }]`, the master
  first.
- New commands: `library.pairs.pair`, `library.pairs.unpair`,
  `library.files.list` (a photo's files with their locations);
  `library.images.trash` gains `roles`; export gains `source`;
  `library.import` takes `pairs`.
- An agent addresses a photo by its id and a file by its role; a file's
  own id is there for reads, never needed to act.
- As built, pairing is `library.files.pair` (with `exact` and `all`),
  not `library.pairs.pair`; the names above are the plan's, and the
  slices that remain follow the built name (`library.files.unpair`).

## 11. Duplicates

Exact duplicates stay **per file**: a file whose content id the vault
already has is a duplicate, whatever the photo (the import's `skip`,
`keep`, `ask` policies and the Duplicates panel, as built). The pair
adds these cases:

| Case | Today | Recommended |
|---|---|---|
| A pair imported again, both files known | both counted known; the JPEG through `holds` (built) | as built; the Duplicates panel shows the pair as one line ("IMG_0003.CR2 + JPG") |
| The RAW new, its JPEG known as a lone photo (imported alone earlier, a `jpeg_only` profile, a phone transfer) | two photos; the health check offers to pair them | as today: the merge chooses between marks, so it waits for the user's word (the health check now, the Decisions panel once it exists); never merged silently at import |
| The JPEG new, its RAW known as a lone photo | same | same |
| The camera JPEG and a later export of the photo | different contents, not duplicates | as today; a future look-alike finder must skip a photo's own files (a camera JPEG always looks like its RAW) |
| One pair imported on two nodes | the same photo id on both (the master's content id), the same file ids | nothing to do: sync and the backup see one photo |
| A pair on one node, its JPEG alone on another (`jpeg_only` profile there) | two photos (two masters) once the libraries meet | the cross-node duplicate step (backup note, B3 to B5) runs pair detection over what it brings together and offers the merge like the health check |

The last case is the one re-key that can come from the network rather
than from the user. Its merge is the same pure function as Pair
(section 3), so a node needs nothing new to do it, only to offer it.

## 12. Decision table (decided by the owner, 2026-11-30)

| Question | Options | Recommended |
|---|---|---|
| One photo or two | A one photo, several files; B two photos in a stack; C a choice per import profile | **A** (decided by the owner, 2026-11-14) |
| Ratings, flags, labels, keywords | A on the photo, shared by construction; B per file, synchronised | **A** (decided with the model): nothing to sync |
| Edits | A on the master, the JPEG read only (preview, camera view, look reference); B editable on either side | **A** (decided with the model) |
| Delete | A Move to Trash takes every file, with separate commands for one side; B ask which on every delete | **A** (section 7) |
| Export | A `render` (default) or `camera` as is; B render only; C also `original` (the master's bytes) | **A**; `original` later, when someone asks for it |
| Diagram inputs | A the photo is the item and its files ride in the envelope; B one item per file, with split and join nodes | **A** (section 9): nodes and extractors declare the role they read |
| What a copy of a photo is | A per file, the lowest of the asked files; B per support holding every file; C the master only | **A** (6.1), with the file's rule taken from its photo |
| Copy contents | `full`, `raw_only`, `jpeg_only`, `low_res`, per rule (backup note) or per level | **per level**, `full` / `full` by default (6.2) |
| Degrade: drop the JPEG twin | A down to the minimum's contents; B a per-rule switch; C always allowed | **A**; backup copies only, never an original |
| The original JPEG under pressure | A never touched by the backup; B proposed in the Decisions panel; C deleted `auto` | **B**, never `auto` (owner choice) |
| Placement and whole folders | A the photo is the unit, one folder, one support; B files placed on their own | **A** (6.3) |
| Duplicates | per file, plus the merge offered for half-known pairs | as in section 11 |

## 13. Decided by the owner (2026-11-30)

The owner took every recommendation of this note:

1. Lightroom's "treat as separate photos" is not offered as a profile
   choice; Unpair covers the need.
2. The one-time merge of existing pairs is offered by the health check.
3. The JPEG's hidden versions after a merge are kept for Unpair.
4. Variants (several JPEGs per RAW) show only in the files list.
5. Metadata is written back to the RAW's sidecar only.
6. Copy contents live **per level**: the minimum and the target each
   have their own (`full` / `full` by default).
7. The original camera JPEG under space pressure is **proposed as a
   batch decision** in the Decisions panel, never deleted `auto`.
8. A pair's copies are counted **per file, the lowest wins**.
9. A JPEG-only photo under `raw_only` gets its JPEG master copied: it is
   the only original.
10. An offline master shows the **low-res rendition first** (it carries
    the edit), then the camera JPEG.

## 14. Slices

Each slice is one PR, with its node command and its tests.

1. **Storage.** `photo_files` in the `Store` trait, `MemoryStore` and
   SQLite (one migration), the undo row kind, `attach_file`,
   `detach_file`, `files`, `holds`. Tests: the contract tests of
   section 3 on both engines; the migration from the current schema;
   a snapshot round trip.
2. **Pair and Unpair, and the merge of existing pairs.** The merge rules
   as a pure function over two photos' rows, `library.pairs.pair` and
   `.unpair`, one history step each; the health check's offer. Tests:
   the rules table case by case; undo restores two photos with their
   marks, stacks and albums; Unpair brings back the JPEG's versions.
   *Built 2026-11-14:* `helios_vault::pairs` (the rules, the vault's
   `pair` and `unpair`), `helios_library::pairs` (detection, reused from
   the stacking slice, HEIF included), the health check
   `library.raw-jpeg-pairs` whose fix runs the desktop's
   `library.files.pair` over the whole Library. A mark of no value (0
   stars, no flag, rotation 0, an empty text) counts as unset; albums
   and the quick collection follow the stacks' rule (the JPEG's place
   goes to the RAW).
3. **Pairing at import.** `pairs.rs` attaches instead of stacking;
   `pairs` replaces `stack_pairs` in the profile, the node schema,
   automatic and rule imports and the editor; HEIF; "left by choice".
   Tests: an import fixture (same name, renamed by time, HEIF, a lone
   JPEG), the import undone, the profile round trip, the node's
   rule-path import, a re-import counting the JPEG as known.
   *Started 2026-11-15:* every import (the window, a folder, the node's
   `library.import`, automatic and rule imports) makes the pairs among
   the files it brought into the Library one photo each, in its own undo
   step (`Report::paired`); a file already a photo's file is held, never
   flagged a photo again; "safe to format" asks `holds`. The `pairs`
   profile option (`raw_only`, `jpeg_only`), HEIF reading and "left by
   choice" remain.
4. **Library read and display.** `files` in the windowed read, the
   `roles` fact, the "R+J" badge, the `has:jpeg` filter, the files list.
   Tests: `library_scale`'s query counts unchanged; a badge snapshot; the
   filter through the vault query.
5. **Fast picture and the camera view.** Thumbnail and loupe fallback to
   the camera file, the offline case, "Show Camera JPEG", Compare's
   pair; the camera-look fit reads the camera file. Tests: the source
   choice as a unit test; a snapshot of the toggle; the fit's input pick.
6. **Backups and "safe to format".** Split on 2026-11-30 to follow the
   backup note's slices (section 6):
   - **6a, a file's rule is its photo's** (a fix, no choice needed):
     `rule_of_images` maps a camera file to its photo's rule; a photo's
     state is the lowest among its files. Tests: a pair under a
     stricter rule than the default, its JPEG measured against it; a
     card with a pair whose JPEG is short stays unsafe. *`holds` in card
     safety: built.*
   - **6b, a pair placed whole at import** (a fix): detection before
     the overflow split, one virtual folder per pair (the master's),
     the photo as `split`'s unit. Tests: a pair across midnight, a
     folder too big for any room, `keep_folders_together` off.
   - **6c, copy contents** (with backup S1's rules, after question 6):
     the contents enum, per level, in the rule; placement asking only
     for the asked files, together on one support. Tests: `full`,
     `raw_only`, `jpeg_only` on a pair, a JPEG-only and a RAW-only
     photo; a support short for the whole photo skipped.
     *Built 2026-11-30:* `levels::Contents` and `LevelContents` in the
     rule (`contents`, left out when `full` / `full`), `PhotoLevel::asked`
     and `backup::Photo::asked`; a level that does not ask for a file is
     met for it. A file whose only copy waits on temp is placed as if
     asked, so it can leave temp. "Safe to format" (section 6.4) judges
     each card file by its photo's rule, its contents included. The card's
     wording for `kept_single` and the rule editor's contents choice
     remain.
   - **6d, degrade by the JPEG twin** (with backup S4, after questions 6
     and 7): step (b) freeing camera copies down to the minimum's
     contents; the batch proposal for originals once the Decisions
     panel exists (S5). Tests: no degrade under `full` / `full`; never
     the last copy; an offline copy asking.
   - **6e, renamed pairs** (a fix, section 0's last gap): a JPEG's
     EXIF read (time, sub-seconds, offset, maker, model), the renamed
     rule before placement. *Built 2026-11-30:* `helios_load::jpeg`
     through rawler's JFIF reader, `helios_load::shot`,
     `pairs::renamed` in the import's `paired_files`; a picture's
     signals keep `hashed: picture`. Tests: the EXIF read from a JPEG
     made in the test; renamed files 0.3 s apart of one camera pair,
     0.8 s apart or another camera do not; a renamed pair placed whole
     by a backup.
7. **Per-file trash.** `roles` on the trash job, the two commands, the
   restore re-attaching. Tests: the `Bin` folder fixture, the job
   replayed after a kill, refusals.
8. **Export source.** `render` or `camera` in the settings and the plan.
   Tests: the plan for a pair, a JPEG-only photo, a RAW-only photo.
9. **Workflows.** Files in the envelope and the file-role choice for
   nodes and extractors, once the diagram-items envelope exists. Tests:
   a run over a pair reading each role; the extractor cache keyed by
   file.

**Order (2026-11-30, recommended).** 6a and 6b first: they are fixes to
what is built and wait for no answer. 6c goes with the backup's rule
list (S1), and 6d with S4. Slices 3 (the profile option), 4, 5, 7 and 8
follow in the Library's queue, and 9 waits for the diagram envelope.
