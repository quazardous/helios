# One photo-access layer

Status: **analysis, proposed (2026-12-03)**. Nothing here is decided: the
owner decides from it. The inventory describes the code on `next` as of
that date, plus one fix in progress (section 1.9).

The owner's direction (2026-12-03):

- one layer handles every access to a photo's bytes (a thumbnail, a large
  thumbnail, a preview, the original, a byte stream) and delegates the
  physical access to the best copy: a local file, a card, the cache,
  another node over the link, a connector;
- its events go on the bus, but probably not the image data.

This note measures what exists, then proposes the bus contract, the data
plane, the driver trait, the cache, the error states, the migration and a
go or no-go.

## 0. In short

- **Today a photo's bytes are reached in about twenty places through four
  copy pickers.** `helios_vault::ReadOrder` (section 1.1) is the main one,
  but backup, the object server and the workflow source each filter
  locations their own way. Only one reader, the darkroom's original
  (`helios_node_core::shared::original`), can reach a copy on another
  node. Export, Compare's renders, cull, calibration, the warm-up and the
  workflow source silently treat a node-only photo as "no copy".
- **Four reason types say why there is no picture:** the pool's `Outcome`,
  the library's `Absence`, `remote_original::Step` and the fix in
  progress's `NoPicture`. They overlap, and two of the four paths drop the
  reason before it reaches the screen.
- **Four caches hold photo bytes,** each with its own owner, limit and
  eviction. Two of them share one folder by accident (section 5.1).
- **Node online and offline is not on the bus.** It lives only in a vault
  document. A card mounted or unmounted is on the bus already.
- **Recommendation: go, staged.** The bus carries asks and facts. Data
  stays on the drivers' channels, handed over as a **path or cache slot**,
  or as a **stream ticket** for the consumers that want no local copy. No
  shared memory: the measured decode cost does not pay for it. A node
  serves the **large thumbnail at the source** instead of shipping the
  original. The work is 12 PRs after the fix in progress (section 7), and
  a Clippy ban on the photo entry points keeps it from drifting back.

## 1. Inventory, measured on the code

Paths are relative to `crates/`.

### 1.1 The copy model and the pickers

- **Sightings** (`helios-vault/src/sightings.rs`, SQL table `sightings`):
  one row per file seen, unique on `(volume, rel_path)`. A **Location**
  (`helios-vault/src/lib.rs`, `Location`) is a sighting whose image is
  known, with a `Presence`: `Present`, `Offline` (its volume not at
  hand) or `Missing`.
- **A copy on another node** has the path `helios-node:<vault id>/…`
  (`helios_vault::REMOTE`, `is_remote`; `helios_core::place::Place`). Its
  presence follows the node's link (`shared::follow_link`), never a look
  at a disk.
- **`ReadOrder`** (`helios-vault/src/read_order.rs`) ranks the locations:
  0 the library folder, 1 a library volume, 2 elsewhere, 3 a card or
  ingest source, 4 another node. Its readers are:
  - `pick`: present only, no disk look, used for the library view;
  - `file`: present, the first whose file exists, **never a remote one**;
  - `place`: `file`, else the first present remote one;
  - `Vault::file_to_read` and `Vault::place_to_open` wrap these.
- **The other pickers** do not use `ReadOrder`:
  - `helios-library/src/backup.rs` `library_copy`: the library root, the
    temporary spool, a library or storage volume, never a card;
  - `helios-node-core/src/objects.rs` `held`, the object server: the
    first location that is present and on disk, in the vault's order, so
    it may serve a card's copy;
  - `helios-node/src/workflow/library_source.rs` `path`: the first
    present location, which may be a `helios-node:` path, so the read
    then fails at `std::fs::read`.

### 1.2 The table

"Cache owner" names the cache that the reader fills or reads. "Silent"
means the user sees nothing, or sees something that does not say why.

