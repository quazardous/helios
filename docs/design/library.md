# The Library focus: managing photos

Status: **decided** (2026-11-11): the owner accepted every
recommendation of section 5 (L-C1 to L-C9) and asked to start slice L1.
The inventory describes the code on `next` as of that date.

The Library focus is how Helios manages its photos: browsing and finding
them, acting on many at once, their metadata, stacks and versions, where
their files live, and all of it at the scale of a working photographer's
archive (100,000 photos and more). It is one of the foci of
[windows.md](windows.md): the "Library" focus over the whole library
(P10), and the library view that every other focus shows, filtered to its
scope.

What already exists is described in [../library.md](../library.md)
(import, the image map, duplicates, stacks, culling, storage, backups),
[cache.md](cache.md) (the cache service),
[../storage-backup-research.md](../storage-backup-research.md) and
[../import-research.md](../import-research.md). This note does not repeat
them; it inventories, compares with the established applications, and
proposes the next slices.

## In short

- **Strong today:** import (referenced or copied, duplicates by content,
  darktable sidecars and `library.db` as versions and marks), the image
  map, volumes, offline and missing photos, backups with verified copies,
  "safe to format", catalogue snapshots, the health check, culling marks
  as undoable field commands, stacks proposed and accepted, a virtualised
  grid with thumbnails in view first.
- **Missing for a library:** sorting (the grid is in content-hash order),
  capture time and camera data as queryable fields, folders, collections
  and saved searches, a keyword tree, file operations (rename, move,
  delete, rotate), metadata viewing and writing back, versions in the
  grid, and a library read that does not touch every photo's row and
  file on each refresh.
- **The first slices** are the plumbing every other one needs: a library
  read that scales, capture metadata indexed, sorting, the filter as one
  vault query. Then the browse tree (folders, collections, saved
  searches), then the actions on many photos, then metadata and versions.

## 1. Inventory

### Where the code is

| Area | Files | State |
|------|-------|-------|
| Catalogue (vault) | `crates/helios-vault/src/lib.rs` (images, locations, import, repair), `fields.rs` (field specs, commands, `Query`, `Order`), `catalog.rs` (cursors, fetch, refresh, apply), `stacks.rs`, `versions.rs`, `sightings.rs` (the image map, the Library flag), `undo.rs`, `changed.rs` | built |
| SQLite engine | `crates/helios-vault-sqlite/src/lib.rs`, `migrate.rs` (tables `images`, `locations`, `fields` indexed on `(name, number)`, `versions`, `documents`, `sightings`, `folders`), `snapshot.rs` | built |
| Library operations | `crates/helios-library/src/import.rs`, `rename.rs` (rename patterns for import), `signals.rs` (capture time, exposure, frame number, perceptual hash), `stacks.rs` (`stacks.suggest`), `darktable.rs`, `map.rs` and `map_job.rs` (image map), `thumb_check.rs` (files changed outside), `backup.rs`, `export.rs` | built |
| Storage | `crates/helios-storage/src/` (`detect.rs` volumes, `registry.rs`, `scan.rs`, `strategy.rs` backups, `exclude.rs` blacklist, `marker.rs`) | built on Linux; Windows and macOS list no volumes yet |
| XMP | `crates/helios-xmp/src/` (darktable sidecars read: history, blend, drawn masks, iop order, legacy) | read only |
| Thumbnails | `crates/helios-thumbs/src/` (`read.rs` embedded previews, `cache.rs` disk cache keyed by content and version, `pool.rs` loader, in view first) | built |
| Cache service | `crates/helios-cache/src/` (`service.rs`, `lru.rs`, `flight.rs`) | slices 1 to 3 of [cache.md](cache.md) |
| Health | `crates/helios-health/src/backup.rs`, `checks.rs`, `snapshots.rs` | built |
| Desktop library | `crates/helios-gui/src/library.rs` (the view over egui-pop's library widgets: entries, filter to query, badges, thumbnails, Compare heads), `library_history.rs` (library undo), `persist.rs` (`read_library`, `fill_library`, stacks, decisions), `shell/focus.rs` (the library view is the focus's) | built |
| Widgets | egui-pop `egui-pop-views/src/library/` (`grid.rs` virtualised grid and filmstrip, `filter.rs` search field and chips, `marks.rs`, `tags.rs`, `compare.rs`, `plugin.rs` steps) | built, upstream crate |

### Browse and find

- **Grid and filmstrip:** egui-pop's virtualised `ThumbGrid` (a hundred
  thousand cells cost a screenful), shared selection, rubber band, `+`
  and `-` sizes, captions and overlays, Enter or a double click opens the
  image. Thumbnails come from the disk cache, else the raw's embedded
  preview, the cells in view first (`Library::set_on_view`).
- **Search field:** words (name or tag), `rating>=N`, `label:`, `flag:`,
  `tag:`/`#tag`, `date:a..b`, `backup:met|short|unverified|none`, chips.
  Rating, labels, flags and tags become a vault `Query`
  (`library::query_of`); words, dates and backup status are matched in
  the window over what was loaded.
- **Dates are the file's modification day**, not the capture time
  (`persist::read_library` reads `fs::metadata`). The capture time is
  measured at import (`helios_library::signals`), but stored in a
  signals document, not as a field a query can use.
- **Sort:** none for the user. `Order` has `Id` (the content hash: a
  random order to a person) and `RatingDesc`; the grid shows `Id`.
- **Collections and folders:** none. A workspace template's scope is a
  `QueryDesc` (rating, labels, flags, tags: `helios-template`), the only
  saved filter. No folder tree, no albums, no recent collections.
- **Saved searches:** none beyond the template's query.
- **Imports** (2026-11-14): each import of the import history keeps the
  photos it brought in (`helios_library::import_history`, `images`). The
  Library's Imports section lists them, newest first (when, source,
  count); a click scopes the grid to one (an `import:<id>` term, the
  vault's `import` rule), with the other filters, nothing copied or
  moved. Smart albums take `import` (`in`, `not_in` a session) and
  `imported` (a time, `within` a period). After an import the user
  started, the Library shows its session with its photos selected
  (`import.show_in_library`, on by default; never an automatic import's,
  and while the user edits a photo its notice offers it). The import
  window's History entries have "Show in Library"
  (`library.importSession`), and "Run Workshop…" (`library.runWorkshop`,
  grid menu and Edit menu) runs `workshop.run` on the selection.

### Act on many photos

| Action | State |
|--------|-------|
| Select | grid selection (click, Shift, Ctrl, rubber band, Ctrl+A in the grid); select none, invert, same day or stack (L7) |
| Rate, flag, colour label | built: `vault.rate.N`, `vault.flag.*`, `vault.reject`, `vault.label.*`, on the selection, auto-advance, one undo step each |
| Tag | built: tag input with completion; tags are flat strings (`places|France|Lyon` kept as one tag from darktable) |
| Title, description | fields exist in the vault (`fields.rs`), filled by importers; no editor in the window |
| Copy files out, paste files in | built (`library.copyFiles`, `library.pasteFiles`) |
| Export | built (`library.export`, one or many) |
| Remove from Library | in the vault (`Vault::set_in_library`, used by import undo); **no command** in the window |
| Rename, move, copy on disk | none after import (import renames by pattern: `helios_library::rename`) |
| Delete or trash | Remove from Library (L8, the flag, undoable); Move to Trash… and Delete Rejected… (L8, the system trash, a journaled job) |
| Rotate | none in the library; EXIF orientation is read for display (`helios-load/src/colour.rs`) |
| Copy and paste edits, marks | edits: the clipboard design ([clipboard.md](clipboard.md)); marks between photos: `library.marks.copy` and `.paste`, merge or overwrite (L7) |

### Metadata

- **Read:** camera, lens and capture time per sighting; rawler gives the
  camera metadata to the loader. No EXIF or IPTC panel; ISO, aperture,
  shutter, focal length are not stored for queries.
- **Keywords:** flat tag strings, no tree, no synonyms, no rename.
- **darktable sidecars:** read thoroughly at import (`helios-xmp`), each
  `.xmp` and `_NN.xmp` a version, `library.db` through the bundled
  importer plugin. Files changed outside Helios are detected
  (`thumb_check`, a "changed" badge).
- **Writing back:** nothing is written into or beside a photo. Marks and
  edits live in the catalogue only (backed by snapshots).

### Stacks, duplicates, versions

- **Exact duplicates:** one image per content hash; import skips, keeps
  or asks (Duplicates panel).
- **Near duplicates:** signals measured at import; `stacks.suggest`
  proposes bursts and brackets, a person accepts (Stacks panel). Stacks
  collapse in the grid (S toggles), one level, dissolvable.
- **Manual stacks:** `library.stacks.dissolve` exists, but no "group the
  selection" command (Ctrl+G in Lightroom and darktable).
- **Versions:** each edit step is a version; darktable duplicates are
  heads of the one image (2026-10-29: plain heads). The grid shows one
  cell per image; heads show only in Compare (`Library::Heads`). No
  "duplicate" (virtual copy) command.
- **RAW+JPEG pairs:** today two images; decided (2026-11-14): one photo
  with two files, see [raw-jpeg-pairs.md](raw-jpeg-pairs.md).

### Storage

All built and documented in [../library.md](../library.md): volumes with
roles, offline and missing badges, `repair` relinking by content,
forgetting folders and volumes, the blacklist, the backup strategy and
job, per-photo backup badges and filters, "safe to format", catalogue
snapshots and restore, the Storage page and the health check's backup
and catalogue checks. Missing: a folder view of what is where, moving a
folder (relocation) from Helios, and "find this missing folder" for a
volume whose path changed in a way `repair` does not see.

### Performance at scale

- **The library read** (`persist::read_library`) fetches every row of
  the Library at once, then for each photo calls `Vault::locations` (one
  query) and `std::fs::metadata` (one stat, possibly on a network share
  or a sleeping disk), on the window's start and on every refresh (after
  an import, a scan that changed presence, a backup). At 100,000 photos
  that is 100,000 queries and 100,000 stats per refresh, and the whole
  `Vec<Entry>` rebuilt.
