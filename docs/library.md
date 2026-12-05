# The library: import, duplicates and stacks

The vault keeps images by content (an image *is* the BLAKE3 hash of its
file) and where their copies are as data (see [persistence.md](persistence.md)
and the `helios-vault` crate). The library operations of `helios-library`
work on top of it: they bring files in, measure what makes two photos
near duplicates, and group photos into stacks. They run the same from the
command line (`helios import`, `helios stacks`, see [cli.md](cli.md)) and
from the desktop (the `library.*` commands).

Under way (2026-11-08): the vault records every image Helios sees on
every known volume, and import becomes a flag plus the copies the backup
strategy asks for; see [design/image-map.md](design/image-map.md).

## The Library and the map

An image is **in the Library** when its flag says so, with when and by
what it was set (an import, the user, an agent, `migrated` for the
images a vault held before the flag existed). Every read of the Library
leaves the other images out: its listing, queries and cursors, stacks
(a member out of the Library is not shown; a stack left with fewer than
two is not shown at all), every location the scan and the Storage page
count, backup status and backup jobs, and "safe to format" (a card file
whose image is out of the Library is not held by it). An image out of
the Library keeps its marks, versions and sightings; putting it in or
out is one undo step of the library, which moves the flag only.

**Import is a flag.** An import records each file it brings (its image
if unknown, off the Library, and its sighting), then sets the flag, with
when and the import's job as what set it (`library_by: import-12`).
Recording an image (`Store::add_image`) never puts it in the Library:
only an import does (the CLI's `helios import`, importer plugins,
darktable imports, files dropped or opened). A file added where it is
and seen before, unchanged since (the same size and modification time,
its content known), is flagged without being read again. Copies follow
the placement: "Add where they are" makes none, "Copy into the Library"
makes one by the verified copy, and the strategy's backups come after
(on import) from the backup job; each copy is a sighting where it
landed. Duplicates and "in your Library" are lookups on the flag: an
image only seen, or whose import was undone, is no duplicate.

The vault also keeps **sightings**: one file at one place (a volume and
its path there, or an absolute path on no volume yet), with its size and
modification time, and what reading it told: its partial hash, its image
once fully hashed, its capture time, camera and lens, when it was first
and last seen and last verified, its presence, and what listed it. A
location is the sighting of a file whose image is known. Imports, scans
and backups write them, and so does every source the import window
lists, folders and cards (`seen_by: import`) and files dropped or pasted
(`drop`): each file's place (the volume holding it and its path there),
size and modification time, the partial hash when the "in your Library"
prefilter read it anyway, then the capture time and camera its glance
tells. Nothing is read for the map alone. A file listed again unchanged
keeps what was read of it; changed in place, it is read again, except a
Library file, left to the background job. Rows are written off the
interface thread, a few hundred per transaction
(`helios_library::map::Recorder`). `system.map.record` says what is kept:
`listings` (the default), `everywhere`, or `import` (listings keep
nothing). File dialogs record once egui-pop's file browser has a source.

**The `map` job** reads what the map knows, one low-priority job in the
jobs centre (`helios_library::map_job`): first the files in view in the
import window (their partial hash), then Library files never verified
by their full hash, then the files of volumes just plugged in, then
duplicates to confirm (same size and partial hash as an image: the full
hash links them to it), then every other file without a partial hash.
It never reads a blacklisted place nor a file changed since it was
listed. It waits while an import, an export, a batch, a backup or a
render runs, and on battery (Linux reads `/sys/class/power_supply`;
Windows and macOS count as on mains for now); it can be paused and
cancelled in the jobs centre, and starts again when there is something
new to read or an hour later. It prunes the map (below) at most once an
hour. Its entry shows while it has work and ends once it has none.

**Forget a volume or a folder** drops its sightings not in the Library
and marks the folder `forgotten` in the `folders` table: listings and
scans leave it out until it is listed again on purpose
(`Vault::forget`, `Vault::folder_listed`). The commands
`library.forgetFolder` (`path`) and `library.forgetVolume` (`volume`, its
id) do it, from a source's menu in the import window ("Forget this
folder") and a volume's "Forget what was seen here" on the Storage page;
the volume itself stays known. The upkeep
(`Vault::prune_sightings`) drops sightings not in the Library missing
for longer than `system.map.keepMissing` (30 days), then the ones seen
longest ago past `system.map.limit` (1,000,000); Library sightings are
never dropped.

**The blacklist** keeps places out of the map: never recorded, never
thumbnailed into the cache. By default (`system.map.defaults`, on):
Helios's own data (`.helios/`, `.helios-part/`, its data and cache
folders), folders tagged `CACHEDIR.TAG`, version control and build trees
(`.git`, `.hg`, `.svn`, `node_modules`, `__pycache__`, `.venv`), hidden
folders and files, NAS thumbnails (`@eaDir`, `.@__thumb`), trash folders,
other photo applications' caches and libraries (`*.lrdata`,
`*.photoslibrary`, Capture One's `Cache`, darktable's `mipmaps-*`), and
the system's folders: on Linux `/proc`, `/sys`, `/dev`, `/run`, `/tmp`,
`/var`, `/usr`, `/etc`, `/boot`, `/snap`, `/opt`, `~/.cache`,
`~/.local/share`, `~/.var`; on Windows `C:\Windows`, `Program Files`,
`ProgramData`, `%APPDATA%`, `%LOCALAPPDATA%` and every volume's
`System Volume Information` and `$Recycle.Bin`; on macOS `/System`,
`/Library`, `/Applications`, `/private`, `/usr`, `/opt`, `~/Library` and
every volume's `.Spotlight-V100`, `.fseventsd`,
`.DocumentRevisions-V100`, `.Trashes`. A folder excluded takes its
subfolders with it.

`system.map.exclude` adds rules, as a JSON list:
`[{"glob": "**/Private/**"}, {"glob": "Archive/Clients/**", "volume":
"uuid:5A3C-11F0"}, {"glob": "!**/.photos/**"}]`. A glob matches the
absolute path, or with `volume` the path inside that volume; `**` crosses
folders, `*` and `?` stay in one, case is ignored on Windows and macOS,
and a glob covers what the folder it names holds. A glob starting with
`!` re-includes what a default excludes; the last rule that matches
wins (`helios_storage::exclude`).

## Where the library is

The library is a folder (its root) holding `library.db`, the catalogue,
and the previews beside it. `helios-gui` never picks one silently; it
opens, in this order:

1. `--vault FILE`, a catalogue file named directly;
2. `--library-root DIR`;
3. `HELIOS_LIBRARY_ROOT`;
4. the root it remembers: `library-root` in Helios's config folder
   (`~/.config/helios/library-root`), one line, the folder's path;
5. a library already in Helios's data directory
   (`$XDG_DATA_HOME/helios`, else `~/.local/share/helios`;
   `%LOCALAPPDATA%\helios` on Windows, `~/Library/Application
   Support/helios` on macOS), the place used before the root was chosen:
   found and used as it is.

With none, the first page is "Where is your library?", before the
first-run setup: create a new library (a folder, `Pictures/Helios
Library` suggested, with the room left on its disk) or open an existing
one (a folder holding `library.db`). The choice is remembered and Helios
starts again on it: the library is opened before the window, so it is
not swapped in place. "Switch library…" (Library menu) offers the same
two choices. The import window's choices are kept per library file.