| # | Reader | Bytes | How it finds a copy | Fallbacks | Silent failure modes | Cache owner |
|---|---|---|---|---|---|---|
| 1 | Thumbnail pool, small (`helios-thumbs/src/pool.rs` `small`) | file → 256 px | `Job.path`, from the library's snapshot of `ReadOrder::pick` taken when the library was shown (`helios-gui/src/main.rs` `show_thumbnails`); a remote path is mapped by `helios_gui::thumbnails::source` to `.helios/thumbs/nodes/<id>.jpg` if the link watch fetched it | cache first; nothing → `Outcome::Unavailable` | `Unavailable` and `NoPreview` both become `send_no_preview`: the file-type placeholder ("JPG") whether the photo is unreadable or simply on an offline node. A card unplugged after the snapshot gives `Failed("cannot read")`, logged per photo, not "unplugged" | `ThumbCache` (`.helios/thumbs`) |
| 2 | Pool cache check (`pool.rs` `cached`) | **the whole original** (`std::fs::read`) | `Job.path` | keeps the entry when the read fails | a cache hit of an entry from an older reader reads the full picture to check its orientation; unbounded cost, no reason kept | `ThumbCache` |
| 3 | Pool, large (`pool.rs` `show_large`) | file → 1024 px | `Job.path` from `known` | cache first | `read(...).ok()??`: nothing is sent when there is no copy or the read fails; Compare waits forever (fixed by the work in 1.9) | `ThumbCache` |
| 4 | Pool, large fill (`pool.rs` `fill_large`) | file → 1024 px | `Job.path` | none | every error ignored (background) | `ThumbCache` |
| 5 | Frame read (`helios-gui/src/library.rs` `read_cached`) | cache entries | cache key only | the pool on a miss | none (cache only) | `ThumbCache` |
| 6 | Loupe and darkroom open (`helios-gui/src/main.rs` `App::open_from_library`) | original | `Vault::place_to_open`; local → `templates::open_file` → `helios_load::load`; remote → `remote_original::Fetch` through `NodeSource` (`library.original.fetch`) | see row 7 | a failed fetch is a notice; offline is drawn over the greyed thumbnail. The `plan: true` call that names the node drops its error (`.ok()?`) | originals cache, through row 7 |
| 7 | Original fetch on the node (`helios-node-core/src/shared.rs` `source`, `original`, `fetch_original`, `fetch_into`) | original over the object link | local `ReadOrder::file`, else the cache file, else **the first remote location** (`find(is_remote)`) and its node's stored `state` | none: an offline node is an error even when **another online node holds a copy**; the stored state, not a probe | the cache's limit comes from each call's `cache_max` (the GUI's setting; the CLI gets the 20 GB default) | `Originals` (`.helios/originals`, LRU by mtime) |
| 8 | Warm-up of the photos near (`main.rs` `say_around`) | original | `file_to_read`: local only | none | a node-only neighbour is not warmed, and no reason is given | render cache |
| 9 | Compare's head renders and version strips (`main.rs` `render_heads`, `render_versions`) | original | `Library::file`, which filters out remote paths | none | a node-only photo gets "no copy of image … is present", the same text as a deleted one | render cache, `ThumbCache` (versions) |
| 10 | Thumbnails between nodes, link watch (`shared.rs` `fetch_thumbs`) | published 256 px JPEG | the photo record's `thumb` hash, after the whole library exchange | none | `log::info` and skipped; on a NAS's first exchange the thumbnails come hours late | `.helios/thumbs/nodes/<photo>.jpg` (no owner, section 5.1) |
| 11 | Thumbnail publishing (`shared.rs` `render_thumbnails`) | file → 256 px | `ReadOrder::file` on local locations | none | `log::info` and `continue` | the node's `ThumbCache` |
| 12 | Export (`helios-library/src/export.rs` `plan`; `helios-export/src/batch.rs` `run`) | original | `ReadOrder::file` | none | a node-only photo cannot be exported ("no copy of the image is present", visible per item); `signals` uses `unwrap_or_default` | exporter's own engine |
| 13 | Copy verification, import (`helios-library/src/import.rs` `stage`, `hash_file`) | source and copy | the path given | none | the read-back may come from the page cache; `set_modified` ignored | none |
| 14 | Fixity on the map (`helios-library/src/map_job.rs` `Job::read`; `thumb_check.rs` `Check::check`) | file (full BLAKE3) | the sighting's path | stat, then partial, then full hash | a file gone since the listing returns `Ok(false)`; a failed stat is `Skipped`, presence not updated; errors are `log::warn` | none |
| 15 | Backup copy (`backup.rs` `library_copy`, `Run::image`, `copy_to_node`) | original | its own filter (section 1.1) | the next support | an item without a library copy fails in the job (visible) | none |
| 16 | Object server (`objects.rs` `held`, `get`) | original or thumbnail | first present file in vault order; `shared::thumb_file` for thumbnails | none | serves without a hash check; `let _ = write_line` swallows write errors | none |
| 17 | Object client (`helios-node-core/src/nodes.rs` `fetch_with`, `push`) | bytes | the object hash | resume offset (`objects.have`) | none: re-hashed, part file deleted on mismatch | the caller's |
| 18 | Import read (`helios-connect`: `Connector::access`, `Access::InPlace` / `Access::Fetch`; `local.rs`, `land.rs`; `helios-library/src/fetch.rs` `item`) | source bytes | the connector's item | `ConnectorError::Gone` | `auto_import.rs` errors are `eprintln!` only | `import.glance` (helios-cache) |
| 19 | Cull, capture signals (`helios-library/src/cull.rs`, `capture.rs`) | original | `ReadOrder::file`; capture tries each present location in order | capture: the next location, then the kept signals | cull counts a node-only photo as `missing` | none |
| 20 | Calibration, look defaults, workshops (`helios-node-core/src/calibrate.rs`, `calibrate/look/defaults.rs`, `workshops.rs`) | original | `file_to_read` | none | `calibrate.rs` around L871: `.ok().flatten()` → `null`; `workshops.rs` `PHOTO`: `file` null, no reason | none |
| 21 | Workflow library source (`helios-node/src/workflow/library_source.rs`) | original, or a raw's preview | the first present location | none | may pick a `helios-node:` path and fail in `std::fs::read` | none |
| 22 | AI (`helios-ai/src/service.rs` `read_image`) | a path given | the caller's | none | none of its own: it never picks a copy | none |
| 23 | Decoders (`helios-load/src/lib.rs` `load`, `preview_bytes`, `glance_at`…; `jpeg.rs` `shot_of`) | file | a path given | none | `shot_of` uses `.ok()?` | none |