- **Matching in the window:** words, dates and backup status filter the
  in-memory entries; the backup statuses are read for the whole Library
  on each refresh (`strategy::statuses`).
- **The grid itself** is virtualised and holds textures under a budget
  (`system.cache.textures`); the disk thumbnail cache has a 2 GiB limit,
  content-addressed, with LRU. The cache service ([cache.md](cache.md))
  will own the tiers; its later slices (thumbnail textures as one entry
  at several sizes, the head renders under a budget) matter for long
  scrolls.
- **The vault** has cursors (`open_cursor`, `fetch` by range,
  `refresh` with a delta, `rank_of`): the building blocks for paging and
  incremental updates exist, unused by the window.

## 2. Established applications

What users expect, by application. Keys are the defaults; all are
rebindable in each application.

### darktable lighttable (the fork's sources)

- **Keys:** 0 to 5 stars, R reject (`src/libs/tools/ratings.c`); F1 to
  F5 colour labels red, yellow, green, blue, purple
  (`src/libs/tools/colorlabels.c`); Ctrl+A, Ctrl+Shift+A, Ctrl+I select
  all, none, invert (`src/libs/select.c`); Ctrl+D duplicate, Ctrl+Shift+D
  duplicate virgin, Ctrl+G group, Ctrl+Shift+G ungroup, Delete remove
  (`src/libs/image.c`); Ctrl+T tag, Alt+T redo last tag
  (`src/libs/tagging.c`); Ctrl+K collection history
  (`src/libs/collect.c`); X culling, F sticky preview, W full preview
  held, Ctrl+W with focus detection (`src/libs/tools/lighttable.c`);
  I show image information held; Home, End, Page Up and Down, with Shift
  to extend the selection (`src/views/lighttable.c`).
- **Collections:** a stack of rules, each a property and a pattern,
  combined with and, or, except: film roll, folder, file name, camera,
  lens, aperture, exposure, focal length, ISO, day, time, import, change,
  export and print dates, geotagging, aspect ratio, tag, colour label,
  metadata fields, grouping, local copy, history, module used, rating,
  white balance, flash, dimensions, duplicates and more
  (`src/common/collection.h`, `DT_COLLECTION_PROP_*`). Recent collections
  (ten by default) and presets act as saved searches. A separate
  "filters" module adds quick ranges (rating, colour, text search, date)
  and the sort order (several keys).
- **Selected images module:** remove, delete (to the system trash by
  default, `send_to_trash`), move, copy, create HDR, duplicate, rotate
  90° each way, reset rotation, copy locally and resync (for offline
  volumes), group, ungroup; metadata copy, paste (merge or overwrite) and
  clear for ratings, colours, tags, geotags and text; refresh EXIF.
- **Sidecars:** `write_sidecar_files` never, after edit, or on import
  (the default), `file.ext.xmp` with the whole history; a crawler finds
  sidecars newer than the database at start (`run_crawler_on_start`).
- **Best at:** query power (any property, combined), and the sidecar as
  an emergency backup of every edit.

### Lightroom Classic, Library module