A library root that has gone is never replaced by a new, empty library.
Helios records each root whose library it opened (`library-roots` in its
config folder, one path per line). A root from steps 2 to 4 that holds
no `library.db` is **not reachable** when:

- it is the root remembered (step 4) and its folder is missing (a disk
  unplugged, a share offline);
- or it is recorded: a library was opened there, so an empty folder is
  a mount point with nothing mounted, not a new place.

Helios then opens "Your library is not reachable" first, with the folder
and the reason. **Try again** checks it again (Helios also checks on its
own every few seconds) and starts on it once it is back. **Locate the
library…** opens it from its new place (a folder holding `library.db`),
remembered from then on. **Create a new library…** says the new library
starts empty, then makes it. A root that is neither remembered nor
recorded (a new `--library-root` folder, missing or empty) is made into a
new library, as before. A `--library-root` or `HELIOS_LIBRARY_ROOT`
folder that holds other files and no library gets none made inside it
(as the node refuses it): "Where is your library?" opens on that folder,
saying it holds other files, so the person picks an empty folder or an
existing library. After Locate or Create, Helios starts again on
the root remembered, without the `--library-root` or
`HELIOS_LIBRARY_ROOT` it was launched with.

When the library cannot be opened (an error reading it, a read-only
disk), a toast says why and Helios runs without one: the import window
shows "No library is open" with the reason, its Import button is off,
and the import commands refuse with the same reason.

## Import

```bash
helios import --vault library.db /media/card                      # a mounted card, referenced
helios import --vault library.db --copy --into ~/Photos /media/card
helios import --vault library.db --copy --rename '{date}-{seq}' /media/card
helios import --vault library.db --duplicates keep ~/Pictures/2024-06-trip
helios import --vault library.db --new --no-wait /media/card        # only what is new, not waited for
```

The node answers at once with a promise and imports in the background;
the command waits for its outcome and prints the report, unless
`--no-wait` ([cli.md](cli.md)).

**Sources.** A folder and its subfolders, a single file, or a mounted card:
a folder holding `DCIM` is read from there. A phone speaking MTP is not a
source yet; mount it as a folder first.

**Placement.**

- `--reference` (the default): files stay where they are, the vault records
  where it saw them. A file already known at that place is only verified.
- `--copy`: files are copied into the library folder, as
  `YYYY/YYYY-MM-DD/<name>` by capture date (`undated/` without one), or as
  `--layout` says: `month` (`YYYY/YYYY-MM/`), `year` (`YYYY/`) or `flat`
  (the library folder itself). The
  library folder is given once with `--into DIR` and remembered in the
  vault. The source is read once: the copy is hashed as it is written
  (the hash is the file's identity, so duplicates are found before the
  copy takes a name), then read back and takes its name only when it
  holds the same content; until then it waits in the library folder's
  hidden `.helios-part/` folder, where its signals are measured too.
  Nothing is ever overwritten: a name taken by
  another file gets `-1`, `-2`..., a name holding the same content is used
  as it is. The copy keeps the original's modification date. The source is
  left as it was.

**Renaming** (`--rename PATTERN`, copies only: a referenced file stays as it
is). Fields: `{date}` (`YYYYMMDD`), `{time}` (`HHMMSS`), `{year}`, `{month}`,
`{day}`, `{camera}` (the model), `{maker}`, `{frame}` (the camera's frame
number), `{stem}` (the original name without its extension), `{seq}` (the
file's place in this import, from 1, four digits) and `{seq:N}`. The
original extension is kept. A field without a value writes `unknown`.

**Sidecars.** A copy takes its XMP sidecars along, renamed with it as
darktable names them: the base `NAME.EXT.xmp` and each duplicate
`NAME_NN.EXT.xmp` (matched as `helios import-darktable` matches them). A
sidecar whose new name is taken is left out and listed, never written
over.

**darktable edits.** The desktop's imports (and `library.import`, unless
`darktable` is false) also keep each file's darktable sidecars as versions
of its image, as `helios import-darktable` does (the same code,
`helios_library::darktable`): the base sidecar and each `_NN` duplicate
become first-edit versions side by side, never merged, and only the base
gives the image its rating. They are read where the file came from, so a
copy gets them too. Each file's line lists them under `darktable`, with
their import report (items not applied, modes substituted) or their
error; the report counts `edits` kept, `edits_reported` and
`edits_failed`. Importing again adds nothing for a sidecar already kept.
A sidecar whose image is not imported (an orphan) is left to `helios
import-darktable`, which keeps it in the vault's import record.

**One job.** An import reports as a job (see [jobs.md](jobs.md)), so the
desktop shows it in the jobs centre: `helios.job.started` (kind `import`, id
`import-<n>`, its title and the number of files), one `helios.job.progress` per
file (`done` of `total`, the file at hand as its `item`, the files failed
and skipped so far), a `helios.job.log` line per file brought in, a
`helios.job.item_failed` per file that failed, then `helios.job.finished`, or
`helios.job.failed` when it cannot start (a missing source, no library folder for
a copy). A file that fails does not stop the others.

**Safe to format.** At the end of a copy, each card read (a source
holding `DCIM`) is checked by content hash: a photo counts when the
library holds its image with a file in the library folder (a copy
verified as it was written, or one made before). The report's `cards`
lists each card (`path`, `label`, `photos`, `missing`,
`safe_to_format`) and the job's log says "EOS_DIGITAL: safe to format"
or "EOS_DIGITAL: 2 photos not in the Library" (a file that failed, a
duplicate of a referenced file left out, a file not reached). Helios
never formats a card itself.

**A lost source pauses.** A card taken out or unmounted (its `DCIM`
gone), or a folder moved away, mid-import does not fail every file left:
the job pauses (`helios.job.paused`, its reason also a log line: "Reinsert
EOS_DIGITAL to go on", the card's name being its mount folder's), looks
for the source again every quarter of a second, and resumes
(`helios.job.resumed`) once it is back, the file under way tried again. A paused
import can still be cancelled.

**Cancel.** The jobs centre's Cancel (`job.cancel` with the job's id), or
Ctrl-C for `helios import`, stops the import before its next file. A copy
under way stops too, and its hidden part (in `.helios-part/`) is removed: no
half-written file is left. The files done stay imported; the job ends
`helios.job.cancelled` and the report says `"cancelled": true`.

The CLI prints one JSON line per file (`path`, `id`, `status`, and
`duplicate`, `to`, `sidecars`, `signals`, `error` when they apply; a file
stopped by a cancel says `cancelled`), then `{"report": ...}`; it exits
with 1 when a file failed, 130 when interrupted.

## Exact duplicates

The content hash of the whole file is computed for every file (streamed,
never held in memory), unless the file was seen before unchanged and its
content is known. A file is an exact duplicate when its image is in the
Library (a lookup on the flag) (`"duplicate": {"of": "library", "at": [...]}`), or when an
earlier file of the same import had it (`{"of": "source", "first": ...}`).
`--duplicates` says what to do:

| Policy | What happens |
|--------|--------------|
| `skip` (default) | left out: status `skipped` |
| `keep` | imported as one more copy of the same image: status `located` (a copy is made with `--copy`) |
| `ask` | left out and listed (status `asked`), for whoever started the import to answer, by importing those files again with `skip` or `keep` |

Nothing is ever deleted, whatever the policy. A file that changed (same
path, other content) is a new image, except the file of a Library photo:
changed by another application, it stays that photo, with its marks and
edits; the thumbnail re-check records its new content, makes its
thumbnail again and marks it "changed outside" until acknowledged on the
Health page (`library.changedOutside.acknowledge`).