### 1.3 What the table says

- **Node-only photos.** Of 23 readers, one (row 7) can fetch from another
  node. Rows 8, 9, 12, 19 and 20 fail on a node-only photo, each with its
  own wording or none.
- **Several copies elsewhere.** Row 7 takes the first remote location and
  stops at its node. With two NAS holding the photo and the first offline,
  the photo shows offline.
- **Stale knowledge.** Row 1 reads a snapshot of the library's paths. Row
  7 reads a stored node `state`. Neither hears the availability facts.
- **Silent and misreported failures:** rows 1, 3, 4, 10, 11, 14, 18 and
  20. The worst for the user is row 1: an offline photo and an unreadable
  file draw the same "JPG" placeholder.

### 1.9 The fix in progress (ships first, on the existing seam)

The owner's bug (Compare and the grid showing "JPG" for NAS photos) is
being fixed on branch `fix/node-photo-render`, before this layer:

- `helios-gui/src/remote_picture.rs` fetches a node-only photo's original
  for Compare through `library.original.fetch` (`AT_ONCE` = 2), and the
  grid's thumbnails through a new `library.thumbs.fetch` (batches of
  `THUMBS_AT_ONCE` = 32);
- `helios-gui/src/no_picture.rs` adds `NoPicture` (`Awaiting`, `Fetching`,
  `NotHere`, `Offline`, `FetchFailed`, `Unreadable`), each with a
  registry icon and a tooltip, logged when the reason changes;
- `helios-thumbs/src/pool.rs` `show_large` now sends
  `Outcome::Unavailable` and `Outcome::Failed` instead of nothing.

It is the seam this layer grows from. `NoPicture` is close to the
reason type of section 6, and `library.thumbs.fetch` is the first
"rendition served at the source".

## 2. The bus contract

Points follow `bus-contract` (kinds `request`, `event`, `alter`,
`collect`) and the `helios.` prefix of the crate group (the bus-contract
README, "Naming points"; [federated-bus.md](federated-bus.md)). The
`helios.photo.*` subject already exists (`helios-node-core/src/warm.rs`:
`shown`, `near`, `hidden`), so the layer declares its points in the same
crate.

### 2.1 Asks (requests)

| Point | Kind | Input | Value |
|---|---|---|---|
| `helios.photo.rendition.get` | request | `{ photos: [id], rendition, purpose, asker }` | per photo, an `Answer` (below) |
| `helios.photo.rendition.cancel` | request | `{ ticket }` | done or unknown |
| `helios.photo.visible` | request | `{ view, ids: [id], ahead: [id], direction }` | the fetches dropped |