- **Keys:** G grid, E loupe, C compare, N survey, D develop; 0 to 5
  stars, P pick, X reject, U unflag, 6 to 9 colour labels; Caps Lock
  auto-advance; Ctrl+' virtual copy; Ctrl+G stack, Ctrl+Shift+G unstack,
  S expand or collapse a stack; Ctrl+[ and Ctrl+] rotate; F2 rename;
  Backspace remove or delete (a dialog asks: remove from the catalogue,
  or delete from disk to the trash), Ctrl+Backspace delete rejected
  photos; B add to the target (quick) collection; Ctrl+K keywords;
  `\` the filter bar; Ctrl+F text search; Ctrl+S save metadata to file;
  Shift+Ctrl+Alt+C copy settings, etc.
- **Browse:** Folders panel (volumes with free space, folders with
  counts, missing folders marked with a question mark, "Find missing
  folder", "Synchronize folder", "Show in Explorer/Finder", folders moved
  by drag and drop on disk), Collections (manual collections, smart
  collections from rules, collection sets, one quick collection), the
  filter bar (text, attribute, metadata columns that narrow each other,
  presets), sort by capture time, added order, edit time, rating, pick,
  label, file name, file type, aspect, user order (in a folder or a
  manual collection).
- **Metadata:** EXIF shown, IPTC edited with templates, keyword list with
  hierarchy, synonyms and export flags, keyword sets, painter tool;
  "automatically write changes into XMP" off by default, Ctrl+S on demand;
  metadata conflicts badged when the file changed outside.
- **Best at:** the folder tree tied to the disk, smart collections, the
  quick collection, and the keyword hierarchy with synonyms.

### digiKam

- **Keys:** Ctrl+0 to Ctrl+5 stars; Alt+0 to Alt+3 pick labels (none,
  rejected, pending, accepted); Ctrl+Alt+0 to Ctrl+Alt+7 colour labels
  (none, red, orange, yellow, green, blue, magenta, grey) (digiKam's
  shortcut documentation).
- **Browse:** albums are folders on "collections" (local, removable,
  network, each with an online state), plus views by tags, labels,
  dates, timeline, map, people (face recognition), similarity search
  (sketch or image), and a duplicates finder; advanced search saved as
  searches.
- **Metadata:** reads and writes EXIF, IPTC and XMP in the file or a
  sidecar (configurable), a tags manager with hierarchy, rename and
  merge; versioning of edited files.
- **Best at:** search breadth (faces, similarity, map, timeline) and
  metadata writing done thoroughly.

### Capture One

- **Model:** sessions (a folder per shoot: Capture, Selects, Output,
  Trash) or catalogs; albums, smart albums, projects, groups; filters
  tool with counts per value; sort by many keys.
- **Keys:** 0 to 5 stars; colour tags with `-` red, `+` green, `*`
  yellow (other colours unbound by default); F2 new variant, F3 clone
  variant (vendor shortcut lists; defaults vary by version).
- **Variants:** several variants of one raw, each with its own
  adjustments and rating, a "primary" variant, "edit selected variants"
  to apply to many.
- **Best at:** sessions (a shoot is a self-contained folder), variants,
  and the filters tool counting each value.

### Photo Mechanic

- **Model:** a contact sheet over folders, no catalogue needed (the
  "Plus" edition adds one); speed is the product: previews from embedded
  JPEGs, culling at the camera's pace.
- **Keys:** T tags (a pick) a photo, 1 to 8 colour classes, a modifier
  with 1 to 5 for stars; Ctrl+I the IPTC stamp; variables and code
  replacements in every text field.
- **Ingest:** several destinations at once, rename by variables, IPTC
  template applied on ingest.
- **Metadata:** writes IPTC and XMP straight away (into JPEG, sidecars
  for raws), interoperable with every other application.
- **Best at:** ingest and captioning speed (templates, variables, code
  replacements), and no catalogue between the photographer and the
  files.

### LightCraft (a Rust Lightroom clone, reviewed 2026-11-12)

An open-source, pure-Rust, egui/wgpu copy of Lightroom (MIT OR Apache-2.0),
built by agents at a fast pace. Its catalogue lives entirely in memory, an
append-only journal plus snapshots, so it does not scale like the vault, but
its *library model* is a useful checklist:

- **Smart albums as rule trees**: a rule is `{field, op, value}` or a nested
  group with its own match mode (all, any, none). Each field has a kind: text,
  keywords (a list of names), number, date, album, a fixed choice, or a flag.
  The operators follow the kind: contains, is, starts with, empty or not;
  equal, less, greater, between; in the last N days; in an album or not.
- **Its fields, by group**: rating, flag, label and text at the top level;
  source (album, virtual copy, copy name, stacked); file (name, extension, path,
  kind, format, duration); dates (capture, import, edit); keywords and people
  (with counts); description (title, caption, alt text, creator, copyright and
  its status); camera (camera, lens, focal length, aperture, shutter, ISO,
  flash, exposure bias, body serial); location (place, city, state, country,
  has GPS); size (long and short edge, aspect, megapixels); develop (edited,
  cropped, treatment); assisted culling (sharpness, best of its group).
- **A keyword tree with synonyms**, rename and merge.
- **A field search syntax** (`rating:>3 iso:>800 camera:…`), and seven sort keys.

What Helios takes: the field list as a checklist for L4's keys and L6's smart
albums, the rule-tree shape and its operators per kind for L6, and synonyms,
rename and merge for L12 after the path tags (L-C7). What it does not take:
the in-memory catalogue; everything runs on the vault `Query` and cursors.

### What users carry from one to another

- Number keys for stars, a reject key, colour labels on keys, a pick
  flag: Helios has them (Lightroom's map, darktable's R and F-keys).
- A **folder tree** that mirrors the disk, with counts and offline
  folders shown: every application has one.
- **Saved queries**: darktable's presets and recent collections,
  Lightroom's smart collections, digiKam's saved searches, Capture One's
  smart albums.
- **A quick, temporary set** (Lightroom's quick collection, B), and
  **manual albums**.
- **Sort by capture time** as the default everywhere.
- **Delete goes to the system trash**, after a question that also offers
  "remove from the library only".
- **Metadata in sidecars** for interoperability, written on demand or
  automatically, never forced into raw files.
- **Copies of one photo** (virtual copy, duplicate, variant) shown as
  cells of their own in the grid, grouped with the original.

## 3. Gaps

Ordered by how much other work depends on them.

| # | Gap | Why it matters |
|---|-----|----------------|
| G1 | The library read touches every photo's locations and file on each refresh | 100k photos: slow start, slow refresh after each import or scan, stats on sleeping disks |
| G2 | No capture time, camera, lens, exposure as indexed fields | dates are wrong (file day), no sort, no camera or lens filter |
| G3 | No sort | the grid is in hash order: unusable past a few hundred photos |
| G4 | Words, dates, backup status matched in the window | the filter cannot run on a vault the window did not load, nor on a remote one |
| G5 | No folder view | the first thing users of every other application look for |
| G6 | No collections, albums, saved searches, quick collection | no way to keep a set or a question |
| G7 | No file operations (remove, trash, rename, move, rotate) | basic housekeeping needs another application |
| G8 | No keyword tree | darktable and Lightroom users bring hierarchies |
| G9 | No metadata panel, no IPTC editing, nothing written back | captioning trades (press, events) cannot work; no interoperability |
| G10 | Versions not in the grid, no duplicate command | darktable and Lightroom users expect a copy as a cell |
| G11 | No manual grouping (Ctrl+G), RAW+JPEG pairs undecided | stacks only from proposals |
| G12 | No relocation (moved folder, changed mount) beyond `repair` by content | slow re-hash of a whole archive where a path prefix would do |
| G13 | No library window of its own | the Library focus needs windows slice 4 |

## 4. The Library in the Focus model

[windows.md](windows.md) splits the process into a `Core` (one per
process) and `Focus` (one per window); the vault, the cache service and
the node connection are the host's. The library fits it this way:

| Part | Lives in | Holds |
|------|----------|-------|
| The rows | host (vault) and core | the catalogue, queried by cursors; a shared row cache of what any window shows (the marks, presence, capture data of the photos in some window's view) |
| Thumbnails | cache service (host) | content-addressed, one copy for every window |
| The library view | each focus | its scope (the focus's query), its browse state (folder, collection, filter, sort), its cursor on the vault, selection and cursor image, grid size, expanded stacks |
| Library steps | core today; per focus with windows slice 7 (P5) | the undo of marks, file operations, collection edits |
| Collections, saved searches, keywords | vault documents | shared by every window and every node |
| File operations | jobs (core, host) | tagged with the focus that started them (T7) |

So a **library window can exist on its own**: it is a focus whose scope
is the whole library, whose layout is the browse tree, the grid, the
filter bar and the metadata panel, and which opens the darkroom as a
place inside it or hands a selection to a new edit focus ("Edit in a new
window"). Every slice below keeps the browse state in the focus's
library view and the data in the vault, so slice 4 of windows.md (the
list of foci) finds nothing global to untangle.

## 5. Choices for the owner

Each has options A, B, C, and a recommendation. All nine were decided on
2026-11-11, each with its recommended option.

**L-C1. The grid's default order, and which time is "the date".**
- A. Capture time (EXIF `DateTimeOriginal` with its offset when present,
  else the file's time), oldest first; ties by file name.
- B. Import order (newest import first), as a camera roll.
- C. File name.

Recommended: **A**, as every application above; the sort menu offers
the others, kept per focus.

**Decided (2026-11-11): A.**

**L-C2. How photos are gathered.**
- A. Three kinds in one tree: **folders** (mirroring the disk, read from
  where copies are), **albums** (an explicit set the user fills) and
  **smart albums** (a saved filter), plus one **quick collection** (B
  adds or removes). Lightroom's and Capture One's model.
- B. darktable's model: everything is a rule-based query, with recent
  queries and presets; no explicit sets.
- C. Tags only: an album is a tag, a saved search is a tag query.

Recommended: **A**. Explicit sets are what people expect and what agents
can fill; smart albums are the saved searches; folders answer "where is
it". The filter grammar can grow darktable's properties over time.

**Decided (2026-11-11): A.**

**L-C3. Writing metadata back to files.**
- A. Never: the catalogue only, with its snapshots; exports embed the
  metadata.
- B. On command: "Save metadata to files" (Ctrl+S in the library, as
  Lightroom) writes a sidecar per photo; a library setting can make it
  automatic later.
- C. Automatic from the start: each change written to the sidecar by a
  background job, as darktable's default.

Recommended: **B**, then the automatic setting once the format is
proven. Whatever the option: **never write into raw files**; write the
standard fields (rating, label, title, description, keywords, IPTC core)
in a Helios sidecar `photo.ext.helios.xmp` or merge into an existing
`.xmp` without touching darktable's `darktable:` history (to be decided
in that slice; darktable must still read its own sidecar).

**Decided (2026-11-11): B.**

**L-C4. Deleting.**
- A. Two verbs: "Remove from Library" (the flag, undoable, no file
  touched) and "Move to Trash" (the system trash, asked first, journaled),
  plus "Delete rejected…" (Ctrl+Backspace). Never on a card, a backup or
  an archive volume.
- B. Helios's own trash folder per volume, emptied after a retention
  period (undo across sessions).
- C. Remove only; files are deleted outside Helios.

Recommended: **A**; the system trash gives the undo users know, and the
backups protect the rest.

**Decided (2026-11-11): A.**

**L-C5. Copies of one photo (virtual copies, darktable duplicates).**
- A. Each head of an image is a cell of its own in the grid, grouped
  with the image (a stack of versions), "Duplicate" (Ctrl+D or Ctrl+')
  makes a new head. Marks stay per image (fields are per image).
- B. One cell per image with a badge counting its heads; a version strip
  in the image's panel; "Duplicate" adds a head shown there.
- C. A as an option of the view ("Show versions as cells").

Recommended: **C with B as the default**: it keeps the 2026-10-29
decision (plain heads, no named variants) and the one-image-one-cell
grid, and darktable and Lightroom users get cells on request. If the
owner wants per-copy ratings (Lightroom, Capture One), marks must move
to versions: a larger change, to decide before slice L10.

**Decided (2026-11-11): C, with B as the default.**

**L-C6. RAW+JPEG pairs** (open since 2026-10-13).
- A. One image with two files (Lightroom's "treat as one").
- B. A stack made at import without asking (a pair is certain), the raw
  on top.
- C. Two images, nothing linked.

Recommended: **B**: an image is the hash of one file, so A breaks the
identity model; stacks already show collapsed and a filter flattens
them.

**Decided (2026-11-11): B.** Superseded (2026-11-14): A, one photo
with several files, each with a role; see [raw-jpeg-pairs.md](raw-jpeg-pairs.md).

**L-C7. Keyword hierarchy.**
- A. Path tags (`places|France|Lyon`, as darktable and as imported
  today), a tree drawn from the separator; renaming a branch is one
  batch step.
- B. Keywords as entities (parent, synonyms, "include on export"), as
  Lightroom's keyword list.
- C. A now, B's synonyms and export flags as documents beside the path
  tags later.

Recommended: **C**.

**Decided (2026-11-11): C.**

**L-C8. File operations on disk (rename, move).**
- A. Helios renames and moves files and folders, sidecars along,
  journaled and undoable, inside volumes with the library or archive
  role.
- B. Only inside the library folder Helios lays out.
- C. None: the user does it outside and `repair` follows.

Recommended: **A**, with the same rules as the backup job (write only
where the roles allow, never on a card).

**Decided (2026-11-11): A.**

**L-C9. Browse state per window.**
- A. Each focus has its own folder, collection, filter and sort.
- B. One browse state for the whole process.

Recommended: **A**, as windows.md's model (the library view is the
focus's).

**Decided (2026-11-11): A.**

## 6. Slices

Small, ordered, each shippable and testable headless (vault and library
tests, kittest scenarios and snapshots, agent commands). "Focus" says
where the slice's state lives.

**L1. The library read at scale.** `read_library` reads rows, presence,
the offline volume and the first present path in one query joining
`locations` (no per-photo query); the file's size and date come from
the sightings the map keeps, never a `stat` in the read. The window
keeps a cursor and fetches what the grid shows plus a margin
(`fetch` by range, `refresh` deltas after writes) instead of rebuilding
every entry. Test: a vault test with 100,000 synthetic images asserting
one statement per read and a time deadline; a kittest scenario scrolling
the grid end to end. Focus: the cursor is the focus's; the row cache is
the core's.

**L2. Capture metadata as fields.** Capture time (with offset), camera,
lens, ISO, aperture, shutter, focal length, width, height, orientation
and file type become indexed read-only image fields, written at import
from what `signals` and the sightings already read; a background job
fills the existing Library (resumable, in the jobs centre). The search
field's dates use the capture day. Test: import fixtures, assert
fields; migration test for the backfill. Focus: none (vault).

**L3. Sort.** `Order` gains capture time, import time, file name,
rating, last edit, file size, with direction; a sort menu in the
Library panel's header and `library.sort` for agents; kept per focus and
in templates. Stacks keep members after their top. Test: vault order
tests; a snapshot of the menu; an agent scenario. Focus: per focus
(L-C1, L-C9).

**L4. One query for the filter.** Words, dates, backup status, camera,
lens, folder, file type, presence (`missing`, `offline`) run in the
vault query; egui-pop's `Filter` grammar gets the new keys (an upstream
change, worked around with Helios's own chips first). The facet counts
(how many per label, per camera) come with it. Test: query tests per
key; the window's filter equals the vault's answer on a fixture.
Focus: the filter is the focus's. Checklist for later keys (from
LightCraft's fields, §2): ISO, focal length, aperture, shutter, exposure
bias, flash, body serial, edited, cropped, has versions, keyword count,
has GPS, megapixels, aspect, import and edit dates.

Built (2026-11-11): every term is a `Query` field run in the cursor's
statement (`camera:`, `lens:`, `type:`, `folder:`, `presence:` and
`backup:` are Helios's own keys in the search text, quoted values
allowed); the facet counts (rating, label, flag, camera, lens, file
type, presence, backup state) are one store query, shown under the
toolbar while a filter is in force. Not moved yet: the window still
holds every entry of the Library (read in windows of 2,000), so the
grid's paging, the badges' backup marks and the tag completion still
read the whole Library.

Built (2026-11-13): the culling measures (focus, clipping) are read-only
fields (`focus`, `clip_white`, `clip_black`) copied from the signals
whenever they are written, so `cull:sharp|soft|clipped|unmeasured`,
the `cull` facet, the sharpness sort (L3, sharpest first) and smart
album rules on those fields run in the store. The soft threshold is an
absolute focus value, a first guess to tune on real photos.

**L5. Folders.** A Folders section in the Library panel: volumes, then
folders with counts, from the Library's locations; offline volumes
greyed with their "last seen"; a click scopes the grid
(`folder:` key from L4); "Show in file manager", "Scan this folder",
"Import new photos here". Test: tree built from a fixture vault; a
kittest click; offline state. Focus: the selected folder is the
focus's browse state.

Built (2026-11-12), first part: a Folders section in the Library panel
(collapsed; the vault counts when it opens, again after the photos
change): every folder holding a copy, with how many photos are there or
below (`Vault::folders`, one recursive query; each count is what the
`folder:` filter selects); chains of folders holding only the next one
are one row; a click scopes the grid with the `folder:` term, a second
click drops it.

Built (2026-11-12), second part: the volumes are the top level. The
vault counts each volume's folders apart (`Vault::folders` keyed by the
copies' volume; a photo with copies on two volumes counts on each), the
tree names each volume from the registry (its name, else its label),
with the photos it holds; volumes at hand first, then offline ones,
greyed and saying the day they were last seen; copies on no known volume
last, as "Other folders". An offline volume's folders still filter the
grid (the photos show from the thumbnail cache). Not built yet: the
row's menu (show in file manager, scan, import here), the selected
folder kept per focus and in templates, and a dock panel of its own.

Built (2026-11-12), third part: a right click on a folder or a volume
opens its menu through the shell's menus (`dialogs::context_menu`, the
entries commands): "Show in file manager" (`library.openFolder`), "Scan
this folder" (`library.scanFolder`: the image map's job lists that
folder and those below it, as a volume asked for on purpose) and
"Import new photos here" (`library.importWindow` on the folder); all
three greyed on an offline volume. The tree's click runs
`library.folder`, which scopes this focus's library and writes the
folder to the workspace's `library.folder` (one undo step, as the sort):
the workspace opens on it again, and a changed query keeps it. Not
built yet: a dock panel of its own for the tree.

**L6. Albums, smart albums, quick collection.** Vault documents
`library/collections` (L-C2): albums hold image ids, smart albums a
filter, stored as a rule tree: `{field, op, value}` rules and nested
groups with their own match mode (all, any, none), operators per field
kind (LightCraft's model, §2), compiled to one vault `Query` so a smart
album pages and counts like L4; quick collections are albums of their own kind, named, the first one
always there (an older vault's quick collection), one of them the target B toggles and its row marked
"+" (Lightroom's target collection); Ctrl+K recent
filters (darktable's collection history; Lightroom's Ctrl+K is keywords,
so the profile decides). Undoable steps; agent commands
`library.collection.*`. Test: vault documents, undo, a scenario that
makes an album from a selection. Focus: the collections are shared;
which one is shown is the focus's.

Built (2026-11-12), first part: **albums**. Each is a vault document in
`library/collections` (`{kind: "album", name, images}`, keyed by an id
made from its first name, kept when it is renamed; names unique whatever
the case); `Query::album` selects its photos in the cursor's statement
(the ids the document holds, `json_each` in SQLite). The Library panel's
Albums section lists them by name with how many photos of the Library
each holds; "New album…" asks a name and takes the selection; each row's
menu adds or removes the selected photos, renames, deletes. A click runs
`library.collection`, which scopes this focus's library with the
`collection:` term and writes the workspace's `library.collection` (one
undo step, as the folder). Each change is a command
(`library.collection.create`, `.rename`, `.delete`, `.add`, `.remove`,
`.list`) the host makes in the vault as one step of the library's
history, holding the document before and after (`Changes::documents`;
an undo leaves a document changed since alone).

Built (2026-11-13), second part: **smart albums**. A document
`{kind: "smart", name, rules}` in the same namespace, its `rules` a tree
(`helios-vault::rules`): groups `{match: all|any|none, rules: [...]}`
nested at most 8 deep, conditions `{field, op, value}` on rating, label,
tag, flag, folder, album, captured, camera, make, lens, file type,
title, description, ISO, focal length, aperture and shutter; the
operators follow the field's kind (numbers: `=`, `!=`, `<`, `<=`, `>`,
`>=`, `between`; sets: `has`, `lacks`; texts: `is`, `is_not`,
`contains`; the flag: `is`, `is_not`; folder and album: `in`,
`not_in`). An unknown field, an operator the kind does not take or a
wrong value is refused with where it is (`rules[1][0]: unknown field…`).
`Query::rules` holds a tree; each store compiles it with the rest of the
query (SQLite: one boolean expression of `EXISTS` sub-queries in the
cursor's statement, each condition 0 or 1 so `none` negates cleanly; the
memory store: the same rules per photo). `Query::album` naming a smart
album runs its rules in its place, so the `collection:` term, the
workspace's `library.collection`, facets and the folders tree work
unchanged. The Albums section marks a smart album (⚙) and shows its live
count (one query each, read again whenever the library's history
moves). "New smart album…" opens a form (name, all or any, stars,
colour label, flag, tag, camera, file type, folder, a range of days);
"Edit the rules…" opens it again when the tree is one group the form
shows, else says to set them with `rules`.
`library.collection.create` takes `kind: "smart"` and `rules` (or the
form's keys); `library.collection.rules` sets them, one undoable step;
photos are never added to or removed from a smart album.

Built (2026-11-13), third part: **the rule editor and relative dates**.
"Edit the rules…" (`library.collection.rules` without `rules`) opens a
dialog over the window the Library is in, on any tree: each group with
its all, any or none and its "+ Condition" and "+ Group", each
condition with its field, operator and value boxes by the field's kind
(a number, two bounds for `between`, a day for the capture date, a
choice for the flag, colour labels and albums), moved up or down or
removed. The draft keeps each condition as typed: one not valid shows
the vault's reason under it, and Apply waits until none is left. Each
edit is one step of the dialog's own undo (typing on in one box is one
step); Apply is one step of the library's history, as before. Agents
make the same edits with `library.collection.rules.edit` (`edit`, `at`
a path of indexes, the edit's own keys; `undo`, `redo`, `apply`,
`cancel`), which answers the draft, its faults and the rules when valid.
The tree does not fit the declarative forms (flat fields): the dialog is
drawn by hand, its words through the catalogues.
The capture date (`captured`) takes `within` a relative period,
`"today"`, `"this_year"` or `{"last": n, "unit": "days" | "weeks" |
"months"}` (the n days, weeks or months ending today, today included),
stored as written. A store resolves it when it runs the query
(`rules::resolve`): against `Query::now` when set (tests), else the
system clock moved by the local offset the application sets at its
start, so "today" is the local day, as cameras write local times. It
becomes a whole-day range `[start, end)` in the tree the store compiles,
so SQLite and the memory store select the same photos.

Built (2026-11-13), fourth part: **the quick collection** (Lightroom's,
B). One more document in `library/collections`, under the key `quick`
and of that kind, `{kind: "quick", images}`: no document yet is an
empty one; it is not listed with the albums, cannot be renamed or
deleted, and no album takes its key (a new "Quick" gets `quick-2`).
`Query::album` naming it selects its photos as an album's, so
`collection:quick` scopes the grid in both stores. B (bound like the
culling keys, so not while a text field is typed in, rebindable) runs
`library.quick.toggle`: when the quick collection holds every photo of
the selection they go out, else those it lacks go in; one step of the
library's history per press. The Albums section pins it first
("⚡ Quick collection" and its count, its menu: add or remove the
selection, "Save as album…", clear), and each photo in it shows a
"quick" badge in the grid. `library.quick.saveAs` (`name`, `clear`;
without `name`, a form with both) makes a plain album of it, emptied or
not, as one step; `library.quick.clear` empties it. The import window
shows files still to import, not Library photos, so B has nothing to
act on there.

Built (2026-11-13), fifth part: **the recent filters** (darktable's
collection history). A filter used in the Library (applied by
`library.filter.apply`, a facet clicked, a folder or an album chosen, or
typed in the search field and left two seconds) goes first of the recent
ones, once, ten at most; a pinned one leaves that list and stays until
unpinned (`library.filter.pin`, the filter in force by default). Both are
one library document (`library/filters`, key `history`: each filter as
the search field's structure), read when the Library opens and written
when they change, outside the library's history: they survive a restart
and follow the library, not the workspace. Ctrl+Shift+K (rebindable, in
the Library, not while a text field is typed in) opens the switcher in
the window it is asked from: the pinned filters, the recent ones, then
the smart albums (as their `collection:` term), each with what it is
beside it, filtered by typing; Enter applies the one chosen to the grid.
Ctrl+K, darktable's key, starts chords in Helios (Ctrl+K Z, Ctrl+K
Ctrl+S), hence Shift; Lightroom's Ctrl+K is keywords. Agents list them
with `library.filter.recent`.

Built (2026-11-13), sixth part: **album sets** (Lightroom's collection
sets). A set is one more document in `library/collections`,
`{kind: "set", name}`; any collection (album, smart album, set; never
the quick collection) names the set it is in with its own `set` key, so
a move is one document changed and a collection is in one set at most.
Sets nest; one is refused inside itself or inside a set below it, with
the reason. `Query::album` naming a set runs the union of its members as
rules in the same statement (`collections::set_rule`: an album is an
`album in` condition, a smart album its rules, a set an `any` group of
its members'), so `collection:<set>` scopes both stores in one query and
counts like a smart album; an `album` rule naming a set (`in`, `not_in`)
is written out the same way. The Albums section shows sets first at each
level, each a group that opens and closes (its toggle named for screen
readers) with its union's count; "New set…", and in each row's menu
"Move to set…" (a chooser of the sets it may go in, the top first) and,
for a set, "New set inside…", "Delete the set, keep its albums" (they
move up into its own set) and "Delete the set and its albums".
Commands: `library.collection.create {kind: "set", set}`,
`library.collection.move {id, set|null}` (without `set`, the chooser),
`library.collection.delete {id, members}`; each one step of the
library's history. Names stay unique across all collections, as for
albums. Not built yet: keyboard undo in the rule dialog (its buttons
only).

Built (2026-11-13), seventh part: **drag and drop onto an album**.
egui-pop's thumbnail grid and filmstrip gained `drag_out`: a drag that
starts on a cell signals `DragOut` with the selection when the cell is
in it, else that photo alone (the selection is left as it is), and the
rubber band starts between cells; the cursor shows a carry and a chip
beside the pointer how many photos go. The Library starts egui-pop's
drag session (`bus::drag`) with its `DraggedPhotos` payload (image ids)
from it, in the grid and the filmstrip alike, and the cursor grabs
while it is carried. The Albums section's rows take it: an album and the
quick collection outline in the accent while it hovers, with "Add N
photos" beside the pointer; dropped, it runs `library.collection.add`
or `library.quick.toggle` with `add: true` (only puts in: what is
already in stays, and none missing changes nothing), one step of the
library's history. A smart album and a set outline in the error colour
with the "not allowed" cursor and the reason beside the pointer
(a smart album's rules choose its photos; drop on one of the set's
albums), and a drop on them is refused with that reason as a warning.
No modifier changes a drop. The keyboard way stays each album's menu,
"Add the selected photos". Multi-window (2026-11-16): the OS keeps the
pointer in the window the drag started in, so egui's own drag payload
never reached another window; the rows are drop targets of egui-pop's
drag session instead (`library.quick`, `library.album:<id>`,
`library.keyword:<path>`, unique in their window), which delivers the
photos to the target under the pointer in whichever window they are
let go over (on Wayland, the first window that sees the pointer once
they are let go), once, with `drag.dropped` or `drag.refused` and its
reason on the bus. The keyword drags go the same way: a branch dragged
onto another merges into it (`library.keyword-merge:<path>`), onto a
photo of a grid in any window tags it (`library.cell:<key>`). The
import window has no Albums section.

**L7. Selection and batch commands.** Select none, invert, select
similar (same day, same stack), Ctrl+Shift+A, Ctrl+I; copy and paste
marks (rating, labels, tags, title) between photos, merge or overwrite,
as darktable's metadata copy. Test: commands over a fixture; undo.
Focus: selection is the focus's.

Built (2026-11-13): `library.select.none` (Ctrl+Shift+A),
`library.select.invert` (Ctrl+I), both on the photos shown and not
while a text field is typed in, and `library.select.similar` (`by`:
`day`, the capture day, or `stack`). `library.marks.copy` keeps one
photo's rating, colour labels, tags and title in the focus;
`library.marks.paste` writes them on the selection (`marks` to choose
some; `mode`: `merge` adds labels and tags and sets the stars and title
the copy has, `overwrite` makes each mark the copy's). Rating, labels
and tags go through egui-pop's library steps, as a key's mark does;
with the title they reach the vault as one group edit, the node's
`library.meta.set`: a paste is one step of the library's history
("Paste marks on 3 photos"), and Ctrl+Z gives each photo its own marks
back (2026-12-03). Not built yet: a menu for them.

**L8. Remove and trash.** "Remove from Library" as a command on the
selection (the flag, undoable: the vault does it already); "Move to
Trash…" and "Delete rejected…" (L-C4) through a journaled job, refused
on cards and backup volumes, the system trash per platform. Test: a
temporary folder fixture, the journal replayed after a kill, refusals.
Focus: a job tagged with its focus.

Built, first part (2026-11-14): "Remove from Library",
`library.remove` on the selection (Delete in the grid, as Lightroom and
darktable, and the grid's context menu), through the node's new
`library.images.remove`, which answers the vault's step; the desktop
records it in the library's history (Ctrl+Z), and the vault announces
`helios.vault.library_changed` (also on a library step undone or redone) so
the read cache and the grid follow. Not asked first: nothing is lost.
Built, second part (2026-11-14): "Move to Trash…"
(`library.trash`, Ctrl+Alt+Shift+Delete) and "Delete Rejected…"
(`library.deleteRejected`, Ctrl+Backspace, Lightroom's keys; the design's
Ctrl+Backspace kept), asked first with the count, the place and the
refusals, then the node's `library.images.trash`: a job kept as a
library document (`trash/<job>`) before any file moves, each file's
outcome written as it goes, resumable (`job`) and read with
`library.trash.jobs`. Refused on cards, backup and archive volumes,
`Helios Backup/` folders and volumes not plugged in. The system trash
through the `trash` crate (MIT; freedesktop.org, Windows, macOS),
wrapped behind a `Bin` so tests use a folder. The trashed locations are
marked missing, the photos leave the Library (not a history step). Not
yet: a job resumed on its own at the node's start, cancelling a job.

**L9. Rotate.** An orientation field on the image (or the version, to
decide in the slice), Ctrl+[ and Ctrl+] (and darktable's equivalents in
its profile), thumbnails and the loupe rotated without decoding again.
Test: field commands, a snapshot of a rotated cell.
Built (2026-11-14): the field is the image's (`rotation`, quarter
turns clockwise over the EXIF orientation), not a version's: a turn is
a library mark, as in Lightroom's catalogue, not an edit step.
`library.rotateLeft` (Ctrl+[), `library.rotateRight` (Ctrl+]) and
`library.resetRotation` on the selection, through the node's
`library.images.rotate`, one library history step; the grid, the
filmstrip and Compare turn their pictures at upload. Since 2026-12-05
a turn shows at once, as a mark does: each picture held keeps the pixels
it came as beside its texture, and a turn (or its undo, or another
writer's) uploads them turned into the same texture on the next frame,
nothing read or fetched again, so a node's photo turns as fast as a
local one; the host writes the turn after, reads it back, and a refused
write turns the photos back. The darkroom and
exports turn the photo too (2026-12-03): the network's `flip` step at
its default is given the file's EXIF orientation composed with the
turns (`helios_vault::rotation::compose`), so the edit is unchanged and
a user's own orientation still wins; an open photo follows a turn, its
undo and redo with a render, nothing decoded. Not yet: a test snapshot
of a turned cell. The turn is written to XMP sidecars by L14.

**L10. Versions in the grid.** "Duplicate" makes a new head from the
current or the original edit; the grid shows heads per L-C5 (badge and
strip, cells as an option). Test: vault heads; a snapshot of both
views. Focus: the view option is the focus's.

Part 1 built (2026-11-14): `library.duplicate` (Ctrl+', darktable's
Ctrl+D) and `library.duplicateOriginal` (darktable's Ctrl+Shift+D)
through the node's `library.images.duplicate`. A copy of the current
edit continues the same parents as its source (a sibling, so both stay
heads and share the history before), a copy of the original is a first
edit; the edit carries a `duplicate` number so equal edits stay apart.
The grid's badge counts heads (`library.versions.heads`, one scan of the
versions' links).

Part 2 built (2026-11-14): the versions strip under the cursor's marks
(each head with its number and name, the current one highlighted, a
click makes it current through `library.versions.switch`), the current
version as the photo's `current_version` field (the head an edit opens;
the newest head once the picked one is continued), and "Remove
Version…" (`library.removeVersion`, asked first) through
`library.versions.remove`: the head and the versions only it leads to,
never the last; both are steps of the library history.

Part 3 built (2026-12-03): each head in the strip shows a render of its
own edit, not the photo's thumbnail. The strip asks one per (photo,
version) at its picture's size; the desktop renders them one after the
other on a background thread (`library.edit.head` with a `version`
reads that head's edit) and keeps each in the thumbnails' cache under
the version's id and the network's hash, so a restart reads it again.
The thumbnail shows until the render lands. A version is never edited
in place, so a head edited drops its old version's render only; a
network change drops them all. Snapshots: the grid cell with its
versions badge, and the strip of three heads.

Part 4 built (2026-12-03): "Show versions as cells" (L-C5 option C), a
pane's option (`library.view.set` `versions: cells`). A photo with
several heads shows a cell per head, keyed `<photo>#v<number>` in a grid
state of the gallery's own, whose selection is mapped back to photos:
marks and commands stay per photo. A cell draws its head's render with a
"v<n>" badge; the heads badge is hidden. Opening a cell switches to its
head, then opens the photo once the node made it current.