## Near-duplicate signals

Exact duplicates share a hash; near duplicates (a burst, a bracket, a
re-encode) do not. Each import measures, for each image, and keeps in the
vault (namespace `signals`, one document per image):

- `phash`: a 64-bit difference hash of the embedded preview of a raw (or of
  the picture itself, or of a small decode of the mosaic when a raw has no
  preview): the preview is reduced to a 9 x 8 grey thumbnail and each bit
  says whether a cell is darker than its right neighbour. Near-identical
  frames differ by a few bits; a change of exposure moves few of them;
  another scene differs by about half. `hashed` says what was hashed;
- `taken`: the capture time from EXIF (`DateTimeOriginal` and its
  sub-seconds), read as the camera's clock (only differences are used);
  the file's modification time when there is none (`taken_from`: `exif` or
  `file`);
- `exposure_time`, `aperture`, `iso`, `exposure_bias`, `maker`, `model`;
- `frame`: the camera's frame number (EXIF `ImageNumber`), else the digits
  the file name ends with (`frame_from`);
- `burst`: a burst identifier, for cameras that write one (none read yet:
  it waits for maker notes);
- `sharpness`: the variance of the Laplacian of a grey thumbnail at most
  512 pixels a side.

## Stacks

A stack gathers images that are one shot in practice: its members, the one
shown on top, and whether it is shown expanded or collapsed. An image is in
one stack at most. Making or dissolving a stack never touches its images.

```bash
helios stacks --vault library.db list
helios stacks --vault library.db create IMG_0001.CR2 IMG_0002.CR2 --top IMG_0002.CR2
helios stacks --vault library.db top STACK IMAGE
helios stacks --vault library.db expand STACK      # or collapse
helios stacks --vault library.db dissolve STACK
```

An image is named by its id or by a file the vault knows.

In the desktop's Library, Ctrl+G groups the selection into a stack
("Group into Stack"; the stacks the photos are in are merged, the photo
under the cursor goes on top), Ctrl+Shift+G ungroups the stacks of the
selection ("Unstack"), and "Move to Top of Stack" in the grid's context
menu puts the photo under the cursor on top. Each is undone with
Ctrl+Z.

## Suggesting stacks: `stacks.suggest`

`stacks.suggest` is a library decision: it asks a **resolver** for stacks
over a selection (every image when none is given), and records the
proposal. Nothing is applied until a person accepts.

```bash
helios stacks --vault library.db suggest                 # proposal: decision stacks.suggest-1
helios stacks --vault library.db accept stacks.suggest-1 # every group becomes a stack
helios stacks --vault library.db accept stacks.suggest-2 --groups 0,2
helios stacks --vault library.db decline stacks.suggest-3
helios stacks --vault library.db decisions
```

The default resolver, `rules`, goes through the images in capture order.
A frame continues the group of the one before it when:

- they come from the same camera (when both say), and
- they are the same burst, or were taken within `--window` seconds (2 by
  default), or, when neither has a time, have consecutive frame numbers;
  and
- their perceptual hashes differ by at most `--distance` bits (10 of 64),
  or by at most 18 when their exposures differ by 0.3 stop or more (a
  bracket changes the picture more than a burst).

A group of two or more is proposed, as a `burst` or a `bracket`, with a
reason, and the sharpest member (by the variance of the Laplacian) as its
proposed top. Images already in a stack, or without signals, are left out
of a suggestion and listed in `left_out`.

The decision is kept in the vault (`library/decisions`) with the
vocabulary of decision nodes (see [module-contract.md](module-contract.md)):
the proposal (the groups, the resolver's model and version, its
rationale, when), then the answer: `accepted` when every group is taken,
`corrected` when only some are (`--groups`), each with who answered and
the model they answered; a declined suggestion is recorded as a human
answer with no stacks. Each accepted group becomes a stack made by
`decision:<id>`, its proposed best on top. A decision is answered once;
asking again makes a new one. Changes are announced on the bus
(`helios.library.decision`, `helios.vault.stack_changed`).

Resolvers are picked by name (`--resolver NAME`): `rules` is the only one
today. A resolver that calls a model plugs in under its own name, through
the same interface (`helios_library::stacks::StackResolver`), when the AI
models work brings them.

## On the desktop

With a vault open, the desktop declares the library commands, run from the
palette or by an agent:

| Command | Arguments |
|---------|-----------|
| `library.import` | `path` (or `paths`, several files and folders as one import); `copy`, `into`, `rename`, `duplicates` as on the command line; `darktable` (`false` leaves the sidecars out). Runs in the background as a job, in the jobs centre and cancelled from it; the library is filled again when it ends |
| `library.importSource` | `path` (a card or folder; the import dialog asks for it when absent); `copy`, `darktable`, `remember` (see below). The import window's Import runs it per source ticked |
| `library.importWindow` | `source` (the card or folder it opens on). Opens the import window (see `docs/design/import-window.md`): cards and cameras first, recent folders, favourites, "Choose a folder…". File > Import… (Ctrl+Shift+I), the empty library's "Import photos…" and the toast of a card inserted run it |
| `library.importFiles` | `paths`; `copy` (`true`: into the library folder, `false`: referenced); `ask` (`true`: without an import source, the import dialog asks first); `darktable`. An import placed, renamed and with duplicates handled as the workspace's import source says, unless `copy` is given: what a paste of files and a drop on the window ask for |
| `library.stacks.suggest` | `images` (ids; every image when absent), `resolver` |
| `library.stacks.accept` | `decision`, `groups` (all when absent) |
| `library.stacks.decline` | `decision` |
| `library.stacks.list` | |
| `library.stacks.dissolve` | `stack` |

### Importing from the desktop

Importing is always within reach, whatever the workspace (decided
2026-11-06):

- **File > Import…** (Ctrl+Shift+I, as in Lightroom) asks for a card or a
  folder;