- **`rendition`**: `thumb.256`, `thumb.1024`, `preview` (the largest
  embedded preview), `original`, `stream` (the original's bytes, no
  local copy kept).
- **`purpose`** is the priority class: `show` (on screen now), `near`
  (likely next), `fill` (background). It maps the pool's three queues
  (`show_large`, `small`, `large`).
- **Batched**: one ask carries many photos. A grid of 10,000 photos never
  makes 10,000 asks.
- **The `Answer`** is known at once, without waiting on I/O:
  - `ready(handle)`;
  - `coming(ticket)`;
  - `unavailable(reason)`.

  Requests are synchronous listener chains, so the listener answers from
  the cache and the availability facts only. Any fetch becomes `coming`.

### 2.2 Facts (events)

| Point | When | Payload |
|---|---|---|
| `helios.photo.rendition.ready` | a `coming` ticket ends with its bytes | `{ ticket, photo, rendition, handle }` |
| `helios.photo.rendition.coming` | progress, coalesced (at most a few a second) | `{ ticket, photo, rendition, from: driver or node name, done, total }` |
| `helios.photo.rendition.unavailable` | a ticket ends without bytes, or a ready photo becomes unavailable | `{ ticket?, photo, rendition, reason }` |

- **Cache hits make no fact.** They are answered in the ask's value: an
  engine-rate fact never goes on the bus (federated-bus.md, "Only on the
  local bus").
- **Fetches are jobs too.** A fetch of an original is also a node job
  (`remote-original-<photo>`, as today), so Activity shows it with no
  new code.

### 2.3 Drivers registering

- **`helios.photo.drivers`, a collect point.** Each driver adds its
  offers for the photos asked (section 4). The layer ranks what was
  collected and hard-codes no driver.
- **A new driver is a new listener:** a plugin connector, or a node
  joining.
- **Collect points never cross processes** (federated-bus.md). That is
  right here: drivers live in the process that holds the vault, the node.

### 2.4 Availability facts

| Fact | Exists? | Source |
|---|---|---|
| `helios.volume.mounted`, `helios.volume.unmounted` | yes | `helios-node-core/src/volumes.rs` |
| `helios.node.peer.online`, `helios.node.peer.offline` (`{ node, name, reason, since }`) | **no**: only the known node's `state` in the vault (`nodes::link_up`, `link_down`, `ping`) | to add in `nodes.rs`, beside `helios.node.thumbs.arrived` |
| `helios.connect.account.signed_in`, `…signed_out` | no | to add in `helios-connect` when a connector driver lands |
| `helios.node.thumbs.arrived` | yes | becomes a `rendition.ready` per photo, then retired |

`helios.node.link` (`helios-gui/src/relay.rs`) is the desktop's link to
its own node. It is not a node-to-node fact and keeps its meaning.

### 2.5 Where the layer runs

- **In the node process** (helios-node-core), which holds the vault, the
  object link, the jobs and the volumes watch. The desktop asks through
  the crossing it already uses for its node (`library.original.fetch` is
  that today), and hears the facts relayed.
- **A desktop without a node** (a file opened from the command line) uses
  the same service in-process with the local drivers only.
- **The CLI and agents** get the same ask: `helios photo get <id>
  --rendition thumb.1024 [--out file|-]`.

## 3. The data plane: image bytes off the bus

### 3.1 Measured (2026-12-03, on the owner's desktop)

Measured on the desktop's own library thumbnail cache (450 entries of each
size, files only read), decoded with Pillow (libjpeg-turbo), page cache
warm:

| What | p50 | p95 | max |
|---|---|---|---|
| 256 px entry on disk | 10.9 KB | 16.5 KB | 22.5 KB |
| 1024 px entry on disk | 131 KB | 234 KB | 343 KB |
| Thumbnail fetched from a node (`nodes/`, 1,841 files) | 12.2 KB | 18.9 KB | |
| Decode of a 256 px entry (130 KB of pixels) | 0.98 ms | 6.9 ms | 48 ms |
| Decode of a 1024 px entry (2.1 MB of pixels) | 10.0 ms | 24.5 ms | 52 ms |