**L11. Manual stacks and pairs.** Group the selection (Ctrl+G), ungroup
(Ctrl+Shift+G), set the top; RAW+JPEG pairs stacked at import (L-C6).
Test: stack commands; an import fixture with pairs.

Part 1 built (2026-11-14): "Group into Stack" (`library.stack.group`,
Ctrl+G), "Unstack" (`library.stack.ungroup`, Ctrl+Shift+G) and "Move
to Top of Stack" (`library.stack.top`), in the grid's context menu too,
through the node's `library.stacks.group`, `.ungroup` and `.top`.
Grouping photos of a stack with others merges the stack (Lightroom's
habit); the photo under the cursor goes on top. Each is one step of the
library history (the stacks' documents before and after), and joins a
`command.batch`'s step as the other library commands do. Not yet: the
RAW+JPEG pairs stacked at import. Part 2 stopped (2026-11-14): pairs
are one photo with two files, built by [raw-jpeg-pairs.md](raw-jpeg-pairs.md)'s slices.

**L12. Keyword tree.** A Keywords section: the tree from `|` paths with
counts, click to filter, drag on photos, rename and merge a branch as
one batch step (L-C7). After it, the "B extras": synonyms (a keyword
also found under its synonyms, exported to XMP as Lightroom does),
and keywords as entities that keep their identity through a rename. Test: tree from a fixture; a rename undone.

Part 1 built (2026-11-14): the Keywords section in the sources panel,
the tree drawn from the photos' tags the Library already holds (no read
of the vault; built again only when tags change), a photo counted once
per branch. A click scopes the grid (`keyword:<path>`, the vault's
`Query::keywords`: the path or one below it, in the same query as the
other filters). A branch dragged onto a grid photo tags it (the
selection when the photo is in it), photos dragged onto a branch take
it, its menu adds it to or removes it from the selection (marks, as
`library.tag`). "Rename…" and "Merge into…" (or a branch dropped on
another) move a branch on every photo through the node's
`library.keywords.rename` and `.merge`: one audited step of the library
history. Not yet: synonyms and keywords as entities (the "B extras"),
a keyword field in the metadata panel (L13).