- the empty **Library** and **Filmstrip** panels show **Import photos…**;
- files and folders **dropped on any Helios window** (the main one, a
  focus window, a detached panel's, the import window) are imported:
  Helios listens to egui-pop's `files.drop` request, after the file
  browser's; while files are dragged over a window, egui-pop shows
  whether something takes them;
- a paste of files (Edit > Paste) imports them, as before.

A workspace whose template has an import source imports as it says. Without
one, the import dialog asks where the photos go: **referenced in place**
(the default: the files stay where they are) or **copied into the library
folder**. **Remember for this workspace** makes the answer the workspace's
import source (a `folder` source, duplicates skipped; one Edit > Undo
step), so the next import does not ask; outside a workspace there is
nothing to remember it in, and the box is not shown. The dialog's
**Read darktable edits** box (on by default; an import source's
`darktable: false` turns it off) keeps each photo's `.xmp` sidecars as
versions (see "darktable edits" above).

**Undoing an import (2026-11-07).** Each import that changed the Library,
finished or cancelled, is one step of the Library's history, labelled
"Import 124 photos" (the photos added or found at a new place). Edit ›
Undo (Ctrl+Z) with the Library, the Filmstrip or the Duplicates panel
shown takes it back when it is the newest step there (an edit made after
it is undone first); the History panel lists it under the `library`
scope. Undo takes the photos the import brought out of the Library
(their flag cleared) with the values and darktable edits it gave them,
and on photos the Library already had, the values an importer gave. What
Helios saw stays: the images, their sightings and measured signals, so
importing them again reads nothing it knows. Redo sets the flag and the
values again; "Remove from Library" clears the flag the same way. **No file is touched**: what was referenced stays where it is, and
the copies the import made stay in the library folder, sidecars
included. A later import of the same photos finds those copies there by
their hash and does not copy them again. A photo edited since the import
(a version saved) or found at another place since is kept, and a value
changed since is not set back. The steps last for the session.

When an import ends, a short toast says how many photos and darktable
edits came in. The darktable edits not kept whole (items not applied,
modes substituted, sidecars that could not be read) are listed in the
**Log** panel, one line per sidecar with its report, and the toast then
points there.

**File > Import from →** lists the importers that plugins declare (the
submenu is shown only when one is installed). Choosing one asks for what
it reads, a folder or a file, and where the photos go as above; the
plugin then lists the photos and what it knows of each (rating, reject,
colour labels, tags, title, description), and Helios imports them itself,
as any import: referenced or copied, duplicates and darktable sidecars as
usual. The values the importer gives are applied before the sidecars and
never overwrite what the library holds: a rating, reject, title or
description is set only where the photo has none, labels and tags are
added. What the plugin found, left out (a path outside the folder, a
file that is not an image) and warned about goes to the **Log** panel.
The scan is a job of its own in the jobs centre, cancelled there. See
docs/extensions.md, "Importers", for the protocol.

Helios ships one importer: **File > Import from → darktable library**.
Pick darktable's configuration folder (`~/.config/darktable` on Linux,
the one holding `library.db` and `data.db`); every photo file the library
holds comes in with its stars, reject, colour labels, tags (the whole
`places|France|Lyon` path as one tag) and title and description, and its
darktable sidecars as versions as for any import. The library is only
read, never written, and while darktable is running it is read from a
copy taken when the scan starts. Photos whose file is not on disk (a
drive not plugged in) are left out and counted in the **Log** panel: run
the import again once the drive is back. darktable 4.0 to 5.6 libraries
are read; see docs/darktable-library-import.md, "Status: implemented
(v1)".

## Culling on the desktop

The library panels are egui-pop's photo library widgets (its
`docs/library.md`) over the vault:

- **Library**: the search field, the sort, the marks of the image under
  the cursor (stars, colour labels, pick or reject, tags) and a
  virtualised thumbnail grid. Thumbnails are the raws' embedded previews (a picture itself),
  read in the background, the cells in view first, and shown as they
  arrive.
- **Filmstrip**: the same images in one row, sharing the grid's
  selection.
- **Compare** (closed by default): the two to four images selected side
  by side, each drawn from its edit, zoom and pan synced (a toggle); mark
  one best, then **Keep the best** picks it and rejects the others. One
  photo is active, outlined: a click or its name above makes another
  active, and its stars, colour labels and flag show above the photos.
- **The Compare place** (2026-11-11): the Library's **Compare** button,
  `C` or `library.compare` on two to four selected photos opens them in
  a place of their own (`helios.comparison`, the photos named in its
  payload, so the workspace reopens on them): the Compare panel in the
  centre, the filmstrip under it, as Lightroom's Survey view. The arrow
  keys move the active photo, which is the selection there, so the
  culling keys mark it. The comparison (its photos, the active one, the
  best, zoom and pan) belongs to the window's focus, not to the library
  view, so it can become a window of its own. File > New workspace
  offers "Compare", a workspace that opens there. It is left back to
  the place it was entered from, the grid (2026-11-17): Escape
  (`compare.leave`), `C` or the gallery's button again (a toggle,
  "Back to grid" while comparing), the view's **Back to grid**, the
  Compare panel closed, or the breadcrumb's back.
- **The comparison is a list** (2026-11-18): the photos compared are
  a list of their own, one to four, that never writes a gallery's
  selection or cursor. Photos go in with "Add to comparison" in the
  Results' and the filmstrip's context menu (the selected photos) or
  `compare.add`, and out with Delete on the Compare panel (the active
  photo) or `compare.remove`; `compare.set` compares exactly the photos
  named, `compare.clear` empties the list and leaves Compare, and
  `compare.active` says which photos are compared and which one is
  active (`image` makes another one active). The active photo and the
  best stay through the edits. The list is the Compare place's payload,
  so the workspace reopens on it. A list of one photo waits for a
  second one (one photo as a loupe is a later step).

**Sorting** (2026-11-11, see [design/library.md](design/library.md),
L3): the grid shows the photos by capture time, oldest first, unless
sorted otherwise. The Library toolbar's menu sorts by capture time,
import time, file name, rating, last edit or file size, and the arrow
beside it turns the order around; `library.sort` does the same for an
agent (`by`, `descending`; without `by` it answers the sort in force).
The vault sorts, in the query that reads the library: photos without a
value (never taken by a camera, never edited) come last either way, and
ties go by file name for the capture time, then by content, so the
order is stable. A stack's members follow its top photo. The sort is the
window's, kept with its workspace (`library.sort` in its template, one
Edit > Undo step each) and back when the workspace opens again. A mark
does not move a photo while culling: the order follows the next read
(an import, a scan, a sort).

Marks go to the vault as fields: `rating`, `labels`, `picked` and
`rejected` (a reject wins over a pick; taking either back keeps the
stars), and `tags`. Each mark runs egui-pop's library step
(`library.rate`, `library.flag`, `library.label`, `library.tag`), from a
key, the grid, the marks bar or an agent's `library.*` command, so a
plugin may veto or redirect it; what ran is what is written. A mark
applies to the selection, else to the image under the cursor.

**Culling keys**, while a library panel has the focus outside the
darkroom, or while culling (Lightroom's, and darktable's R and F2 to F5),
each a command a profile or a template may rebind (the whole map is in
[gui.md](gui.md), "Keyboard shortcuts"):

| Keys | Command |
|------|---------|
| 0 to 5 | `vault.rate.N` |
| P, X, U | `vault.flag.pick`, `vault.flag.reject`, `vault.flag.none` |
| R | `vault.reject` (toggled) |
| 6, 7, 8, 9 | `vault.label.red`, `.yellow`, `.green`, `.blue` |
| F2, F3, F4, F5 | `vault.label.yellow`, `.green`, `.blue`, `.purple` |
| S | `vault.stack.toggle` |
| B | `library.quick.toggle` (the target quick collection) |
| Ctrl+Shift+K | `library.filter.switch` (the recent filters; not while typing) |
| Ctrl+Shift+A, Ctrl+I | `library.select.none`, `library.select.invert` (not while typing) |
| Delete | `library.remove` (Remove from Library; not while typing) |
| Ctrl+Alt+Shift+Delete | `library.trash` (Move to Trash…; not while typing) |
| Ctrl+Backspace | `library.deleteRejected` (Delete Rejected…; not while typing) |
| Ctrl+[, Ctrl+] | `library.rotateLeft`, `library.rotateRight` (not while typing) |
| Ctrl+' | `library.duplicate` (not while typing; Ctrl+D and Ctrl+Shift+D with the darktable keys) |
| Left, Right | `vault.previous`, `vault.next` |
| Backspace, Space (culling only) | `vault.previous`, `vault.next` |