From earlier runs ([performance.md](../performance.md), "The thumbnail
work"):

- a cache hit takes about 0.8 ms (the `times` test);
- the fast first read takes about 19 ms (cache miss, file in the page
  cache);
- the old full preview read took 360 ms on average.

Not measured, because it needs the NAS and a network run (a box job
against a real node). These are estimates for the decision:

- **A thumbnail over the link** is one request round trip plus 12 KB. The
  fix in progress batches 32 per request.
- **An original** is a raw of about 20–50 MB. On a gigabit LAN that is
  about 0.2–0.5 s. On a 20 Mbit/s uplink it is 8–20 s.
- **A large thumbnail served at the source** is 131 KB, about 200× fewer
  bytes than the original. It is the right first paint for Compare and
  the loupe of a node-only photo.

### 3.2 The handles compared

| Handle | Copies | Latency | Complexity | Crosses a process? | Fits |
|---|---|---|---|---|---|
| **A. Local path** (the copy itself, a cache file) | 0 for a local copy; 1 disk write for a fetched one | an `open` | low; needs a pin against eviction (5.3) | yes on one machine (today's `library.original.fetch` answers a path) | originals, renders, export, decoders that take a path |
| **B. Cache slot** (helios-cache key + tier) | as A on disk; 0 in RAM in-process | a lookup | low: the service exists (`helios-cache`) | the disk tier only | thumbnails, large thumbnails, fetched originals |
| **C. Shared memory for decoded pixels** (memfd/mmap) | 0 after the decode | saves the decode: 1 ms (256 px), 10 ms (1024 px) at p50 | high: unsafe mapping, lifetimes across processes, three platforms | yes, the only reason to have it | nothing today: the pool decodes in the desktop process, which already passes `Rgb8` in memory |
| **D. Stream ticket** on the driver's channel (`objects.get`, a connector's transport) | 1: network to the consumer, no cache write | first byte | medium: back-pressure, cancel, resume (the object channel resumes already), the ticket's expiry and grant | the ticket does; the bytes go on their own channel | CLI to stdout, export straight to a destination, a one-off read the cache should not keep |

**Recommendation: A and B as the rule, D for the consumers that want no
local copy, no C.**

- Shared memory would save at best 10 ms on a large thumbnail, against a
  fetch measured in hundreds of milliseconds to seconds.
- The thumbnails are decoded in the process that draws them.

## 4. The driver trait and ranking

### 4.1 The trait (sketch)

```rust
/// One way to reach a photo's bytes: local disk, a removable volume,
/// another node, a connector. The cache is the first driver.
pub trait Driver: Send + Sync {
    fn id(&self) -> &str; // "local", "volume", "node", "connector:google-photos"
    /// What this driver can serve for these copies, without I/O beyond a stat.
    fn offers(&self, photo: &ImageId, copies: &[Location]) -> Vec<Offer>;
    /// Serves one offer; `progress` and `cancel` from the layer's job.
    fn serve(&self, offer: &Offer, want: Rendition, job: &JobCtl) -> Result<Handle, Reason>;
    /// How many `serve` calls may run at once, per target (a disk, a node).
    fn limits(&self) -> Limits;
}

pub struct Offer {
    pub copy: Location,
    pub renditions: Renditions, // served at the source, without the original
    pub cost: Cost,             // tier, first-byte estimate, bytes to move
    pub available: Availability, // from the facts of 2.4
}
```

The contract suite (one per driver) checks:

- a copy that is not available is never served;
- a cancel stops the transfer and leaves no part file;
- the bytes match the photo's id, which is their BLAKE3;
- `serve` never blocks the asking thread.

### 4.2 Renditions served at the source

| Driver | `thumb.256` | `thumb.1024` | `preview` | `original` / `stream` |
|---|---|---|---|---|
| Cache | entry | entry | — | fetched original |
| Local file, library volume | `helios_thumbs::read` | same | `helios_load::preview_bytes` | path |
| Removable volume (card) | as local, if mounted | same | same | path, if mounted |
| Node link | **yes**: the published thumbnail (`THUMBS` document, `library.thumbs.fetch` in 1.9) | **yes**: rendered by the holder when asked (`objects.rendition`), into its thumbnail cache; never ahead of an ask | not yet | `objects.get` |
| Connector (Google Photos) | the provider's sized URL (`=w256`) | `=w1024` | — | download |

### 4.3 Cost and ranking

- **The order:** available first; then a rendition served at the source
  before one derived from the original; then the tier (cache, local
  disk, mounted card, LAN node, remote node, connector); then
  `ReadOrder::rank` as the tie-break.
- **`ReadOrder` stays** and becomes the local drivers' ranking.
- **Offline is skipped** from the facts, not discovered by a timeout.
- **A failure moves on.** A failure on the way (a link cut mid-fetch,
  which `fetch_into` already detects and turns into `link_down`) marks
  the copy down and retries the next offer once. Today row 7 gives up.

### 4.4 Parallelism

| Target | Limit | Why |
|---|---|---|
| Local disk | `helios_thumbs::workers()` (2–4) | the pool's current setting |
| A card | 1–2 | USB card readers seek badly |
| A node | 2 originals, 1–2 thumbnail batches of 32 in flight | the fix in progress's `AT_ONCE` and `THUMBS_AT_ONCE`; the object socket carries one transfer per connection |
| A connector | the provider's quota | rate limits |

- **Same bytes, one fetch.** Concurrent asks for the same photo and
  rendition merge through `helios_cache::Flight`.
- **On-screen work first.** `show` pre-empts `near` and `fill` in the
  queue; a transfer already running is not cut.
- **One scheduler** (`photo_access::scheduler`) orders the fetches
  waiting for a driver's slot, for every consumer and driver (cache, local
  disk, card, node link). Classes: the photos a view shows now, in its
  order; the next screen in the scroll direction; the rest of a view;
  background work (`fill`). A `show` ask that names no view (Compare, the
  loupe) comes first of all.