Synonyms built (2026-12-03, L-C7 C): library documents beside the path
tags, one per keyword (`library/keywords/synonyms`, keyed by the path,
so each change undoes on its own). Each store widens a query's `tag:`,
`keyword:` and word terms through them when it resolves the query, so
the search, the smart albums and the facets agree in both stores. Set
through `library.keywords.synonyms.set` (one step of the library
history), carried by a rename or a merge, edited from a branch's menu
("Synonyms…"). Not yet: their XMP export (flat in `dc:subject`, never in
`lr:hierarchicalSubject`, as Lightroom does), which waits for the
metadata write-back (L14), and the importers' synonyms (darktable's
`tags.synonyms`, Lightroom's keyword synonyms).

Identity through a rename built (2026-12-03, L-C7 C kept, no keyword
entity): a keyword stays its path, and a rename or a merge rewrites, in
the same step as the photos, every library document naming the branch:
the synonyms, the smart albums' `tag` and `keyword` conditions (nested
groups too), the metadata templates' keywords (`library/meta`) and the
pinned and recent filters (`library/filters`: their tags and search
text). Undo takes them all back; the desktop reads them again after the
step. An older library needs no migration: the move rewrites what it
finds. Not yet: a saved import source's Apply keywords (a person's
document on the node, outside the library's history), and the rename
dialog saying what else it updates.