**Selection and marks in batches** (2026-11-13): besides the grid's
own selection, `library.select.none` and `library.select.invert` act on
the photos shown, and `library.select.similar` selects those taken the
same day as the selected ones (`by: "day"`, the default) or in the same
stacks (`by: "stack"`). `library.marks.copy` keeps a photo's rating,
colour labels, tags and title (`image`, else the photo under the
cursor) in the window, and `library.marks.paste` writes them on the
selection (or `images`): `merge`, the default, adds the labels and tags
and sets the stars and title the copy has; `overwrite` makes each mark
pasted the copy's. For example, the tags and title of one photo on the
selection, replacing theirs:

```bash
helios run library.marks.paste --json '{"marks":["tags","title"],"mode":"overwrite"}'
```

**Remove from Library** (2026-11-14): Delete in the grid, or the
grid's context menu, takes the selected photos out of the Library
(`library.remove`, `images` else the selection), as Lightroom's "Remove
from Catalog": only their Library flag changes; their files, marks,
edits and stacks' records stay, and an import finds them again by their
hash. It is one step of the library's history: Ctrl+Z puts them back.
Nothing is asked first, since nothing is lost. The desktop writes it
through the node's `library.images.remove` (docs/protocol.md).

**Move to Trash… and Delete Rejected…** (2026-11-14, reworked
2026-12-02): the grid's context menu, Ctrl+Alt+Shift+Delete
(`library.trash`, the selection or `images`) and Ctrl+Backspace
(`library.deleteRejected`, the rejected photos shown), as Lightroom's
"Remove and Delete from Disk" and "Delete Rejected Photos". Both ask
first, naming how many photos.

**Trash** (2026-12-02). Deleting a photo is not removing a copy: it
removes the photo from the whole system, every copy on every node. But
the delete is logical. The photo goes to the Library trash
(`library.images.trash`): it leaves the Library and its queries, no
file is touched, every copy stays, and no copy quorum is asked. It can
be put back (`library.images.restore`); `library.trash.list` lists the
trash, the oldest first.

- **A quota.** The trash keeps what it holds while there is room:
  `library.trash.quota_gb`, 20 GB by default (a size that holds a few
  hundred raw files, kept whatever the disks). Past it, the photos
  trashed longest ago are purged first.