- **Views declare what they show** with `helios.photo.visible` (the
  desktop's `photo.visible`), debounced by the view (the grid: at most
  every 100 ms, the last one always sent). This is a declaration of
  interest, not logic in the panel. Each declaration re-ranks the queue
  and drops the fetches a view asked (`view` in the ask) whose photo is
  in no view's sight any more, before they start: the asker hears
  `Reason::Queued` and asks again later (the thumbnail pool requeues it
  at its tail). A running fetch finishes and its result is cached. What
  waits and what runs is `Service::pending`.

## 5. The cache

### 5.1 Today

| Cache | Folder | Limit (setting) | Eviction | In the cache service? |
|---|---|---|---|---|
| `ThumbCache` 256 and 1024 px | `.helios/thumbs/<shard>/` | 2 GiB (`system.cache.thumbnails`) | LRU by mtime | yes (`thumb.256`, `thumb.1024`) |
| Thumbnails from other nodes | `.helios/thumbs/nodes/<photo>.jpg` | none of its own | **`ThumbCache`'s, by accident** | no |
| Fetched originals (`Originals`) | `.helios/originals` | 20 GB (`library.remote.cache_max`, sent per call by the desktop) | LRU by mtime, only the file just fetched spared | no |
| Import glances | `$XDG_CACHE_HOME/helios/import.glance` | 256 MiB | helios-cache | yes |

**The accident:** `ThumbCache::list` (`helios-thumbs/src/cache.rs`)
treats every sub-folder of `.helios/thumbs` as a shard, `nodes/`
included. So the desktop's thumbnail cache:

- **counts** the node's fetched thumbnails in its 2 GiB;
- **evicts** them as its own;
- **deletes any file not ending in `.jpg`** there, as "an interrupted
  write".

That includes the `.part` file the node process is writing during a
fetch (`fetch_thumbs`, `fetch_thumbnails`). It is a race between two
processes over one folder, and nothing reports it.

**Since PR 5** the three folders live in `.cache/helios/` beside the
catalogue (`thumbs/`, `thumbs/nodes/`, `originals/`), moved there once
at the first start, and one owner per library and process
(`photo_access::cache::Caches`) hands out their places, keeps the
originals' quota and evicts them, sparing pinned files and `.part` files.

### 5.2 Proposed

- **One owner:** the layer, through `helios-cache`. Every byte it
  fetches or derives is a kind of that service.
- **Kinds:**
  - `thumb.256` and `thumb.1024` as today;
  - the node thumbnails become plain `thumb.256` entries under the
    photo's content key, so the `nodes/` folder goes away;
  - a new `photo.original` kind on the disk tier, content identity (the
    photo's id is its file's BLAKE3).
- **Two quotas, both machine settings on the Caches page:** thumbnails
  (`system.cache.thumbnails`, MiB) and originals (`system.cache.originals`,
  GB, which replaces `library.remote.cache_max`). Their sizes differ by
  three orders of magnitude: one shared quota would let one fetched NAS
  folder evict every thumbnail.