**L13. Metadata panel.** EXIF read-only (from L2 and the loader),
editable title, description, creator, copyright, keywords; templates
(Photo Mechanic's stamp) applied on the selection and at import. Test:
field commands; a template applied to many.

Part 1 built (2026-11-15, the owner's word of 00:01: group update is
the core): a Metadata section in the Library (it replaces the marks
row of the search zone) shows the cursor's capture details and edits
the selection as a group, each field its shared value or "‹mixed›";
`library.meta.set` (node) sets the fields named on a set of photos,
keywords and colour labels added or removed one by one, as one undoable
step; templates are a library document (`meta`/`templates`). Left: a
panel of its own (dockable), GPS (no field yet), templates at import
(the import profile's Apply). Built (2026-12-03): the mark keys
(rating, flag, colour label, tag, from the grid, the filmstrip, culling
or a command) are group edits too, each one step ("Rate 3 photos").

**L14. Writing back.** Per L-C3: "Save metadata to files", a sidecar
writer in `helios-xmp`, conflicts with files changed outside shown with
the existing badge, a read-back test against darktable's parser
behaviour (darktable still opens its own sidecar). Test: round trip on
fixtures; a sidecar darktable wrote stays readable by Helios's importer.
Done (2026-12-03): the file is darktable's `photo.ext.xmp`, merged
(option B, owner 2026-12-03), created when absent; `helios_xmp::metadata`
replaces only the properties Helios owns (`xmp:Rating`, `xmp:Label`,
`darktable:colorlabels`, `dc:title`, `dc:description`, `dc:creator`,
`dc:rights`, `dc:subject`, `lr:hierarchicalSubject`, `tiff:Orientation`,
the L9 turn composed with the file's EXIF orientation); the corpus of
darktable sidecars keeps its history and import byte for byte.
`library.metadata.save` (Ctrl+S) runs the node's
`library.sidecars.write`, a journaled job; a sidecar changed since
Helios wrote it is held back and its photo marked changed outside.
Left: synonyms in `dc:subject` (with L12), the Decisions panel's
"Overwrite" / "Read theirs" for those held back, the automatic mode.

**L15. Rename, move, relocate.** Rename by the import's patterns
(`helios_library::rename`), move to a folder, sidecars along, journaled
(L-C8); "Find missing folder" relinks a path prefix in one step before
falling back to `repair` by content. Test: journal, undo, a moved
fixture folder found by prefix.

Part 1 built (2026-12-03): `helios_library::files` plans, journals
(`files/<job>`) and works rename and move jobs (every file of a photo,
each with its sidecars; the kept sidecar hashes follow), refuses a name
collision before anything moves, refuses cards, unplugged volumes and
other nodes' copies (`helios-node:` places: that node renames its own),
and undoes a job by its reverse job (`library.files.undo`). The node
answers `library.files.rename`, `.move` (with `preview`), `.undo`,
`.jobs` (`resume`) and `library.folder.relink`; the grid's menu has
Rename… and Move to Folder…, the folders tree's menu Find Missing
Folder… (offered for a folder gone from a disk at hand). Not yet: the
undo as a step of the library's history (Ctrl+Z), the folder picked
through egui-pop's file dialog (a form asks its path for now), and a
drop on a physical folder refused with its reason (choice A).

**L16. The Library window.** Window > Library (P10) opens the Library
focus on its own once windows slice 4 has the list of foci: its layout
is the browse tree, the grid, the filter bar and the metadata panel;
"Edit in a new window" hands the selection to an edit focus. Test: a
two-window kittest scenario (each window its own filter and selection,
one thumbnail cache).

Part 1 built (2026-11-14): Window › Library (`library.window`,
Ctrl+Alt+1, Lightroom's key for the Library) opens the Library focus
in an OS window of its own (`library`), or brings it to the front, as
the Activity and Calibration foci open (one helper,
`shell/focus_window.rs`). Decided since (2026-11-14): the window shows
the main window's Library, not a second one: one selection, one
collection, one filter, so a command acts on the same photos whichever
window it came from (export and copying files run from both). The
foci open at the last quit open again at the start
(`focus-windows.json`), each at the size and place egui-pop kept. Not
yet: "Edit in a new window" (an edit focus in its own window needs a
second viewport focus on the core, `Focus::new`), a layout of its own
for the window (browse tree and metadata beside the grid).

L1 to L4 are plumbing and could ship as one milestone; L5 and L6 make
it a library people recognise; L7 to L11 are housekeeping; L12 to L15
serve the captioning trades and interoperability; L16 waits on the
windows work, but nothing before it blocks on it.

## 7. Virtual folders

Decided by the owner (2026-11-29). The Library has a tree of folders of
its own, apart from the disks. It starts at the Library's root, which
holds every photo. Below it, folders are the user's to make, rename, move
and delete, and a photo can be in any number of them, as an alias: the
link is many to many, and no file is ever copied or moved. Moving,
renaming or creating a virtual folder, or moving photos between them,
changes only the Library. The physical tree (node › volume › folders on
disk) exists beside it, from the volumes and the image map; V2 shows both
trees side by side.

**Slice V1, the model (core, no GUI):**

- **Vault.** Two tables in both drivers (SQLite schema 9, and the
  memory store): `vfolders (id, parent, name, position)`, the root being
  id 1, and `vfolder_photos (folder, photo)`, the link. The names are
  `vfolders`, not `folders`, because `folders` already holds what the
  image map knows of the folders on disk. A name is unique among its
  siblings, whatever the case. The model is
  `helios_vault::vfolders`; its rules are in the store contract
  (`contract::check_vfolders`).
- **At import.** A photo brought into the Library is linked to the
  folder mirroring the one it came from, relative to what was imported:
  importing a folder `Japan` holding `2019/Kyoto/a.nef` places the photo
  in `Japan/2019/Kyoto`, the folders made as needed. A card's files go by
  their folders under `DCIM`, and a file imported alone goes to the root.
  The links are part of the import's step: undoing the import unlinks the
  photos and takes back the folders it made.
- **A library made before.** When the Library opens, a library with no
  tree yet gets one, once (`helios_library::vfolders::seed`, from the
  desktop's backfill). Each photo goes to its first copy's folder,
  relative to the library folder when the copy is in it, else to its
  volume, else from the disk's root. A mark (`library/vfolders/state`)
  keeps a second opening from doing it again, and a photo already linked
  is left alone.
- **Commands** (`library.vfolder.*`): `list` (a folder's children with
  their `direct` and `recursive` photo counts, a photo counted once),
  `create`, `rename`, `move` (refusing to move a folder into itself or a
  folder below it), `delete` (a folder holding no folder; a folder
  holding photos only with `photos: "unlink"`), `add` and `remove` (link
  and unlink photos), and `photos` (paged, `recursive` by default). A
  folder is named by its id or its path. Every change is one step of the
  Library's history, as an album's: its rows travel in `Changes` as
  document changes of two namespaces of their own, which the undo writes
  to the tables. A folder that has gained a folder or a photo since is
  not removed by an undo: it is kept. The namespace is `library.vfolder`,
  not `library.folder`, because `library.folder` already shows a folder
  on disk.
- **Search.** The key `vfolder:` (alias `in:`) takes a virtual path and
  holds the photos of that folder and the folders below it
  (`vfolder:Japan/2019`). With `=`, it holds the folder's own photos only
  (`vfolder:=Japan/2019`), and `-` negates it. `folder:` was taken: it
  is a folder on disk, by its absolute path. The rule field is `vfolder`
  (`in`, `not_in` recursive; `is`, `is_not` direct), read by both stores
  in the same query.

**Not in V1:** the browse tree and drag and drop (V2, beside the
physical tree), smart folders built on the key (V3), reordering siblings
by `position` (the column is there, and new folders go last), deleting a
folder with its subfolders, and the GUI wiring of the commands into the
shell and its history.

**V2, the explorer (2026-11-29).** The Library's left panel shows one
mode at a time, chosen in a switch at its top and kept with each
window's state (`explorer` in a view's state): **Folders** (the virtual
tree from the root, the default), **Physical** (volume, then folders on
disk), **Albums**, **Keywords**, **Dates** (year, month, day of capture,
built from the photos' capture days with their counts) and **Imports**.
In Folders, each folder shows its recursive count (`library.vfolder.list`
with `all`: the whole tree in one read), and a click browses it through
`vfolder:` (recursive; the toggle is V3); in Dates, a click puts a
`captured:` term. The window registers `library.vfolder.*` through the
node, each change one step of the Library's history.

**V2 follow-ups (2026-11-30).** A folder whose photos, the folders below
it included, are all offline is greyed: the registry's absence symbol
(`cloud-slash` for a node not reached, `plugs` for a disk) before its
name and the plain reason in its tip, computed from the presence the
grid's symbols show (`library.vfolder.list` with `photos` gives each
folder's own photos by id). Photos dropped onto a folder are linked to
it, and a folder dropped onto another moves below it (refused into
itself or a folder it holds), each one undo step. The tree is read
again after an undo or a redo (with the albums, on `library.changed`).
`library.explorer` (`mode`) switches the mode, for agents and scenarios.

**Physical across nodes (2026-12-01).** A folder is a place: a node, a
volume on it and a path. Its stored key stays one
string, so saved scopes and rows keep working: this computer's absolute
path, or `helios-node:<vault id>/<support>/<path>` for another node (the
support a volume id, the path inside it; or `node:<vault id>` for a
folder on no known volume, the path then absolute on that node, hence the
`//`). The key is parsed once where it is read and written back from the
type (`helios_core::place::Place`, re-exported by the vault); a node's key never meets the check of this computer's paths: `library.folder`, the search grammar's `folder:` rule and the workspace's saved scopes take both. With
other nodes in the library, Physical shows one row per node above their
volumes: **This computer** first (`phosphor:desktop`), then each node by
its name from the known nodes (`nodes.list`) with the node glyph
(`phosphor:hard-drives`), struck (`phosphor:cloud-slash`) and dimmed while
it is not reached, its tip saying since when. Under a node: its volumes by
name, with their kind's glyph when the registry knows it, then its
folders on no volume; folders are named from the volume or the node's
disk, never with the node's key, and keep their counts. A folder of
another node is still listed and still scopes the grid when the node is
offline (its thumbnails are cached); its menu (show, scan, import here)
acts on this computer only, so it is off there. `library.browse` takes
`folder` (a key, or `{node, volume, path}`; null drops it) as
`library.folder` does, and answers the folder as `{node, volume, path}`;
a key that names only a node or a volume is refused in one message. A
photo a node first published on no volume, then bound to its volume by
that node's volume scan (which follows the import by up to five
minutes), keeps one place here, the volume's: the place on no volume
goes, so its folder is not counted twice.

## 8. The Library as a file commander

Decided by the owner (2026-12-01). The Library works like a file
commander: the workbench suggests a layout and the user remodels it
freely. It has three parts: a multi-mode exploration tree, the filters
(their own panel, linked to the tree), and the current photo's details.
Slices 1 to 3 (slice 2: the filters linked to the tree over the bus;
slice 3: the list mode, the Browse and Compare panes templates):

- **Explore** (`helios.library.explore`, start side): the explorer's
  mode switch (egui-pop's selectable buttons, wrapped onto as many
  lines as the width needs; its segmented control once that wraps in a
  side panel) above the
  mode's tree. In Folders, the tree hangs under the root, `/` (every
  photo; a click drops the folder scope), with a **Home** shortcut first
  when the tree mirrors the user's home folder; a folder's tip is its
  path from the root (`/home/david/Images`). A click on a virtual folder,
  the root or a date runs `library.browse` (`vfolder`, `date`,
  `gallery`), so a click and an agent scope the grid the same way, on
  the bus; the other modes' clicks already ran their commands
  (`library.folder`, `library.collection`, `library.keyword`,
  `library.importSession`).
- **Photo details** (`helios.library.details`, end side): the Metadata
  section's content, without its fold: the current photo's capture
  details, then the selection's marks, fields, keywords and versions
  ("No image under the cursor" without one).
- **Filters** (`helios.filters`) keep the search, the restrictions and
  the facets; the sources and the marks left them for the two panels.
- **The tree and the filters, linked over the bus** (slice 2, owner
  decision: two panels that know the bus, not each other). A gallery's
  filter is two states: its **scope**, the terms Explore sets
  (`vfolder:`, `in:`, `captured:`, `date:`, `folder:`, `collection:`,
  `import:`), and its **filters**, every other term (rating, labels,
  pick, keywords, file type, camera, a date range such as
  `captured>=2024`, the words searched). The grid shows the scope's
  photos that pass the filters. Each change, whoever made it (a click,
  an agent, an undo), passes through its hook point,
  `helios.library.scope` or `helios.library.filters`, with the
  gallery's `{ gallery, scope, filters }`, then is said on the journal
  under the point's name with the listeners that ran
  (`helios.library.explore.counts`). Agents drive the filters as a
  click does: `library.filter.set` (`query`, typed as in the search
  field; a scoping term is refused, that is `library.browse`'s) and
  `library.filter.clear`, the scope kept by both.
- **Counts after the filters.** While filters narrow the grid, each of
  Explore's virtual folders, the root and each date counts its photos
  passing them out of all ("2 of 3", in egui-pop's muted badge tone).
  The photos passing the filters alone, whatever the scope, are the
  vault's answer to the filters' own query, asked by Explore's listener
  while a scope narrows the grid (without a scope, the grid's own
  answer serves). The other modes (folders on disk, albums, keywords,
  imports) keep their counts as the vault reads them.
- **Each panel works alone.** With Explore closed, the Filters filter
  the whole library (nothing else sets a scope); they only filter,
  never drawing the sources or the marks. With the Filters
  closed, Explore scopes without filters; filters set before stay in
  force, said by a chip at Explore's top ("Filtered: rating>=3",
  the removable restriction chip) that drops them. The Filters had a
  fallback (the sources while Explore was closed, the marks while the
  Photo details were); it went on 2026-12-04, with Explore and the
  Photo details open by default wherever the Filters are: a panel never
  changes what it draws with what else is open (ergonomics, principle
  2).
- **The Commander template** (the place's arrangement, still named
  `Library` for the frames and saved places that name it): Explore above
  the Filters on the start side, the grid alone in the centre, the
  Photo details with the Stacks as a tab beside them on the end side.
- **Saved layouts: no migration, open by default.** Both panels are
  declared open (2026-12-04): the Commander template places them, a
  layout made from the panels' areas (the darkroom's, a new profile's)
  opens them in their areas beside the Filters, and a layout saved
  before they existed gets them as any new panel. A layout where the
  user closed them keeps them closed; Window > Panels opens them
  (`helios.library.explore.focus`). The user's moves are kept with the
  place, as any layout's.
- The Library window and the Library views opened as panel instances
  draw their own gallery. The Library window's home view has its own
  Explore, Filters and Photo details instances, the Explore above the
  Filters at the main window's share (2026-12-05: drawn inside the
  Filters, under the facets, the tree jumped as they changed; a window
  saved before gets its Explore once). A Library view's and a
  commander pane's Filters still draw their sources until each has an
  Explore of its own.
- **The list** (slice 3): the Results' view menu ("View as") offers
  the thumbnails at their sizes, a plain list, and **Details**, the
  commander's list: egui-pop's data table with a small thumbnail, the
  name, the date taken, the rating, the labels, the file type, the size,
  the camera and the path (shortened in the middle, the whole path in
  its tip); a header's menu adds the flag, lens, exposure, ISO and
  modification time. Columns resize; a click on a sortable header
  (name, date taken, rating, size) sorts, up then down, its arrow and
  its accessible name ("File name, sorted ascending") saying the order.
  The keyboard moves as in the grid, and the selection is the grid's:
  switching modes keeps it. The mode and the columns are kept with each
  view (the workspace for the main one, the layout for the others).
  The sort is **per pane**: a header click or the sort menu sorts that
  pane alone, its photos ordered in memory, and the sort is kept with
  the pane's state in the layout (the main pane's too), so a remodelled
  desk gives each pane its sort back after a restart; a pane closed
  drops it. A pane with no sort of its own shows the library's
  (`library.sort`, kept with the workspace: the order the vault reads
  the photos in). Import and edit times are read by the vault, so a
  pane sorted by them sorts the library. Agents set both with
  `library.view.set` (`pane`, its older name `view`, none for the pane
  the user works in; `mode`: thumbnails, list or details; `sort`:
  `name`, `-name` or `{ by, descending }`).
- **Templates** (Window › Studio): the **Commander** (`Library`),
  **Browse** (the grid and the Photo details alone) and **Compare
  panes**: two Library networks side by side, as a two-pane file
  manager's sides (2026-12-05, ergonomics S6). The first is the
  Commander's: Explore and the Filters on the start side, the main grid
  in the centre's left half. The second is a Library view made a *pane*
  (`helios.vault#2`, its payload `pane: true`: its photos and bar alone,
  its own scope and mode) in the centre's right half, with Filters of
  its own (`helios.filters#2`, its search and sources) on the end side
  above the Photo details. Each network's navigator drives its own grid;
  the **pane in use** is the side the user last worked in (a press in a
  grid or its Filters, Tab), which the Photo details follow. A *Compare
  panes* layout saved before the pane had its own Filters gets them at
  its first draw, on the end side, as a 0.95 view does. Photos
  dragged from one pane onto an album, a quick collection, a virtual
  folder or a keyword of Explore (or of a view's sources) are added
  there by that target's command (`library.collection.add`,
  `library.vfolder.add`...), as from the grid; files never move on disk.
  Switching templates is egui-pop's `arrangement.switch` step. Not
  `Compare`: that name is the photos side by side.
- **The commander's keys** between the panes, as Total Commander and
  Midnight Commander have them, from the network the user works in
  (the focused panel's, a grid or its Filters) to the other one: **F5**
  copies the selection to the other pane's target, the album, quick collection or virtual folder it
  shows (`library.pane.copy`); **F6** moves it there, out of this
  pane's (`library.pane.move`, one step of the library's history for an
  album or a quick collection); **Tab** hands the keyboard to the other
  pane, which becomes the pane in use (`library.pane.switch`). Each runs
  the target's own command, as a drop on Explore does; files never move
  on disk. A pane showing no such place (every photo, a folder on disk,
  a date, a smart album) takes nothing: the key does nothing and a
  notice says why, never a dialog. With the default map, between two
  panes F5 is the copy, not the purple label; the darktable classic
  keymap package keeps F5 purple everywhere, as darktable has it, and
  puts the copy and the move on F7 and F8. A plain click on a grid's empty space selects none
  (`library.select.none` with the pane's `view`).
- **egui-pop gaps** met on the way: its thumbnail part senses clicks,
  so in a table cell it would take the row's (drawn in a disabled
  scope at full opacity until a passive thumbnail exists); its table's
  header takes a title only, no symbol for an icon-only column.

## Sources

- darktable sources (the fork): `src/common/collection.h`,
  `src/libs/collect.c`, `src/libs/select.c`, `src/libs/image.c`,
  `src/libs/tagging.c`, `src/libs/tools/ratings.c`,
  `src/libs/tools/colorlabels.c`, `src/libs/tools/lighttable.c`,
  `src/views/lighttable.c`, `data/darktableconfig.xml.in`
  (`write_sidecar_files`, `send_to_trash`,
  `plugins/lighttable/collect/history_max`, `run_crawler_on_start`).
- digiKam shortcuts: <https://docs.digikam.org/en/setup_application/shortcuts_settings.html>
- Capture One shortcut lists (defaults vary by version):
  <https://giggster.com/guide/capture-one-keyboard-shortcuts>,
  <https://alexonraw.com/capture-one-keyboard-shortcuts/>
- Lightroom Classic and Photo Mechanic: their published shortcut lists
  and manuals, as summarised in [../import-research.md](../import-research.md),
  [../shortcuts-research.md](../shortcuts-research.md) and
  [../storage-backup-research.md](../storage-backup-research.md).