- **A purge** deletes every copy on every node: this node's files go to
  the system trash where there is one (freedesktop.org's on Linux, the
  Recycle Bin, the Finder's Trash), else for good, journaled as a trash
  job (`library.trash.jobs`); the photo is recorded purged, and each
  other node deletes its own copies when it receives that record, at
  once when reached, else when it next connects.
- **Empty Trash** (`library.trash.empty`) purges everything in it.
- **When Helios needs space** (a backup run short of room, or an import
  whose library folder is short of room, before anything goes to the
  temporary support), it purges the trash, oldest first, before it gives
  up any copy of a photo still in the Library. The trash's files count
  against the library folder's quota until purged. A purge made for room
  deletes for good, never to the system trash: one on the same disk would
  free nothing, and the photo went through the Library trash already
  (the quota's purges and Empty Trash still use the system trash).
- **A volume unplugged during a purge** keeps its file (refused, said in
  the job). The volumes' scan keeps following the trashed and purged
  photos' files; when it finds one of a purged photo again, that file is
  deleted (to the system trash where there is one), journaled.

**The Trash view** (2026-12-02): Explore's **Trash** mode in the Library
window, as a file manager's Trash place. It lists the photos in the
trash, the oldest first, each with its size and when it was trashed,
and the total against the quota. A click chooses a photo; **Restore**
(`library.restore`) puts the photos chosen back. **Empty Trash…**
(`library.emptyTrash`) asks first, in the window's question, naming how
many photos and their size and that every copy on every node goes for
good. It is an Explore mode, not a query key (`in:trash`): the vault's
queries answer only photos in the Library, and a trashed photo is out of
it. Each delete the desktop sends carries the `library.trash.quota_gb`
the settings say.

**Removing copies** of a photo that stays in the Library
(`library.copies.trash`, and the strategy's own freeing) is another
matter: each copy is checked against the photo's copy quorum, the
minimum of its backup rule (one verified copy when the library has no
strategy). Only verified copies count, an offline node's copy only if
verified within the last 30 days. A copy whose removal leaves the
quorum met goes; the last verified copy, or one whose removal breaks the
minimum, stays with the reason and the counts ("This is the last
verified copy.", "The rule needs 2 normal or 1 protected copy; 1 normal
would remain."); one whose removal relies on an offline node's copy
waits for an answer. "Delete anyway" (`anyway`) sends those, journaled.
Never on a memory card, nor on a volume not plugged in.

**Rotate** (2026-11-14): Ctrl+[ and Ctrl+] (as Lightroom and
darktable), or the grid's context menu, turn the selected photos a
quarter counter-clockwise or clockwise (`library.rotateLeft`,
`library.rotateRight`, `images` else the selection), and "Reset
Rotation" (`library.resetRotation`, darktable's) turns them back to
their file's orientation. The turn is the photo's `rotation` field
(quarter turns clockwise, on top of the file's EXIF orientation), not
an edit: the file is not touched. It is one step of the library's
history (Ctrl+Z turns them back), written through the node's
`library.images.rotate` (docs/protocol.md). The grid, the filmstrip
and Compare turn the pictures they show: a thumbnail is read again from
the thumbnails' cache, not decoded from the file (a raw's render in
Compare is made again); the darkroom does not turn the image yet.

**Duplicate** (2026-11-14): Ctrl+' (Lightroom's "Create Virtual Copy"),
Ctrl+D with the darktable keys, or the grid's context menu, make a new
version of each selected photo (`library.duplicate`): a copy of its
current edit, kept as a new head beside the others, with its own edit
history from there. "Duplicate Original" (`library.duplicateOriginal`,
darktable's "duplicate virgin", Ctrl+Shift+D with its keys) starts the
copy from no edit. The copy is the newest head, so the darkroom opens
it next. Marks (rating, labels, tags, rotation) stay the photo's, shared
by its versions (L-C5). The grid keeps one cell per photo and counts its
versions in a badge ("2 versions"), darktable's duplicates included.
Written through the node's `library.images.duplicate`, read with
`library.versions.heads` (docs/protocol.md).

**Versions strip** (2026-11-14): under the marks of the photo under the
cursor, a photo with more than one version shows each with its number
and name ("1 Copy", "2 Copy"), the current one highlighted. A click
makes another one current: the version the darkroom opens and the grid
shows (`library.versions.switch`, kept in the photo's `current_version`
field). Once that version is edited, its continuation is the newest
and current. "Remove Version…" (`library.removeVersion`, the grid's
context menu) asks first, then removes that copy and the edits only it
holds (`library.versions.remove`); the history it shares with the other
versions stays, and a photo keeps one version. Both are steps of the
Library's history: Ctrl+Z picks the version before or brings the copy
back. Each version in the strip shows a render of its own edit.

**Versions as cells** (2026-12-03): "Show Versions as Cells", beside the
Results' "View as", shows a photo with more than one version as one
cell per version, side by side, each drawn from its own edit's render
with its number on a badge ("v2"); screen readers name it "IMG_0012.jpg,
version 2". The "2 versions" badge is then left out. The option is each
pane's, kept with it in the layout (`library.view.set` with `versions`:
`badge`, the default, or `cells`). Marks stay the photo's: rating or
labelling one version's cell marks the photo, so its other cells show
the same marks, and commands act on the photos selected. Opening a cell
(Enter, a double click) makes its version current
(`library.versions.switch`, one step of the history), then opens it.

`vault.autoAdvance` (or the Auto-advance box) moves the cursor to the
next image after each mark, as Lightroom's Caps Lock mode. The grid's
own keys (arrows, Shift and Ctrl with them, Space, Ctrl+A, Enter, + and
-) work as egui-pop describes; it reads no culling key itself, so a key
taken away stays away; Enter or a double click opens the image
in the viewport.

**Keywords** (2026-11-14): the Keywords section of the sources panel
draws the photos' tags as a tree, levels written with `|`
(`Animals|Dog`, as darktable writes them and imports bring them), each
branch with how many photos carry it or a keyword below it (a photo
counts once per branch). A click shows a branch's photos, with the
other filters (`keyword:Animals` in the search field, `library.keyword`
for an agent); a click on it again shows them all. Drag a branch onto a
photo of the grid to tag it (the selection, when the photo is in it),
or photos onto a branch; the branch's menu adds it to the selected
photos or takes it off them, with the keywords below it
(`library.keyword.add`, `library.keyword.remove`). "Rename…" and "Merge
into…" (or a branch dropped onto another) change the branch on every
photo at once, through the node's `library.keywords.rename` and
`.merge` (docs/protocol.md): one step of the Library's history, which
Undo takes back. A keyword keeps its identity through it: the smart
albums' rules, the metadata templates, the pinned and recent filters and
the synonyms that named the branch name the new path, so a smart album
or a saved filter still finds the same photos; the saved import sources
that add a keyword of it to what they import add the new path (said in
Activity, and set back by Undo too). The Rename dialog says what else
it updates ("Also updates templates: 2, smart albums: 1"). `library.keyword.list` lists the branches with their
counts and synonyms. "Synonyms…" in a branch's menu (or
`library.keyword.synonyms`) gives a keyword other names, separated by
commas: its photos are then found under them too (`tag:hound`,
`keyword:hound` or the word `hound` finds the photos tagged
`Animals|Dog` once `hound` is one of its synonyms), and the row's tip
lists them. They are kept beside the keywords, not on the photos, follow
a rename or a merge, and Undo takes a change back. The darktable library
and Lightroom catalogue importers bring each keyword's synonyms along,
added to those it has (none removed, none twice). Not yet: writing them
to XMP sidecars.

**Metadata** (2026-11-15): the Metadata section of the Library (the
main window's panel and the Library window) replaces the marks row. It
shows the capture details of the photo under the cursor (camera, lens,
exposure, when it was taken) and edits the whole selection: title,
description, creator, copyright, rating, colour labels, flag and
keywords. A field the selected photos share shows its value, else
"‹mixed›"; a value typed (Enter, or leaving the field) is set on every
selected photo, and a "‹mixed›" field left alone keeps each photo's
value. A colour label or a keyword is added or taken off alone, the
others kept. Each edit is one step of the Library's history (Undo takes
it back), made by the node's `library.meta.set` (docs/protocol.md);
`library.metadata.set` and `library.metadata.get` do the same for an
agent, and a `command.batch` of them is one step. Templates keep a
description, creator, copyright and keywords under a name, per library:
"Save as template" keeps what the selection shares, "Apply" sets it on
the selection (one step), "Delete" forgets it
(`library.metadata.template.save`, `.apply`, `.delete`, `.list`). The
rating, label and flag keys of the grid stay marks outside the history.

**Save Metadata to Files** (L14, Ctrl+S in the Library, as Lightroom,
and in the grid's menu): the selection's rating, colour labels,
keywords, title, description, creator, copyright and turn are written
into the XMP sidecar beside each copy of each photo, darktable's
`photo.ext.xmp`, so darktable, digiKam and the applications reading
that name see them. An existing sidecar is merged: only those
properties change, darktable's history and everything else stay as
they were. Raw files are never written. It runs as a journaled job (the
node's `library.sidecars.write`, docs/protocol.md), its end said in the
bell. A sidecar changed outside Helios since Helios last wrote it is
not overwritten: its photo gets the "changed outside" badge, and the
bell says how many. Keywords are written as Lightroom does:
`lr:hierarchicalSubject` holds their paths, `dc:subject` their last
part. Not yet: the keywords' synonyms in `dc:subject`, an "Overwrite" /
"Read theirs" choice in the Decisions panel for a sidecar changed
outside (`library.sidecars.write` with `job` and `overwrite` does the
first), and an automatic mode.

**Stacks.** A stack shows collapsed in the grid and the filmstrip: its
top image with a count and a chevron; the chevron, S or
`vault.stack.toggle` expands it (its members follow the top image), and
the vault keeps it so. The **Stacks** panel (closed by default) lists the
`stacks.suggest` proposals waiting: each group (a burst or a bracket, why
on hover) with its images, the one proposed on top starred, and a box to
take it. **Accept all** records `accepted`, **Accept the checked**
`corrected` (only the groups checked become stacks), **Decline** a human
answer with no stacks. **Suggest stacks** asks the `rules` resolver over
the images selected (two or more), else over every image; **Show**
selects a group's images, to look at them in the grid or the Compare
panel.

**Duplicates.** The **Duplicates** panel (closed by default) lists the
exact duplicates each import from the desktop found: the file, what it
duplicates (the library's copies, or the earlier file of the same
import), and what the import's policy did with it (skipped, or kept as
one more copy). With `ask`, each one waits for an answer there, **Keep**
or **Skip** (or all of them at once), and a note says so when the import
asks: keeping imports that file again with `keep`, placed and renamed as
its import said; skipping leaves it untouched. Nothing is deleted.

**The intake template.** The built-in workspace template **Import, cull,
de-duplicate** (see [templates.md](templates.md)) sets all of it up for
the first step of a shoot: the grid central with Compare and the image
(the loupe) as its tabs, the Stacks and Duplicates panels beside it, the
filmstrip under; a card copied into the library and renamed
(`{date}-{seq}`), its duplicates asked about, stacks proposed after each
import; auto-advance on; the culling keys also while the image has the
focus (there they replace the mask tools' keys).

**Copy and paste (2026-10-28).** While the grid or the filmstrip has
the focus, Edit › Copy (Ctrl+C) copies the images selected, or the one
under the cursor (`application/x-helios.images+json`: each image's id,
its file name and where its file is); other applications get the file
names, one per line. Edit › Paste (Ctrl+V) there imports, after a
confirmation, what the library lacks: the images copied that it does not
hold (the same file hash), from their files, or the files and folders
another application's text names (absolute paths or `file://` URIs, one
per line, as file managers copy them). An image the library holds
already is a reference: nothing is copied, and a paste with nothing to
import is refused with the reason. The import is `library.importFiles`,
one job like any import, placed as the workspace's import source says;
paste special (Ctrl+Shift+V) chooses **Import the files where they
are** or **Copy the files into the library folder**. Each import is one
undo step (see "Undoing an import" below).

**Files and images with other applications (2026-10-28).** Edit › Copy
files (`library.copyFiles`) puts the files of the images selected on the
system clipboard as a file manager copies them (`text/uri-list` on Linux,
a file list on Windows and macOS), paths whole: the user asked for the
files, where a plain copy gives their names only. Images without a file
at hand are left out and said. Edit › Paste from other applications
(`library.pasteFiles`, with a dry run) reads what another application
copied: files a file manager copied are imported as above; an image (a
browser's or an editor's "Copy image") is saved as a PNG file and
imported, copied into the library folder. Both are asked first. A text
pasted with Ctrl+V that names no file (a file manager that gives names
only) takes the files the system clipboard holds beside it. Only the
user copies to and pastes from other applications: an agent neither
reads the system clipboard nor writes over it.

**Search.** The whole filter is one vault query, run in the statement
that opens the library's cursor, the same on every vault driver: the
search field's rating, labels (any of them), flags, tags (all of them)
and dates, and in its text Helios's own keys:

- `camera:<model>`, `lens:<lens>`, `type:<cr3>`: the capture fields,
  exact, served by the vault's index on text fields; a value with a
  space is quoted (`camera:"Z 8"`); several of one key take any;
- `folder:<path>`: a photo with a copy in that folder or below, present
  or not. The folder is written in any of these forms, all naming the
  same folder:
  - a node's name and a path on it: `folder:cloudy:/red_leader/nas/photo`,
    or `folder:cloudy:…/Japon/DCIM` (`...` too) for the folder of
    `cloudy` whose path ends so;
  - the end of a path, `folder:Japon/DCIM/112_PANA`, matched against the
    folders the library knows; when several end so, the term takes them
    all, and the completion list offers each, named with its node or
    disk;
  - a path on this computer, `folder:/media/card/DCIM` or
    `folder:"~/My photos"` (quoted when it holds a space);
  - the stored key, `helios-node:<vault id>/<volume>/<path>` for another
    node's folder, as saved scopes and agents may hold it.

  Explore and the completion list write the shortest readable form that
  names one folder, and the chip says the folder by its node and its
  last levels (`cloudy › Japon › DCIM › 112_PANA`), never by a node's
  key; saved scopes keep the stored key, so a node renamed keeps its
  folders. Typing `folder:` offers the other nodes and this computer's
  top folders; each `/` then offers the folders one level below, with
  their photos, as a shell completes a path, from the folders tree the
  node's tree service keeps (no vault read per key typed);
- `presence:present`, `presence:offline`, `presence:missing`;
- `backup:met` (or `ok`), `backup:short` (short, unverified or with no
  backup), `backup:unverified`, `backup:none`, measured in the query
  against the library's strategy and backup volumes.

The other words are looked for, whatever their case (accents
included), in the name the Library shows (the first present copy's file
name, else the start of the photo's id) and in its tags. A date is the
**capture day** by the camera's clock (`date:2024-06-01..2024-06-30`
takes both days whole), served by the vault's index; a photo whose
capture is not read yet matches no date. A filter shows stacks
flattened.

**Facet counts.** While a filter is in force, lines under the Library's
toolbar count its photos per value of each facet: rating (exact stars),
colour label, flag, camera, lens, file type, presence and, with a
strategy, backup state. They come in one more vault query, whatever
the size of the library; a click on a value adds it to the filter
(`rating>=N` for stars).

**Capture metadata.** Each photo's capture time, camera maker and
model, lens, focal length, aperture, shutter, ISO, width, height, EXIF
orientation and file type are read-only vault fields (`captured`,
`capture_offset`, `captured_from`, `camera_make`, `camera_model`,
`lens`, `focal_length`, `aperture`, `shutter`, `iso`, `width`,
`height`, `orientation`, `file_type`), read at import without decoding
a pixel. The capture time is the camera's clock (EXIF
`DateTimeOriginal`) read as UTC, in seconds, with the clock's offset in
minutes when the file says it (`OffsetTimeOriginal`); a file with no
EXIF time takes its modification time, in UTC (`captured_from: file`).
Photos imported before these fields existed are filled by a background
job of kind `capture` in the jobs centre, started with Helios: it reads
each photo's first present copy, or, for one on an unplugged disk, what
the import kept (its signals, its sightings); it keeps its progress in
the vault, resumes where it stopped, and does nothing once the whole
Library is done. No command changes these fields and they leave no
audit row: the file is their record.

## Storage

Where files live is described by **volumes** (the `helios-storage` crate;
design in [storage-backup-research.md](storage-backup-research.md)): an
internal or external disk, a card or stick, a network share, later a
remote store through a plugin. Each volume has:

- an **id** and how it was found, strongest first: a marker file Helios
  wrote (`.helios/volume.json` at its root), the filesystem's UUID, a
  share's address (`smb://nas/photos`), else its label and size ("weak":
  enough to say "reinsert EOS_DIGITAL", never to count a backup);
- a name (the user's, its label until then), a kind (internal, external,
  removable, share, remote), its capacity and free space, where it is
  mounted when online, and the physical drive behind it (two partitions
  of one disk are one drive);
- the **node** an internal disk belongs to (the machine's host name),
  and when and on which node it was **last seen**;
- whether it holds `DCIM` (a card or a camera), and its **roles**:
  library, archive, backup, ingest, scratch. A card starts as ingest, the
  disk holding the library folder as library; the user sets them on the
  Storage page;
- whether it is **off site** and whether it is a **RAID**, both set by
  the user. A RAID counts as one copy: it survives a dead disk, not a
  deletion, corruption or theft.

On Linux the volumes are read from `/proc/mounts`, `/dev/disk/by-uuid`,
`/dev/disk/by-label`, `/dev/disk/by-id` and `/sys/block`, with free space
from `statvfs`. On macOS, `diskutil info -plist` gives each mounted
folder's volume UUID, name and whether it is removable media, external or
internal (system volumes under `/System/Volumes` are skipped). On Windows,
each drive letter's type (removable or fixed), filesystem serial number
(written as Linux lists a FAT or exFAT UUID, so a card keeps its id
between the two), label and volume GUID come from the Win32 volume API;
network and optical drives are not listed yet. The import window's cards
are the removable volumes holding `DCIM`.

The volumes Helios has seen are kept in the vault (documents
`storage/volumes`): each scan updates what it saw and when, and a volume
not mounted stays known, offline, never dropped. The marker file is read
whenever present and written only when the user asks for it, never by a
scan.

Each location (a copy of a photo) names the **volume** it is on and its
path inside it, beside its absolute path. A background scan, at start,
when a volume is plugged in or out and every five minutes, records the
volumes and puts each location on its volume (one recorded before
volumes existed keeps its absolute path until then). The path inside the
volume is what counts: a disk mounted at another place, or given another
drive letter, still finds every photo on it.

## Missing files

A location is **present** (its file is there), **offline** (its volume
is not plugged in, or is an internal disk of another computer sharing
the vault) or **missing** (its volume is online, or it is on none, and
the file is not there). A photo is present when one copy is, offline
when none is but one is offline, missing otherwise. An offline photo is
not missing: its marks, tags and edits stay, and nothing is removed or
relinked because a disk is unplugged; plugging it in makes it present
again. `repair` (relinking moved files by content) checks present copies
only and never looks for an offline photo elsewhere.

In the Library, an offline photo's thumbnail carries an **offline**
badge; hovering it says "On Backup-2, last seen 2026-10-28 on studio".
A missing photo carries a **missing** badge. Opening an offline photo
(or the darkroom reopening one at start) says "Plug in Backup-2 to open
this photo", with the day and the computer it was last seen on, instead
of a bare "no copy present". When a scan changes where copies are (a disk
plugged in or out), the Library reads its photos again, so the badges
follow at once.

Reading the Library never touches the files. It goes through a cursor on
the vault, 2,000 photos at a time, each window one query that brings the
photos' marks and their copies together: the presence and the volume to
plug in are what the scans stored, the file's size and date those its
copy was last seen with. Once shown, the Library is brought up to date
by the cursor's changes: after an import, a scan or an undo it reads only
the photos added and those whose copies moved, and nothing at all when
the library did not change. At 100,000 photos the read is a few dozen
queries, never one per photo (see [performance.md](performance.md)).

### The Storage page

File > Storage… (`library.storage`) opens the Settings app at Storage ›
Volumes: a table of every volume the vault knows, those online first,
then the offline ones (`library.volumes`). Each row shows:

- its **name**, edited in place (Enter or leaving the field saves it,
  `library.volumeSet`);
- its state and kind, and a bar of its space used with its free space;
- its **roles** as toggles: Library, Archive, Backup, Ingest, Scratch
  (`library.volumeRole`);
- **Off site** and **RAID**, the user's flags (`library.volumeSet`);
- how many copies of photos the library holds on it, and whether the
  backup strategy copies to it;
- for an offline volume when and on which computer it was last seen, for
  an internal disk the computer it belongs to.

Every change is saved to the vault at once and kept by later scans. A
volume known only by its label and size (a weak identity), plugged in,
offers **Mark this disk…**: a confirmation explains what will be written,
and only once confirmed is the identity file `.helios/volume.json`
written at its root (`library.markVolume`). A card is never offered it:
Helios never writes to a card. "Scan now" scans it; "Forget…" asks
before dropping what the image map knows of its files not in the
Library. `library.storage` takes `{"volume": id}` to mark that row and
scroll to it, as the health check's free-space fix does.

## Backups

The library has one backup **strategy**, or none (a new library's
default). It is kept in the vault (documents `storage/strategies`, key
`library`) and set in the Settings app at Backup › Strategy, each part
saved at once (`library.setBackupStrategy`): how many verified **copies** each
photo needs, the **destinations** (any backup disk, any archive disk, or
one disk), whether one copy must be **off site**, and its **triggers**:
after each import, when a destination disk is plugged in, and by hand
("Back up now", `library.backupNow`). Per-shoot, per-import and per-card
strategies come later.

**How copies count** (`helios_storage::strategy::status`, giving `have`,
`want`, `off_site_ok` and `unverified`): a photo's backup copies are its
locations on volumes with the backup or archive role, present or offline,
whose copy was read back and matched by hash (recorded in
`storage/verified`). They count once per physical drive: two partitions
of one disk, or a RAID, are one copy. A volume known only by its label
and size never counts, and the library copy is not a backup copy.

**The backup job** (`helios_library::backup`, kind `backup`) copies each
photo short of its strategy from its library copy (never from a card) to
`Helios Backup/` on the destination, under the photo's path in the
library. Each copy is written to a hidden part file with its hash computed
while copying, read back and checked, then given its name; a name taken
by another file gets `-1`, `-2`..., nothing is overwritten, and a file
there already holding the photo is verified and kept. The copy is recorded
as a location (the disk, its path inside it, present, verified now).
Helios writes only to disks with a backup, archive or scratch role, never
to a card or an ingest disk, and only inside `Helios Backup/` or
`Helios Archive/`. A destination unplugged mid-run pauses the job ("Plug
in BACKUP_A to go on") until it is back, at any mount point; the job can
be cancelled, its copy under way removed. One run goes at a time.

**Safe to format**: with a strategy, a card is safe to format only when
every photo on it is in the Library and has its verified backup copies;
otherwise the import says "EOS_DIGITAL: in the Library, 3 photos short of
their backups: keep the card". Without one, the card is "safe to format (1
copy, in the Library: no backup set up)". A card left short is checked
again each time a backup job ends (`helios_library::import::card_safety`,
from the card's files and their images' locations), while it is still
inserted: once its photos have their backups, a toast says "EOS_DIGITAL is
safe to format: every photo has its backups".

**The import window's strategy line**, under the choices, says what
backups the photos will get: "2 copies: Backup disk (plugged in), NAS (not
seen for 3 days)", each disk the strategy copies to with whether it is
plugged in; without a strategy, "No backup set up:" and a button opening
the Storage page.

**Per photo**: with a strategy, each thumbnail of the Library has a badge
for its backups: "backed up" (its verified copies meet the strategy),
"backup short" (fewer verified copies than asked, or none off site when
one must be), "unverified" (copies on backup disks not checked by hash
yet) or "no backup". They are read once for the whole Library each time it
is filled (`helios_storage::strategy::statuses`). The search field takes
`backup:met`, `backup:short` (short, unverified or with no backup),
`backup:unverified` and `backup:none` (no backup copy at all, strategy or
not), run in the vault's query (see "Search").

### Catalogue snapshots

The catalogue (the vault database: ratings, tags, edits, collections) is
not beside the photos, so Helios keeps **snapshots** of it
(`helios_vault_sqlite::snapshot`, `helios_gui::catalogue`). A snapshot is
a copy made through SQLite's backup API from a connection of its own, in
one read transaction: consistent while Helios writes. It is written under
a part name, checked (it opens read-only, has a schema version and passes
`PRAGMA quick_check`), synced, then renamed: a snapshot that exists was
verified. They live next to the catalogue, in `<file>.snapshots/`, named
`<sequence>-v<schema>-<reason>.db`.

- **When:** every `catalogue.snapshotEvery` hours (daily by default; a
  thread looks every ten minutes), before a schema migration (the vault
  does it), and by hand ("Snapshot now" in the Settings app at Storage ›
  Catalogue,
  `library.catalogue.snapshot`).
- **Where:** next to the catalogue, and copied to each disk of the backup
  strategy plugged in, under `Helios Backup/catalogue/<library>/` (the
  catalogue file's stem). A copy is written to a part file, read back and
  checked like the snapshot, then named; one already there and whole is
  kept.
- **Retention:** `catalogue.snapshotsKept` (five by default) in each
  place, the oldest removed only once a new one is in place, never the
  last one.
- **Restore:** the Settings app's Storage › Catalogue lists the snapshots
  next to the catalogue and on the disks plugged in
  (`library.catalogue.snapshots`); "Restore…" asks first, then
  `library.catalogue.restore` checks the snapshot, asks the vault to put
  it in place and closes Helios, which starts again. At the opening, the
  snapshot is checked again, copied next to the catalogue and checked
  once more; the current catalogue (with its log) is kept aside as
  `<file>.before-restore-<time>`, then the copy takes its name. A step
  that fails leaves the catalogue as it was.
- **Health:** `catalogue.snapshots` reports the newest one, here or on a
  disk plugged in, read back at each run: none, or one that no longer
  reads back, is a problem; older than seven days, a warning.

## Not yet

- Phones over MTP as a source (mount them as folders).
- An interactive answer to `--duplicates ask` on the command line (the
  files are listed; the desktop asks, in its Duplicates panel).
- The comparison draws thumbnails at their size (256 pixels).
- Burst identifiers from maker notes; capture times of pictures (JPEG,
  TIFF) from their EXIF, which fall back to the file's date.
- Cancelling an import halfway (the job runs to its end).
- Ctrl+V with files or an image only on the system clipboard (no text
  beside them, as Windows' Explorer and browsers copy): egui-winit
  reads text only on the key and drops it when there is none, so
  nothing reaches Helios; Edit › Paste from other applications does it.
  Copy files gives the files only, no text beside them, and egui-pop's
  own copy still writes text only: both wait for egui-pop's system
  clipboard backend, which writes several formats at once. Collections,
  projects and stacks are not paste targets yet.