- **Shared between the pool and fetched originals:** when an original
  arrives, the layer derives its `thumb.256` and `thumb.1024` from it, as
  the fix in progress does by hand.

### 5.3 Eviction and pins

- **A handle pins its entry** (`helios_cache::Pin`) until it is dropped.
  Today `Originals::evict` spares only the file it just fetched. The file
  the darkroom has open can be evicted by the next fetch. On Linux the
  open descriptor survives, but a reopen fails, and on Windows the
  delete fails.
- **Eviction** follows the service's one policy: LRU, down to 90 %.

## 6. Errors and visible state

### 6.1 One taxonomy

It replaces `Outcome::{NoPreview, Unavailable, Failed}`, `Absence`,
`remote_original::Step::{Offline, Failed}` and `NoPicture`:

| Reason | Kind | Icon (registry) | Tooltip (English source; French in the same PR) |
|---|---|---|---|
| `coming { from, done, total }` | state | `phosphor:cloud-arrow-down` | "Fetching from cloudy… 42%" (`gui-remote-fetching-percent`, exists) |
| `awaiting { node }` | state | `phosphor:cloud` | "On cloudy: its thumbnail comes from there" (in 1.9) |
| `node_offline { node, since }` | unavailable | `phosphor:cloud-slash` | "On cloudy, offline since 17:42" (exists) |
| `volume_unplugged { volume }` | unavailable | `phosphor:plugs` | "On Ann's disk, unplugged" (exists) |
| `account_signed_out { connector }` | unavailable | to pick from the registry | "Google Photos: signed out" |
| `no_copy` | unavailable | to pick | "No copy of this photo is known" |
| `fetch_failed { driver, detail }` | failure | `phosphor:cloud-warning` | "Could not fetch it from cloudy: …" |
| `unreadable { detail }` | failure | `phosphor:image-broken` | "Its file cannot be read: …" |
| `no_preview` | terminal | the file-type placeholder | "This file holds no picture to show" |

Each display draws one of three things: the picture, a progress bar, or
the reason's symbol with its tooltip and accessible name (the global
"symbols over text" rule). Nothing is left as a bare placeholder.

Done in PR 12: `photo_access::Reason` is the one type. The pool's
`Outcome` carries it (`Outcome::Missing`; the pool says its own two,
no preview and unreadable, through `helios_thumbs::Why`), a fetch polled
is `Result<PathBuf, Reason>` (`coming` while it comes), and the grid, its
badges, the virtual folders, the node rows, Compare and the viewport say
it with `no_picture::words`. A name a display does not know is left
empty and said plainly ("On another node: …", "On a disk that is not
plugged in", "Could not fetch it: …"); a node offline says since when
where the display knows it.

### 6.2 Logging once

- **States are not logged:** `coming` and `awaiting` concern thousands of
  photos on a NAS.
- **Failures are logged once per photo and reason**, when the reason
  changes (as `NoPicture` does).
- **An availability reason is logged once per target:** "cloudy offline:
  1,841 photos unavailable", not once per photo.

## 7. Migration

### 7.1 The PRs, in order

Sizes are rough line counts, tests included. Each PR changes no behaviour
except the gap it names.

| # | PR | Size | Fixes |
|---|---|---|---|
| 0 | The fix in progress (1.9), on the existing seam | in review | the owner's bug |
| 1 | Types and points: `Rendition`, `Handle`, `Reason`, `Offer`, `Driver`, the driver contract suite, the points of section 2 declared | ~600 | — |
| 2 | The service in the node, the cache driver and the local and volume drivers (wrapping `ReadOrder`); `helios photo get` | ~900 | — |
| 3 | `helios.node.peer.online` and `…offline` facts | ~250 | node state on the bus |
| 4 | The node-link driver, moved out of `shared::source` / `fetch_into` / `fetch_thumbnails`; tries every remote copy; `OriginalSource` becomes the desktop's client of the ask | ~700 | row 7 stops at the first node |
| 5 | Cache: `photo.original` kind, the `nodes/` folder folded into `thumb.*`, `system.cache.originals`, pins | ~500 | the `nodes/` race (5.1), eviction under a reader |
| 6 | Holder-side `thumb.1024` (rendition served at the source) | ~300 | 200× fewer bytes for a first paint |
| 7 | Consumer: the thumbnail pool (`Job` carries the id, not a path; a miss asks the layer) and the grid's reasons | ~450 | rows 1–4 |
| 8 | Consumer: loupe, darkroom, warm-up | ~400 | rows 6, 8 |
| 9 | Consumer: Compare's head renders and version strips | ~300 | row 9 |
| 10 | Consumer: export (`stream` handle to the destination, or `original`) | ~250 | row 12 |
| 11 | Consumers: cull, capture, calibration, workshops, workflow source | ~400 | rows 19–21 |
| 12 | The ban on direct reads (7.3), and the reason types of 6.1 replace the four old ones | ~300 | drift back |

**Not migrated, on purpose:**

- **Import** (row 18) keeps `helios-connect`'s `Access`: it reads sources
  before a photo exists. A connector becomes a driver only to reach an
  already imported photo's cloud copy.
- **Fixity and backup** (rows 13–17) keep reading the copy they check or
  copy. That is their purpose, not a choice of copy. A future "verify
  at the holder" is a driver operation that runs on the node holding the
  copy, so its bytes do not have to move.

### 7.2 Risks

- **Grid speed.** Each cell must not become a round trip. Cache hits stay
  in-process: `read_cached` reads the cache, which the layer owns. Misses
  are batched, one ask per frame.
- **The desktop–node boundary.** An ask that used to be a function call
  becomes a local socket call: sub-millisecond, but per batch, never per
  photo.
- **Two caches merging.** PR 5 moves existing files. A migration step
  renames `nodes/<photo>.jpg` into the shard layout, and a test covers an
  interrupted move.
- **Scope against "stabilise first".** The plan spans 12 PRs. They can
  run in sequence while other work continues, because each one is useful
  alone: PR 3 and PR 5 fix real bugs without any consumer moving.
- **Behaviour drift.** Each consumer PR keeps the existing tests and adds
  a headless test with a node-only photo and with an unmounted card.

### 7.3 Forbidding direct reads

- **`std::fs::read` is too general to ban:** settings, catalogues and
  templates read files too.
- **Ban the photo entry points instead,** in the workspace `clippy.toml`
  `disallowed-methods`, which already holds one ban:
  - `helios_load::load` and `helios_load::preview_bytes`;
  - `helios_thumbs::read::read`;
  - `helios_vault::Vault::file_to_read` (`Vault::place_to_open` is gone);
  - `helios_vault::ReadOrder::file` and `pick` (`place` is gone).
- **Drivers carry the exception.** A driver module carries
  `#[expect(clippy::disallowed_methods, reason = "photo access: a driver…")]`,
  the narrow exception the zero-warning rule allows. The other kinds of
  exception (a file the layer handed over, decoded; the paths kept out in
  7.1; a file named, not read; a test's or tool's own files) start the
  same way, and a test of the layer counts them file by file.
- **Clippy cannot see a by-hand location filter**, such as
  `vault.locations(…)` followed by `.is_file()`. A grep test in
  `cargo xtask check` catches `locations(` outside the drivers and the
  vault; the files that list a photo's copies for another purpose (a
  trash, a backup, the storage view) are allowed one by one, with their
  reason, in `xtask/allow/photo-locations.toml`.

## 8. Options and recommendation

| Option | What | Recommended |
|---|---|---|
| **A** | Go: the full layer, its asks and facts on the bus, drivers ranked by offers, the PRs of 7.1 | **yes** |
| B | Go, lighter: one in-process Rust service called directly; only the availability and `unavailable` facts on the bus | no: against "not on the bus = does not exist", and the CLI and agents would need their own path |
| C | No-go for now: keep the per-consumer seams; only the reason types, the peer facts, the `nodes/` fix and the ban | no: the node-only gaps (rows 8, 9, 12, 19–21) stay, one ticket each |
| **D** | Data plane: path and cache-slot handles, stream tickets for CLI and export | **yes** |
| E | Data plane: add shared memory for decoded pixels | no: 1–10 ms saved, at the cost of platform code |
| **F** | A node serves the 1024 px thumbnail at the source (PR 6) | **yes** |
| G | One quota for thumbnails and originals together | no: two quotas (5.2) |

**Go or no-go: go,** with A, D and F, after the fix in progress merges.
Whatever the choice, PRs 3 and 5 are worth doing first: they fix the
missing node facts and the shared-folder race.
