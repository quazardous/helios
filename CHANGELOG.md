# Changelog

All notable changes to this project will be documented in this file.

> This is a curated, human-readable record -- **not a commit log**. Each
> entry says *what changed and why it matters to a user*, in plain
> language, not *how* it was implemented. Skip internal refactors.
>
> **House style** for editors:
> - One short bullet per change. Multi-paragraph entries are only for
>   the major changes a user really needs to read in full.
> - No internal tracker IDs (`#NNN`, `PROJ-123`) unless that tracker
>   has a public link -- they're noise otherwise. Mention the change,
>   not the ticket.
> - **Version bump = SemVer**: any `### Added` entry is at least
>   MINOR; `### Fixed` alone is PATCH; breaking change is MAJOR
>   (MINOR before 1.0).
>
> **This file is generated at release** from the fragments in
> `changelog.d/`, written with each change (see CONTRIBUTING.md). Do not
> edit it by hand between releases; `cargo xtask changelog` previews the
> next section.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.99.3] - 2026-12-05

### Fixed

- The viewer and Compare keep their sharp picture. With Compare in two places (two windows, or a second Compare), or Compare and the viewer showing different photos, each freed the large picture the other drew, then asked for it again, so the picture switched between sharp and blurred in a loop and the log filled with "Missing texture" warnings.

## [0.99.2] - 2026-12-05

### Fixed

- A click on a thumbnail selects it even when the pointer moves a few pixels, instead of starting a drag nothing takes. A rotation, mark or deletion from a key or a menu acts on the photos of the place you last worked in (the Library's selection after a click there), never on the photo Compare shows. Each such write names its photos in the log, and the photo-access layer refuses an answer for a photo it was not asked for.

## [0.99.1] - 2026-12-04

### Fixed

- Photos held on another node show their thumbnails again after that node moves to this version. Moving its caches into `.cache/helios` left the thumbnails it had published still recorded at their old place, so it answered that it knew no copy of them, and the Library showed a placeholder with a warning badge instead.

## [0.99.0] - 2026-12-04

### Added

- A drag in the Library now carries a ghost under the pointer: photos show the first thumbnail, a stack and their count; a keyword or a virtual folder shows its icon and name. The target under it answers with a symbol (add, move, tag, link, or refused), and the outline shows; the action's words, or why not, follow in a tooltip.
- The darktable library and Lightroom catalogue importers bring keyword synonyms along: darktable's tag synonyms and Lightroom's keyword synonyms are added to the synonyms the keyword has in Helios, none removed and none twice, so importing again adds nothing. Undoing the import takes them back.
- Keywords have synonyms: "Synonyms…" in a keyword's menu in the Keywords section (or `library.keyword.synonyms`) gives it other names, and its photos are found under them too (`tag:hound`, `keyword:hound`, or the word alone, finds the photos tagged Animals|Dog once "hound" is one of its synonyms). Synonyms follow a renamed or merged keyword, and Undo takes them back. Writing them to XMP sidecars comes with the metadata write-back.
- Photos have a position, read from the file at import and editable as a group in the Metadata section's Location row. Search with `gps:yes` or `gps:no`; a position is private data.
- A known node's addresses are now hints: it keeps a short list of the addresses it was reached at, the last that answered first. When another node links to this one from a new address, recognised by its pinned key, that address is added to the list; a ping tries the list in order and says which address answered. A node whose IP changed on the home network is found again without pairing it anew. A node recorded with one address gets it as its list at its next ping.
- A node with a TLS port announces itself on the LAN (mDNS `_helios._tcp`, carrying only its id and key fingerprint), and a node hearing a known node's announce, matched by its pinned key, adds its address to that node's addresses, so a node whose IP changed is found again in seconds. Unknown nodes are ignored and pairing is unchanged. `[lan] discovery = false` in the config, or `HELIOS_LAN_DISCOVERY=off`, turns it off.
- The node says on its bus when a node it is paired with comes online or goes offline (`helios.node.peer.online`, `helios.node.peer.offline`, with the node's name and why), so the desktop can follow the other nodes without reading the library's records.
- A node can be made power-aware (`[power] aware = true`, off by default): while no desktop is connected, it defers its daily full volume pass, its library publish and its scheduled folder scan, and runs them in one batch when a desktop connects or in a nightly window (`[power] window`), so a NAS can power off. Backups, requests, folder changes and volume events still run at once.
- Settings › Nodes shows what each node is: symbols for its kind (headless or desktop), its Helios version (warned when it differs), its health, and a space gauge of its safe folders, with the detail in tooltips. Each node answers a status record in `nodes.hello`, shown by `nodes.list` and published as `helios.nodes.status`; an older node shows as unknown. "Nothing here yet." no longer shows above a list of nodes.
- Settings › Storage › Nodes: each node has a Details button that opens a sheet with its whole status record in words: its state, kind, version, system, health, each safe folder with its space, when it was last seen, how fast it answers, and every line of the record.
- The Library in the main window and the Library window are now two named panel networks, Library 1 and Library 2, each with its own colour. While both are open, each Library panel shows its network's colour in its top corner, its name in the tooltip. Agents read the live networks on the bus.
- `helios photo get ID --rendition thumb.256|thumb.1024|original [--out FILE|-]` reads a photo's rendition from its node, through a stream ticket. The node's new photo-access layer answers each photo of a batched ask at once (ready, coming, or unavailable and why) from the best copy its drivers offer: the cache, then a local disk, then a mounted card, an unplugged card skipped for another copy.
- Opening a photo held only on another node now draws its 1024 px thumbnail first, rendered by the node that holds the original and sent on its own (a few hundred kilobytes instead of the whole original), while the original comes. The node renders it only when asked, never ahead, so a node at rest stays idle.

### Changed

- A renamed or merged keyword keeps its identity: the smart albums' rules, the metadata templates and the pinned and recent filters that named it name its new path in the same step, so they still find the same photos, and Undo takes them all back.
- A keyword renamed or merged is renamed in the saved import sources too: a source that adds it to every photo it imports adds the new path, in the same step (Undo sets it back), and Activity says how many sources followed. The Rename dialog says what else the rename updates, for example "Also updates templates: 2, smart albums: 1".
- An idle node no longer rescans every photo location every five minutes, which kept a NAS's disks too busy to power off: the full pass now runs at start and once a day, a volume plugged in or out rescans that volume only, and a watched photo folder is rescanned a few seconds after its files change (hourly when it cannot be watched). Each scan logs its scope and count.
- A Library view's link is a drop-down in its bar: its own selection, the main view, another view, or the display you last worked in; when the view it followed closes, it follows the focus and says so. Explore and the Photo details open by default wherever the Filters are, and the Filters only filter. Agents read each display's photo in view and each panel's link on the bus.
- The culling and capture backfills read each photo from the file the photo-access layer has at hand (the library's copy, a card's while it is plugged in, an original fetched earlier) instead of picking a copy themselves. A background run fetches nothing from another node. The run's log now says once why photos were passed over, with their count ("On Ann's card, unplugged: 3 photos", "On cloudy, not fetched for a background run: 1841 photos").
- A library's caches (thumbnails, and the thumbnails and originals fetched from other nodes) now live in `.cache/helios/` beside the catalogue, a folder that holds nothing else and can be deleted while Helios is stopped; the first start moves them from `.helios/` once, safely if cut halfway. The originals' size limit is kept by one owner that never evicts a file still being written or one just handed out to be opened.
- Compare's renders of raws and the versions strips ask the photo-access layer for the photo's original, wherever its copy is (a disk, a card, the cache, another node). A raw held only on another node shows its 1024 px thumbnail with "Fetching from …" over it, then its render once the original is here, two originals fetched at a time; one that cannot come (a card unplugged, its node offline) says why over its pane instead of "no copy of image … is present".
- An export asks the photo-access layer for each photo's original, wherever its copy is (a disk, a card, the cache, another node), instead of opening a file it picked itself. A photo held only on another node is now exported: its original is fetched, two at a time, and cancelling the export cancels the fetch under way. A photo that cannot be read now fails alone with the layer's reason ("On Ann's card, unplugged", "On cloudy, offline"), the other photos exported.
- A photo held on several nodes opens from any of them: when the first node holding its original is offline, or its link is cut during the fetch, the original comes from the next node that holds it, instead of failing. The photo-access layer now reaches other nodes, serving a photo's small thumbnail from the node that published it, and the desktop opens a photo from another node through it. During a node's first library exchange, its photos' thumbnails arrive between the exchange's rounds, so the Library fills while the exchange runs instead of only after it ends.
- Opening a photo full size and warming the photos near it ask the photo-access layer for the original, wherever its copy is (a disk, a card, the cache, another node). A photo that cannot open says why over its greyed thumbnail (card unplugged, node offline) instead of an error message. A neighbour held only on another node has its original fetched ahead.
- The Library's thumbnails come through the photo-access layer: on a cache miss the grid asks the node for each photo's thumbnail wherever its copy is (a disk here, a card, another node), by batches, instead of reading a path noted when the Library was shown. A photo with no thumbnail now says why on its cell, with the layer's symbol and words: its node offline, its card unplugged, its file unreadable, rather than the file type's placeholder alone. A photo held only on another node gets its thumbnail as soon as its cell asks, not after the next exchange with that node.
- "Add a node…" opens as a small wizard: a sheet over the window it was asked from, which blocks that window only while the other windows keep working. Its two steps (the enrolment file, then the node) end with Add, without a summary step.

### Fixed

- An import's `apply` argument names a metadata template only: values sent with it as if the template were already copied in are ignored, and the import copies the template in itself. The import history keeps the values the import gave beside its choices, and an import keeps them to its end even when the template is edited meanwhile.
- Edits made in the Library's Metadata section (title, creator, rating, flag, labels, keywords) reach the photos again: the section named no photo, and every edit was refused.
- Photos held only on another node (a NAS) now show their pictures: the grid fetches the thumbnails of the cells in view from the node at once, and Compare fetches the original, as the darkroom does. When a picture cannot come, the cell or the pane says why with a symbol and its reason in the tooltip (fetching, node offline, fetch failed, file unreadable), logged once.
- A node no longer reads its whole catalogue every 30 seconds while nothing changes, nor rewrites its disks' records at every volume scan; on a NAS this kept the disks busy, so it never powered off when idle. The link watch now publishes only after the library was written to, logs each such round with its counts and duration, and shows it in the node's running jobs.
- A node reached by the link watch is said online as soon as its ping answers, before the library exchange it opens, so the Library no longer receives a node's photos before hearing that the node is online.
- The desktop's thumbnail cache no longer treats the node's folder of fetched thumbnails (`nodes/`, beside its own) as its own. It counted those thumbnails against its size limit, evicted them, and deleted the partial file of a fetch in flight, so thumbnails fetched from other nodes could vanish or arrive truncated without a word. The cache now lists only its own folders, and a file it fails to remove, or a fetched thumbnail the node fails to keep, is logged.
- The image viewport's render threads end with their viewport: dropping it now waits for the render in flight instead of leaving the thread running. A render still compiling a GPU shader when the process exited could crash the process at exit (seen as a calibration test killed by SIGSEGV after it passed).

## [0.98.0] - 2026-12-03

### Added

- The Library's Compare panes work like a file commander: F5 copies the selected photos to the other pane's album, quick collection or virtual folder, F6 moves them there, and Tab switches panes; Ctrl+Z takes a copy or a move back, and files never move on disk. With the darktable classic keymap package F5 stays the purple label, as in darktable, and the copy and the move are F7 and F8. A click on the empty space of a grid now selects no photo.
- An import can give every photo a metadata template: Apply During Import has a "Metadata template" chooser listing the library's templates. When the import starts, the template's description, creator and copyright (each set where the photo has none) and its keywords are copied into what the import gives, so the import history records the values given. A saved import profile keeps the template by name and follows its later edits; a template that no longer exists stops the import before any file is read, with the reason.
- The Library's selection and marks commands are now in the menus: Edit and the photo grid's right-click menu offer Select None, Invert Selection, Select Similar (taken the same day, in the same stack), Copy Marks, Paste Marks and Paste Marks, Replacing, with their keyboard shortcuts shown.
- The Library can show a photo's versions as cells of their own: "Show Versions as Cells", beside "View as", gives each version a cell drawn from its own edit, with its number. Marks stay the photo's, and opening a version's cell makes it the current one before it opens. Each pane keeps its choice, also set with `library.view.set`'s `versions`.

### Changed

- Explore's Physical and Folders trees are real folder trees, as Visual Studio Code's explorer draws them: paths sharing a beginning share their rows, a chain of folders that each hold one folder and no photo of their own is one row (`red_leader / nas / photo`), each row counts its photos once and shows its full path on hover. A NAS folder written with and without its leading `/` is one folder.
- The Library's versions strip shows each version of a photo as its own edit renders it, not the photo's thumbnail for all of them; the renders are kept in the thumbnail cache. The strip also lists a new copy at once, where it waited for the photo to be read again.

### Fixed

- A photo turned in the Library now opens turned in the darkroom, follows a turn (or its undo) while it is open, and comes out of an export turned, as the Library shows it. The edit is not changed: an orientation set in the edit still wins.
- The desktop now exchanges with its paired nodes every 30 s, as `helios-node` does, instead of only once at pairing. A NAS's new photos come in, their thumbnails are fetched and shown in the Library without a restart, and the duplicate folder left by photos published before the NAS's volume scan goes. A busy machine skips exchanges for at most 5 minutes in a row, on the desktop and the NAS alike. The quit stops the exchanges within its deadlines.
- A photo held only on another node (a NAS) opens from the Library again: its original is fetched from the node, where the desktop said "no copy of image … is present".

## [0.97.0] - 2026-12-03

### Changed

- Failures from the system (a file not found, no permission, a full or read-only disk, a computer out of reach, a refused connection, a sign-in refused) are now told in your language with what to do about them, instead of the system's English inside the sentence: adding a node in Storage › Nodes, an import that fails, an export that cannot write, and the desktop notification of a failed backup, import or export. The technical text stays available for bug reports.
- A job that fails (a backup, a health check, an export, a batch), here or on a node the desktop follows now leaves a notice in the bell, never a toast: it says which job failed and why, names its node, and offers "Show in Activity"; the job's detail in Activity shows that notice back with "Open in Notices". A crash at the last start is offered as a notice in the bell instead of a toast that stayed. A GPU lost and not recovered still shows a toast. Questions from background work wait in the Decisions panel, with their answers.

### Fixed

- Upgrading helios-node from an .rpm package (Fedora, Rocky Linux) no longer leaves /etc/helios and its node.toml to the root group, which stopped the node from reading its config: the upgrade gives them back to the service's group, helios or the one helios-node-setup chose. Debian and Ubuntu upgrades were not affected.

## [0.96.0] - 2026-12-03

### Added

- Library conflicts become decisions: when two nodes changed the same thing apart (a photo's rating on the PC and on the NAS, an album, a stack's top), `nodes.conflicts` lists each with the two values, the node and time of each, and the winner the rule chose by default. `nodes.conflicts.resolve` keeps the winner or writes the other value again, which then replicates to every node; `nodes.conflicts.accept` keeps the winner for a whole group at once, such as every rating conflict.
- The Decisions panel shows the library's conflicts and the decisions waiting on linked nodes. A conflict is a card such as "Rating: 5 on PC, 2 on NAS": keep the latest change (the default), keep the other one, or keep the latest for every conflict of the same kind at once. A decision another node waits on (the NAS asking about an import or a backup) shows with that node's badge, and Accept answers it on that node, which runs the answer only if it allows this one to.
- `helios report backup` measures the backups against the strategy (its rules, the photos short of their minimum by node and volume, each disk's copies and last sighting, the cards safe to format) and exits 1 with no strategy or photos short; `helios report conflicts` lists the replication conflicts waiting, and `helios report unreadable` the files that could not be read or decoded. The backup report reads the new `library.backup.coverage` command.
- `helios report duplicates` lists the exact duplicates within this node (`--local`) and across nodes (`--cross`), each file with its node, volume and path and the copy the library reads, with the bytes the local extra copies take and the renamed pairs; `helios report offline` lists the photos this node cannot read, grouped by why (a volume unplugged, a node offline, a file missing, a photo only on another node). Both read the new `library.duplicates` and `library.offline` commands; a local duplicate or a missing file exits 1.
- `helios report summary,scan,folders` checks a library from a shell, read-only: photos per node, volume and file type, the folder scan's counters and failures with their reasons, and the folder tree with its anomalies, as tables in English or French or as `--json`; exit 1 when a report finds a problem. The scan's running counters now grow file by file instead of at each folder's end.
- The Library's Details view is a commander's list (thumbnail, name, date taken, rating, labels, type, size, camera, path), sorted from its headers and set by agents with `library.view.set`. Window › Studio adds **Browse** (the grid and the Photo details) and **Compare panes** (two grids, each with its own scope; Explore drives the pane in use, and photos dragged from a pane onto an album or folder are added there).
- The Library window's Explore panel has a Trash mode: the photos deleted, the oldest first, with their size, when they were trashed and the total against the trash's size; Restore puts the photos chosen back, and Empty Trash… asks before deleting every copy for good. Deletes honour the Trash size setting, an import short of room empties the oldest of the trash first, and a file of a purged photo on a disk unplugged during the purge is deleted when the disk comes back.
- Library members that listen on no address, such as two PCs behind their routers, now reach each other through a listening node like the NAS: each is recorded with no address of its own, shows online when it calls in at the NAS, and exchanges the library (and links its bus) over a link the NAS brokers or relays, with no pairing between the PCs. Storage › Nodes lists the library's members, each with an icon whose tooltip says who admitted it and when, and offers "Remove from the library" on the others, confirmed in the page: the signed removal reaches every member (`nodes.members.remove`).
- Every node can hold the library: a node's photo folders are declared as storage, and copies placed by the backup strategy land mirrored inside them. Deleting a photo now puts it in the Library trash, restorable from Explore › Trash, with a size quota: the oldest leave first, and a purge reaches every node. Errors and warnings gather in a Notices panel behind a bell in the status bar, copyable, kept between sessions. The Library window is a file commander (Explore, Filters, grid or list, Details, Compare) whose panes each keep their own sort, and `helios report` checks a library from a shell.
- Edits and stacks follow the library between nodes: a version made on one node, with the photo it belongs to and the versions it continues, reaches the others; a stack's members merge, so photos added to one stack on two nodes apart are both kept, and its top is the last one chosen. Whether a stack is shown expanded stays each node's own.

### Changed

- Adding a node is now a job in the jobs centre, step by step (enrolling, joining the library, first exchange, linked), each with a time limit and a plain reason when it fails. Storage › Nodes shows the node at once in its step, and a node that enrolled but did not finish joining is finished with "Finish adding", without a new enrolment file.
- The desktop finds its library in one order: `--library-root`, `HELIOS_LIBRARY_ROOT`, the library it remembers, then an existing library in Helios's data folder, kept as it is. With none, the first page is now "Where is your library?": create a new one (a suggested folder, with the room left) or open an existing one; Helios then starts again on it. "Switch library…" in the Library menu offers the same choice.
- In the Library's sources, a node that cannot be reached keeps its node icon with a small offline mark on it ("Offline" under the pointer), instead of its icon being replaced. The details view's thumbnails are drawn by egui-pop as pictures that leave clicks to their row, and the filters kept as text (recent filters, the filter in force) are written by egui-pop's filter, quoted values included (`tag:"New York"`).
- The Library works like a file commander: its tree is the Explore panel on the start side (its modes, the folders under the root `/` with a Home shortcut and absolute paths), the grid takes the whole centre, and the current photo's details are the Photo details panel on the end side, beside the Stacks. Each panel moves, docks, floats and closes like any other; a library layout saved before keeps the sources and marks in its Filters until the panels are opened, and a click in the tree scopes the grid through the `library.browse` command agents use too.
- The Library's Explore tree and Filters panel are two panels linked over the bus: Explore sets the scope, the Filters narrow the photos within it, and each node of the tree counts its photos after the filters ("2 of 3"). Agents set and drop the filters with `library.filter.set` and `library.filter.clear`, as a click does, and follow `helios.library.scope` and `helios.library.filters`. Each panel works alone: with Explore closed the Filters filter the whole library, and with the Filters closed Explore shows the filters still in force as a chip that drops them.
- Each pane of the Library sorts on its own: a header click or the sort menu in one Compare pane leaves the other as it is, and each pane's sort is kept with the layout, so a remodelled desk gets every pane's sort back after a restart. Agents name the pane with `library.view.set`'s `pane` (its older `view` still works; none: the pane in use).
- A headless node's library root must now be chosen: `--library-root`, `HELIOS_LIBRARY_ROOT` (the service reads `/etc/helios/node.env`) or `library_root` in the config file. With none, the node refuses to start and says how to set it: an installed node relying on the packaged example root must set one, as the packaged `node.toml` now ships it commented out. At start, a root that is not empty and not this node's own is refused with its reason.
- `helios-node-setup` now opens the node's `tls://` port in firewalld or ufw with `--enable` (local subnet by default, `--firewall lan|any|off`), and `--remove` takes back what it added, never the library. `--yes` and `--no-support` never ask, an empty library root is given to the service's user, a mount without ACLs gets a `chown` fix, and the enrolment commands are printed. A package upgrade restarts a running node.
- Messages now have a home: a bell in the status bar counts the errors and warnings not seen yet, and opens the Notices panel (also in Window › Panels), which lists every message with its details, Copy, filters and Copy all, and keeps them across restarts. A background job, the system or a remote node never pops up a toast any more: its failures wait in the bell. A command that fails says "… did not work" with what to do, and its details.
- A command that fails with its own explanation now shows that reason and what to do, in its toast and in the Notices panel, instead of the generic hint. "Bug report" on an older notice opens that failure's report, not the last one's. A snapshot restore's Undo, an import's "Show in Library", an export's "Open folder" and a card's "Import photos…" now act on what their notice is about, from the toast or later from the Notices panel. Background work no longer shows toasts: an automatic import's end and its questions wait in the bell and the Notices panel.
- Deleting a photo now puts it in the Library trash: no file is touched and every copy stays, it can be restored, and the trash (20 GB by default, `library.trash.quota_gb`) purges its oldest photos when full, on Empty Trash, or before Helios gives up any copy of a live photo for room; a purge deletes every copy on every node. Removing copies of a photo that stays is checked against its copy quorum instead of refused on storage places.
- A node's photo tree is now the library's storage: a folder declared with `storage = true` (and its class and quota) is scanned and also takes the copies the node receives, at the same folders as on the sending machine, never over a file (` (2)` when the name holds other content). There is no backup folder and no backup or archive role any more, every copy counts the same; `helios-node-setup --storage DIR:CLASS[:QUOTA]` replaces `--support`, and old `[[supports]]` entries and roles still load as storage.

### Fixed

- Adding a node with its enrolment file no longer shows "Adding…" until the window is clicked or refocused: the node appears as soon as it answers. The same fix wakes the window when a copied image is ready for the clipboard and when conflicts are read again.
- A library whose disk is unplugged or whose share is offline no longer gets a new, empty library made in its place: "Your library is not reachable" offers Try again (also automatic), Locate or Create, said to start empty. The same holds for `--library-root` and `HELIOS_LIBRARY_ROOT`, and a folder of other files they name gets no library inside it.
- Library filters: a facet or panel value holding quotes, parentheses or doubled spaces (a camera model such as `Z 8  "II"`, a lens, a keyword path, a folder) now narrows the grid to exactly that value. The terms the facets, the Explore panel and the albums write are quoted the way the vault's search grammar reads them back, instead of breaking into words or matching nothing.
- Explore's Physical tree names another node of the library by its name (a NAS called "cloudy"), its volumes by theirs and its folders from the volume or the node's disk, instead of raw ids such as `helios-node:26c3…`; an offline node is struck and dimmed, its tip saying since when. A click on another node's folder scopes the grid instead of failing with "is not an absolute folder".
- Choosing a library on "Where is your library?" (and a catalogue restore or a reset) starts Helios again as it should: the new Helios waits for the one quitting to let go of its single-instance socket, where it used to hand over to it and exit, leaving no Helios open.

## [0.95.0] - 2026-12-01

### Added

- Linux: each release ships `.deb` (Debian 12, Ubuntu 22.04 and later) and `.rpm` (Fedora, RHEL 10 and its rebuilds) packages in three that install side by side: `helios-cli` (the `helios` command), `helios` (the desktop, in `/opt/helios`, with `helios-gui` on the PATH and Helios in the desktop's menu) and `helios-node` (the headless node). The desktop and the node each require `helios-cli` of the same version; upgrading the 0.94.0 `helios-node`, which held `/usr/bin/helios` itself, hands the command over to `helios-cli`. All need glibc 2.35.
- The Library's left panel is an explorer showing one way in at a time, chosen in a switch at its top: the virtual Folders (the default, each folder with its photos and those below it; a click browses it), the Physical folders on each disk, Albums, Keywords, Dates (years, months and days of capture, with their counts) and Imports. Each window keeps its own mode. The `library.vfolder.*` commands now run from the window too, scripts and agents included, and each change is one step Undo takes back.
- Backups keep virtual folders whole (`keep_folders_together` in the backup strategy, on by default): a folder's copies go to the first support with room for all of it, a folder too big for any support splits by sub-folder and only then by photo, and the report lists each split (`splits`). The temporary support also empties folder by folder, once all of a folder's photos are safe elsewhere; with the setting off, copies and frees go photo by photo as before, and a RAW+JPEG pair is never parted.
- A PC that does not listen now gets backup copies through the NAS it calls in at: the ping finds it reachable through the NAS (`reachable_via`, shown in `nodes.list`), so the backup places copies on its supports. Calling in and asking a link through a NAS are bound to each node's own certificate: a node paired with the NAS can no longer wait under another node's identity. A PC follows the listening nodes it knows while it runs, not only those known when it started.
- Backups reach a PC that does not listen: when a copy's target node cannot be dialed, a listening node it calls in at (a NAS, `nodes.listen.set`) brokers the link. The target opens a short-lived listener of its own and the copy goes there directly, over TLS with the certificate pinned at pairing; when that dial fails (NAT, a firewall), the copy goes through the listening node's live relay, which stores nothing. Each copy records the route it took (direct, brokered or relay), shown on the node in `nodes.list`; a refused link gives its reason.
- Every node, the headless one included, takes catalogue snapshots, each a backup item of its own: the strategy's `catalogue` rule (by default one copy on a protected support, one on a normal one) places it on local disks and other nodes' supports, under `Helios Backup/.catalogue/`, verified on receipt, the newest five of a node kept per support. Restoring another node's snapshot brings back the library, never that node's settings, secrets or identity. The health check offers the last snapshot when the catalogue is missing or damaged.
- A headless node takes its own catalogue snapshots on a schedule (`[catalogue] snapshot_every`, daily by default, at low priority) and answers the `library.catalogue.snapshot`, `snapshots` and `restore` commands. A restore can fetch a paired node's snapshot over the object link, verified on receipt, and restores library-wide only, as the desktop now does: the node keeps its settings, secrets and identity. Snapshots kept per backup disk is a setting of its own (`catalogue.snapshotsKeptPerSupport`, 5 by default).
- Nodes can share bus facts: a fact kind declared `crossable` (off by default, separate from `relayable`, which stays between the processes of one machine) crosses to a linked node over a new bus channel of the node link, beside its control and object channels, over the local, SSH and TLS drivers. A fact taken in carries the origin `node:<vault id>`, set by the link from the node it paired with, never by the peer; a node not paired both ways is refused the channel. No Helios fact is crossable yet.
- A linked node's jobs show on this one: an import or a backup running on the NAS appears in the PC's jobs centre and in its Activity, its title followed by the node's name (`Import 300 photos (NAS)`), read-only (it is cancelled on its own node). Its progress crosses merged, at most 100 updates a second per link. The file a job is on, its log, the items it failed on and its error text are private: they reach only a node granted private data (`nodes.grant.set`), the rest of the job crossing without them.
- Nodes link to each other by themselves: a node with a vault now serves the bus channel and dials it to every node it knows, keeps one link per pair, dials a node that went away again after a growing wait (1 s up to a minute), and closes every link when it stops. Progress facts about one job are merged and capped per link, with counts of what was held back in the inspect entity `bus_links`. `nodes.hello` lists the node's crossable bus points and their versions, kept on the peer's record by a ping.
- Nodes see each other's facts: decisions waiting, proposed and answered, library decisions, exports written and imports ended now cross to a linked node over the bus channel, read-only, each with the origin `node:<vault id>` of the node it came from. Facts that carry private data (an import's files, an export's path, who answered a decision) reach only a node granted it with `nodes.grant.set {id, private: true}`, or every linked node once the new setting Settings › Developer › Nodes' private data (`nodes.private_without_grant`, off by default) is on; a fact withheld is not sent later.
- A node joins the library once. The library keeps its member nodes (each one's certificate and addresses) and shares them through the library exchange: a second computer that enrols the NAS joins the library the NAS belongs to, and the computers already in it learn the new one and link with it without being paired by hand (`nodes.members` lists them). Removing a member (`nodes.remove`) reaches every node: each one forgets it, with its link and grants, and refuses its exchanges and its later writes.
- Two members of the library that learned each other through it link their buses on their certificates alone, with no pairing by hand: facts marked crossable now reach every member.
- A node may now cancel a job or answer a decision on another node it is linked with, when that node allows it: `nodes.grant.set {id, requests: ["helios.job.cancel", "helios.decision.answer"]}` on the NAS lets the PC do so, and `nodes.list` shows what was granted. Only these two requests cross; anything else is refused, and so is a request the target did not grant, with a plain reason (not granted, unknown request, node offline, job not found, decision already answered). In the jobs centre, a NAS job shows a Cancel button only when the NAS granted the PC its cancel; otherwise it stays read-only.
- The Library explorer's virtual folders: a folder whose photos are all on disks or nodes not at hand is greyed, with the plugs or struck cloud symbol and the reason in its tip; photos dropped onto a folder go into it and a folder dropped onto another moves below it (one undo step each, refused into itself); the tree is read again after an undo or a redo; and the `library.explorer` command switches the explorer's mode for agents and scenarios.
- Paired nodes of one library now also replicate virtual folders (the folders, their photos, renames, moves and removals), the free fields (title, description, creator, copyright, rotation), and merge keywords, colour labels and album members as add-wins sets: two nodes adding at once both keep their addition, and a removal only removes what it saw. Losing a node loses none of it.
- Paired nodes of one library now replicate the person's marks and collections: ratings, picks, rejects, colour labels, keywords and albums travel between nodes, last writer per field (a tie goes to the same node everywhere), only the changes since each node's last exchange. Losing a node loses none of them. Concurrent edits of the same field are kept as conflicts for a later review. Replication backs off while nothing changes and waits while the machine is busy.
- The Library keeps a tree of virtual folders of its own. An import places each photo in the folder mirroring the one it came from, a library made before gets the same tree once when it opens, and a photo can be in several folders without copying a file. The `library.vfolder.*` commands list, create, rename, move, delete and fill them, each undone, and the search key `vfolder:` (or `in:`) finds the photos of a folder and those below it (`vfolder:=` for its own only).
- A backup rule can say which files of a RAW+JPEG pair each of its levels copies: every file (the default), the RAW only, or the JPEG only, set apart for the minimum and the target (`contents` in the rule). A JPEG-only photo's JPEG is always copied, being its only original. A card is now judged safe to format by each photo's own rule: it stays unsafe while any file that rule asks for is short of its copies, and a JPEG the rule asks no copy of counts as kept by its Library copy, counted apart on the card (`kept_single`).
- A camera JPEG is now dated by its EXIF capture time and camera, like a raw, so a RAW+JPEG pair renamed apart is found as one photo by its capture time (within half a second, same camera): at import, where it is placed whole in one folder, and by "Pair RAW+JPEG Files".
- Helios nodes now form one library: a node joins once, by its enrolment file, and library changes (marks, keywords, albums, folders, versions, stacks) replicate between members, signed and checked, even between two computers that only reach each other through the NAS. Add a node from File › Add a node…; Storage › Nodes lists nodes and members by state. The desktop also comes as .rpm and .deb packages.
- Every library write is now signed by the node that made it, with its TLS key, and each node checks the signature against the certificate the library's membership pins for that writer, whoever relays the write. A member can pass on the other members' writes but can no longer make one up in their name: a write with a bad or missing signature is refused (`code: signature`) and not applied. Writes from nodes that predate signing are still taken until their writer is known to sign. This changes the library exchange's format (`sig` on each change, `certificates` and `refused` beside the changes).
- Settings › Storage › Nodes lists the nodes the library knows (a NAS, another computer), each with its state and whether it listens. "Add a node…" (also in the File menu, or by dropping an enrolment file on any Helios window) opens a full-page form: choose the node's enrolment file, check its name, addresses and certificate fingerprint, then Add. The node is added in the background; a refusal is shown with its reason.

### Changed

- File and folder choosers name their task in their title ("Choose an enrolment file") and their filter by what it holds; the setup's library folder is chosen by its field's Browse (the `init.chooseFolder` command is gone). A linked node's job shows the node as a symbol before its title, named in its tooltip, instead of in brackets.
- Storage › Nodes shows each node's state as an icon (online, offline, asleep, refused, not reached yet), its words in the tooltip and for screen readers.

### Fixed

- A member of the library can no longer act as another member. Over TLS, a node's vault id is bound to the certificate the library pins for it: an exchange, an object request or a bus link that claims another member's vault id is refused with a plain reason (`identity`). A write relayed through another node keeps its original writer and is taken only if that writer is a current member and the relaying node holds it.
- Paired nodes of one library: a virtual folder made just after another was deleted no longer takes over the deleted folder's place on the other nodes (it could receive photos meant for the deleted one). A mark now wins by when it was made, not by when its node next exchanged: each node keeps a hybrid logical clock, so a later edit wins even when it travels first. Deletions and removals are forgotten once every node of the library has seen them, instead of piling up, and a node taken out of the library can no longer bring anything back.
- A library member can no longer slip in a node nobody enrolled: membership now rests on admission records, each signed by the admitting member and never overwritten, in a chain back to the library's founder, and a removal record wins over any admission. A node no chain reaches is refused with its writes and links; member documents still carry names and addresses but no longer make a member.
- The Library's context menu shows "Fit Camera Look" instead of the command's whole description on two lines.
- A debug report hides the virtual folder a search names (`vfolder:`), like an album name.
- A node removed from the library is now taken out of the library exchange on every node its removal reaches, not only where it was registered by hand: deletions stop waiting for its acknowledgement and are cleaned up. Deletions now wait for every current member of the library, including one that has not written anything yet. An exchange from a removed node is refused with one code, `removed`. A relayed change that is refused is no longer counted as acknowledged.
- Dropping a tab onto a detached panel's window adds it to that window's tabs again.

## [0.94.0] - 2026-11-30

### Added

- A photo whose original is on another node opens full size in the loupe and the darkroom: its original is fetched from that node in the background, its thumbnail shown meanwhile with a cloud icon and a bar ("Fetching from cloudy… 42%"), the fetch listed in Activity; it opens once it is here. Its node offline, the thumbnail is greyed under a struck cloud, named "On cloudy, offline". Settings › Storage › Caches gains "Originals from other nodes", the space the fetched originals may use (20 GB by default).
- A headless node for a NAS or a server: the `helios-node` .rpm and .deb, attached to each release (the node and the command line, glibc 2.35 or newer, no GPU), a systemd unit installed disabled that runs it as the `helios` user, sandboxed, at low priority, and an example `/etc/helios/node.toml`. A config's `listen` now refuses `tls://` and unknown schemes with a clear message instead of taking them for a socket path. See docs/nas.md.
- A NAS that powers itself off when idle and the headless node now work together: `helios-node status --busy` (or the `[power] busy_flag` file) tells its power-off script to wait while the node works, an idle node writes nothing to its vault, and a node stopped by SIGTERM or a poweroff tells the other nodes it is going away, which show it as asleep instead of lost.
- Enrolment by a one-time file: `helios-node --vault FILE enrol --out FILE [--valid 24h] [--uses 1]` (or `nodes.enrolment.create`) writes a private file with the node's name, vault id, addresses, certificate fingerprint and a one-time token, whose hash alone the node keeps. `nodes.add {"enrol": FILE}` checks the certificate against that fingerprint before sending the token, and the node joins the PC's library; a used, expired or mismatched file is refused with its reason. Each node gets a `listen` role option (`--listen`, `nodes.listen.set`).
- `helios-node-setup` installs a headless node as a systemd service on a Linux NAS: under the package's dedicated user, an existing user (the default when the scanned folders belong to one) or a user unit that needs no root. It checks the folder rights as the service's user (printing the `setfacl` or `install -d` fix), the free space, the port and the firewall, writes the config and checks it with `helios-node --print-config`, then the unit, and prints everything with `--dry-run`. The Linux tarball ships it in `bin/`; docs/cli.md, "Setting up a NAS node", walks through the modes.
- The headless node for appliance NASes (Synology, QNAP, Unraid…) whose glibc is too old for the Linux packages: each release ships `helios-node` and `helios` static (musl) for x86_64 and aarch64, as `helios-node-X.Y.Z-linux-{x86_64,aarch64}-musl.tar.gz`, and as a multi-arch Docker image, `ghcr.io/quazardous/helios-node:X.Y.Z`, running as a non-root user with the library, the socket and the supports as volumes and a health check. `helios-node --version` says its version. See docs/cli.md, "Appliance NAS".
- Node link over TLS: `helios-node --listen tls://0.0.0.0:7443` (or `listen = "tls://…"` in its config) serves the link to paired nodes on one port, behind a self-signed certificate each vault mints once. `nodes.add` with a `tls://host:port` reach pins the certificate's SHA-256 fingerprint when the pairing token is accepted (or checks the one `nodes.pairing` gave), and a node presenting another certificate later is refused with both fingerprints. How a node is reached is now a transport driver chosen by the reach (`tls`, `ssh`, `local`).
- The headless node ships as packages: an .rpm and a .deb for helios-node (glibc 2.35 or newer, a systemd unit installed disabled, a dedicated user), a static helios-node for any Linux (x86_64 and aarch64) for appliance NASes, and a multi-arch image on GHCR. `helios-node-setup` installs the service as a dedicated user, an existing user or a user unit, after checking folder rights.

### Changed

- A headless node's folder scan no longer reads again what it left out: a skipped exact duplicate, or the source of a file it copied into the library, is known by its size, modification time and hash on the next scan. Declared folders are now watched (`[scan] watch`, on by default): a new or changed file is imported once it has settled. `[scan] every = "off"` turns the schedule off, and `--scan-every` and `--scan-watch` set both, for a NAS fed only by Helios. A scan leaves one import-history record per folder, not one per worker.
- In the Library grid and the filmstrip, a photo with no copy at hand says why with a symbol instead of the word "offline": a struck cloud when its copies are on another node not reached, with "On cloudy, offline since 17:42" (the node's last time reached) as its tooltip, or the plugs when they are on a disk not plugged in, with "On Ann's disk, unplugged". Screen readers hear the same words.

### Fixed

- A node started from a config file (`helios-node --config`, or a library root) answers commands on its listen socket, as the docs show (`helios run library.scan.status --node /run/helios/node.sock`), and writes its rendezvous file; it also keeps where each photo is up to date (the volume scan) and no longer warns at every start that the backups' listener orders itself against a missing scan.
- A headless node now imports the files written into a declared folder just before it started (or during a scan) once they have settled, instead of leaving them for the next scheduled scan hours later.
- A RAW+JPEG pair is backed up as one photo: its JPEG follows the photo's backup rule instead of the default one, the photo's level is the lowest of its files', and both files go to the same backup disk. At import, a pair lands in one folder, its RAW's, even when shot around midnight, and goes whole to the library folder or to the temporary support.

## [0.93.0] - 2026-11-30

### Added

- Import window: a card or camera source whose connector detects its camera shows the camera's name on its row and in the detail zone, with a drawing of its body (mirrorless, DSLR, compact or phone) chosen from its make and model. A connector declares the camera on its source (`camera`, make and model); unknown models keep the card icon.
- Import window: a known camera (Nikon Z 50, Nikon D750, Canon EOS 5D Mark IV, Sony ILCE-7M3, Fujifilm X-T4 and X100V, Ricoh GR III) is shown in the detail zone by a real photo from Wikimedia Commons, credited under it ("Photo: author, licence, Wikimedia Commons"). Each model's photo is fetched once, off the interface thread, and kept in the user cache folder; only the Commons file's name is sent. Offline, unknown models or before the photo arrives, the drawing stays. A setting, Library > Imports > "Camera photos from Wikimedia Commons", turns it off (drawings only).
- Import window: more cameras are shown by their credited photo from Wikimedia Commons (Canon EOS 6D, 90D and R5, Fujifilm X-T3, Nikon D7500, D850, Z 6 and Z 7, Panasonic DC-GH5, Sony ILCE-6400), each file checked to be under a free licence.
- Extractor runs over library photos are worked by the node on a thread of their own, as a job of kind `extract`: the Activity focus and `promises.list` show the run with its progress (rows concluded of photos × extractors, failures counted), and cancelling it stops the run after the photo at hand, keeping what concluded. Each run writes its document beside the export runs' (`workflow/runs`, `kind: "extract"`), which the export runner leaves alone.
- The node answers `library.aggregate`, a read-only request: one value per group of a set of photos (a search or a list), from a measure the library already stores (the culling focus and clipping, the rating, the ISO…): its count, minimum, maximum, mean, the photos ranked, or the one proposed on top of a burst. The set is taken whole, split by stack, or split into bursts as the stack suggestions find them; a photo without the measure is skipped and listed as missing, and ties all hold the value.
- Smart album rules and the vault's queries share one search grammar, written and read as text: `rating:>=3 label:red label:blue -flag:reject (camera:~Z OR #beach) captured:last:30d`, with `-` to negate, `OR` in parentheses, ranges (`iso:100..800`, `captured:2024-06`), relative dates and aliases (`stars`, `collection`, `date`). A smart album's rules can now test presence, backup state, culling state, keyword branches and words in the name or tags.
- Plugins can declare tools on the image: handles over the photo on their own values, drawn by Helios. A drag is one undo step, Escape gives it up, a double click resets, and the plugin hears each committed change. A handle of an unknown kind is left out and said on the plugin's Settings section. The gphoto2 camera example's focus point is one.
- Agents: `helios.workflow.list` reads a node's queue as the Queue panel shows it, a page at a time (`from`, `limit`), with its summary and each item's state, attempts, place and actions. It is read-only, so an agent allowed only to read can follow the queue, while cancelling, retrying or reordering still needs write access; file names are given only to agents allowed private data. Its arguments are checked before it runs.
- Every panel can float, not only the Masks panel, the Scopes and the Navigator: its tab menu offers Float, and Float group floats its whole tab group as one palette, which docks back as it was.
- Queue panel: photos dragged out of the library and dropped on the Queue panel join the export run queued at the selected node, which exports them with the run's settings. A drop where no run queues yet is refused, saying why. Agents do the same with `helios.workflow.submit`, and a node's `workflow.submit` now takes library photos (`image:` and their content hash) as items, exporting the copy at hand.
- Each photo keeps its undo history when you open another one: come back to it and Ctrl+Z undoes its last step, with its redo kept. Histories last for the session, up to 20 photos of 500 steps each; a photo whose edit changed elsewhere in the meantime (an agent, a batch) starts with an empty history rather than undo into values it never made.
- A paused import (a service asking to wait, or refusing the sign-in) can be resumed at once: the Queue panel offers Resume beside Cancel, and so does the Activity window, which now shows the import as paused with why (and when it goes on by itself) instead of plain running.
- Library: the search field suggests the keys the word typed starts (`ca` offers "Camera — camera:"; Down and Enter, Tab or a click takes one), and each key term typed in full (a space after it, or Enter) becomes a chip in words ("camera is R5"). Backspace in the empty field selects the last chip, then removes it; Ctrl+Backspace removes it at once; Escape closes the suggestions, clears the text, then goes back to the grid. The chips' rules are part of the filter `library.filter` reports and applies.
- Queue panel: photos dropped where no run queues yet start one, exported with the last export's settings (else the workspace's, else the defaults into `<Pictures>/Export`), without asking; `library.export` takes `again` for it. While photos hover the panel, its outline and what a drop does show by the pointer. `helios control workflow-submit` takes library photos (`image:` and their content hash), and a node exports only a copy on disk.
- The handles on the image (a circle's, an ellipse's or a gradient's mask, and the plugins' tools) take the keyboard: Tab reaches them, the arrows move a point (Shift by a larger step) as one undo step for its x and y, `+` and `-` step a size or an angle, Escape cancels. Screen readers hear a size or an angle as a slider, and a point's x and y.
- `library.aggregate` computes the median, any percentile (`p` from 0 to 100) and the median absolute deviation of a stored measure, and splits a set into shooting sessions: a new session starts when two consecutive shots are further apart than a gap (`gap_minutes`, 30 by default). A photo without the measure is still skipped and listed as missing.
- A path mask's points take the keyboard too: Tab reaches each corner (and the Bézier handles of the selected point), the arrows move it as one undo step (Shift by a larger step), Escape cancels, and Delete removes the focused point.
- After a restart (or a crash), a photo you open again keeps its undo history: Ctrl+Z undoes the last step saved before Helios stopped, and steps you had undone can be redone. The history is rebuilt from the photo's saved versions, up to 500 steps.
- The culling strip: a Library view laid out in one row under Compare, opened with `library.view.open` (`strip: true`). It follows the main view's selection when it opens (its link toggle unlinks it); the arrows move its own cursor, and Space adds the photo under it to the comparison, or takes it out when it is already compared. It is kept with the layout like the other views.
- View ▸ Culling strip opens the culling strip under Compare, or closes it, ticked while it is open. A new profile's Compare layout shows the strip under Compare, the Filmstrip a tab beside it.
- The Library search's Advanced rows open and close with Ctrl+Shift+F, the first row's field focused, and from the command `library.filter.advanced`; a filter an agent sets shows in them. A rule the chips cannot say in a line (alternatives across keys, a nested group) shows as one "rules (n)" chip.
- Agents: `helios.library.photos` reads the photos the views show, in their order with the current filter applied, a page at a time (`from`, `limit`): each photo's id, stars, flag, labels, dates, whether it is edited and whether its file is at hand. It is read-only, so an agent allowed only to read can follow the library; names, paths, titles, tags and people are given only to agents allowed private data. Its arguments are checked before it runs. `helios.workflow.submit`, which names the folder written to, now needs private data too.
- The node verb `workflow.extract` submits extractor runs: extractor uses (`id@version`, inputs, route overrides, the nodes each waits for) over library photos (`image:<hash>`). Extract runs are listed by `workflow.runs` beside the export runs (`kind: "extract"`, counts per extractor node), `workflow.items` pages their photos at each node, and `workflow.cancel` cancels them through their job, keeping what concluded, so the Queue panel shows them as it shows export runs. The node process opens no AI yet: until it does, the verb is refused.
- The node verb `workflow.extract` now works: the node process opens the AI service the desktop uses (your AI settings: routes, overrides, retries, the pre-run check and the result cache) the first time an extract run is asked, and sends each library photo's embedded preview (a picture's file, a raw's embedded JPEG). A node with no library refuses extract runs and says why, as does a missing route for an extractor.
- The image map pauses and resumes from its task in the Activity window (Pause, then Resume), through its promise: the new `promises.pause` node command and `activity.pause` desktop command, which agents can run too. A paused map shows in the status bar's paused mark; a task paused this way stays paused until resumed.
- Import window: a known camera's credited photo from Wikimedia Commons now also stands in place of the drawing on its source's row in the Sources column. With the setting off, offline or for an unknown model, the drawing stays.
- Agents: `helios.library.photos` takes a `query`, a Library search text (`rating>=3 flag:pick`), and lists the photos it selects without touching the user's filter; terms naming people or places need private data, and an agent withheld it is refused. A new setting, Settings › Developer › Agents' private data (`agents.private_without_grant`, off by default), lets every agent read and search private data unmasked whatever its grant.
- Backup strategies can hold rules: a Library query with a minimum and a target, each asking for verified copies per support class (`2 × normal` or `1 × protected`), optionally one off site. With rules, "Back up now" brings photos below their minimum up first, then toward their target, protected supports first and within quotas, and says how many photos stay below their minimum; `storage.levels` reads each rule's counts. A strategy kept before rules reads as one default rule.
- Backups reach across paired nodes: with a backup strategy made of rules, a photo on the desktop gets its copy on a NAS node's backup disk, sent over the node link, verified on the NAS and counted on both sides; a protected NAS disk is chosen before a second desktop disk. An offline node's disks are never written to: the copy goes to another disk, or the shortfall is reported, and the NAS copy follows once it is back. A copy on an offline node keeps counting for 30 days after its last check, and the backup report says where it relies on one.
- An import never fails because the library disk is full: what does not fit in the library folder's quota waits, whole folders at a time, on a temporary support in the system's temporary area (never `/tmp`). Those photos are the first sent to a backup disk or a NAS and are freed once they reach their minimum elsewhere; their card stays "keep the card" until then. A nearly full temporary disk pauses the import.
- A memory card names the camera its photos come from: the card connector reads the EXIF make and model of the first few files under `DCIM` (the most common one when they differ), once per card on its own thread, and declares it on the card's source, so the import window shows "Nikon Z 50" and its drawing. The answer is kept for the session: the next listing, and the card plugged again, show it at once.
- `helios --reset [everything|caches|settings]` resets Helios from the command line, for a Helios that no longer starts: the same plan as Settings > Danger zone, said before anything moves. It asks for the word RESET in the terminal (`--confirm RESET` from a script), refuses while Helios is running, and never touches a photo.
- Compare opens as many times as you want: the photo menu's "Show in ▸" has "New surface" and "New window", each a new Compare with its own comparison, kept with the layout (tabs "Compare 2", "Compare 3"…). A new double-click choice, "a new Compare", opens a fresh one each time. Agents use `photo.show` with `surface: "new"`, `"new_window"` or `helios.compare#<n>`, and the `compare.*` commands take `surface`.
- The comparison is now a list you edit: "Add to comparison" in the Results' and the filmstrip's context menu adds the selected photos, and Delete on the Compare panel takes the active photo out. Agents get `compare.add`, `compare.remove`, `compare.set`, `compare.clear` and `compare.active`. The gallery's selection and cursor never move, and the workspace reopens on the list.
- Display surfaces: a photo's menu has "Show in ▸" (the Image, Compare, Add to comparison), and a new setting, "Double click shows the photo in", picks where a double click or Enter goes: the Image (as before), the surface used last, the one in the gallery's window, or ask. With two surfaces open, the target wears a mark. Agents use `photo.show`, the same request.
- `helios doctor plugins` lists the plugin tools the running desktop refused, and why, asked of the desktop through its new read-only `helios.plugins.refusals` command; with no desktop running it says the refusals are unknown.
- With Wide-gamut preview on, a detached viewer now gets an image surface of its own on Wayland, drawn for the screen it is on (Rec.2020 where the compositor manages colour), instead of following the main window's. Detached panels' windows are built transparent there for it. On X11, Windows and macOS the viewer stays sRGB and the display report says why.
- The Library's Filters panel takes the shape it is docked in: docked above the Results across the window, it is a bar, with the search, what limits the photos shown and the facet counts on one line, and the folders, albums, keywords and imports behind a "Sources" drop-down at its start. Docked at a side, it stays a column. There is nothing to set.
- A photo whose original is on a paired node shows as present while that node is reached, and greyed again, offline on the node's support, once it is not. The Library grid and the filmstrip draw a node's photo from the thumbnail fetched from it. A headless node renders the thumbnails of the photos it imports on the CPU and publishes them to the others.
- The Library's search has an Advanced button: it opens the search's rules as rows under the field (field, comparison, value; groups matching all, any or none), each one editable. A row edited rewrites the search's text and chips, and a term typed in the field shows as a row; closing the rows keeps the rules.
- The main Library view's selection and cursor are kept with the layout too, so a restart gives them back. Each other Library view has a link toggle in its bar: linked, it follows the main view's selection and cursor; unlinked, it keeps its own. Agents link or unlink a view with `library.view.link` (`view`; `linked`).
- Each Library view opened as another (View ▸ New Library, a quick-collection panel) now keeps its whole selection with the layout, not only the photo under its cursor, so a restart gives back every photo picked in it. Agents read a view's selection and cursor with `library.view.selection` (`view`: its id or `main`; none: every view).
- Several Library views: View › New Library (or the tab bar's +) opens another Library view, as many as needed. Each has its own filter, folder or album, and its own cursor, with its filters beside its photos; moving in one never moves another. The views come back at the next start as they were left, and closing one leaves the others alone. Agents open and close them with `library.view.open` and `library.view.close`.
- The library, workspace and darkroom events now have a time budget: when what follows one of them takes longer than 4 ms on the interface thread, the log names the slowest part, so a lag is found by its name instead of by hand. Nothing is stopped or failed by it.
- `helios-node --config node.toml` sets up a headless node from one file: the library root (the vault is created there on first run), read-only mapped folders, auto-import folders, backup supports with their role, quota, class (unsafe, normal, protected) and preference, the listen address and a `[settings]` table. Every key has a matching flag (`--library-root`, `--map-dir`, `--auto-import-dir`, `--support`, `--listen`), and `--print-config` shows the resolved setup with where each value came from.
- A headless node scans the folders its config declares (`[[folders]]` in `node.toml`, `--folder`) and imports their photos in place: nothing is written under the folder. It scans at start, every `[scan] every` (6 hours by default) and on `library.scan.now`, at a lower priority, skipping exact duplicates; `library.scan.status` gives the last counts. `map_dirs` and `auto_import_dirs` become deprecated aliases.
- A paired node can send a photo to another node's backup disk, or read one from it: the bytes go over their own socket beside the command one, through the same SSH link, resume after a cut, and are checked by hash before the copy is placed (never over a file, only under `Helios Backup/`) and recorded as verified on the receiving node.
- A node can link to another one, on this machine or on a NAS over SSH: `nodes.add` pairs with it once (its pairing token, its vault id recorded), `nodes.list` shows it even offline, `nodes.ping` says whether it is online, and `nodes.remove` forgets it. SSH uses the user's own config, keys and agent; Helios never keeps a password or a key.
- Every panel says what it does to the photo: Parameters, Modules, Masks, Graph, Decisions and Workshops edit it, Image and Scopes mix showing and editing, the others only show (egui-pop marks the panels that edit in their tab). Each mask handle on the image shows a hover card naming the parameter it drags and its value; the histogram's drag says it moves the exposure, with its grip at rest.
- Agents and scripts can read any photo's undo history with `photo.history`, open or not: its steps from the saved versions, oldest first, the undone ones marked, a page at a time (`from`, `limit`), each step's edit on request (`edits`). It is read-only, so a client the user has not paired can read it too.
- Plugins can declare controls of their own: values Helios keeps and a card of standard controls it draws in the plugin's section of Settings > Plugins. A drag is one undo step, Escape gives it up, and the plugin hears each committed change, undo included. The gphoto2 camera example declares its ISO and shutter speed this way.
- Plugins can declare their own settings pages, shown in their section of Settings > Plugins and checked before the plugin runs: a page holds only the plugin's own settings and commands, and whatever reaches further is left out with its reason while the rest still shows. Google Photos' page now has a clearer Picker API address, a status saying whether it answers, and a Test connection button.
- A plugin's tools on the image can move the photo's own module parameters (a circle mask's centre, say) once the plugin declares the new `edit.controls` capability and you grant it; until then the tool is not shown and Settings > Plugins says why. Each drag is one undo step in the photo's history. Shift snaps a plugin's handles as it snaps the masks'.
- Quick-collection panels: a quick collection's menu (or `library.quick.open`) opens it in a panel of its own, as many as needed. Drag photos from one quick collection to another to move them, one undo step; hold Ctrl to copy. Photos from anywhere else are added, and a photo dragged from a panel onto Compare joins the comparison. Other views keep their cursor, and the panels come back at the next start.
- Library: several named quick collections, made, renamed, deleted and set as the target from the Albums section, the target marked "+"; B and a drop on its row put photos in, each change one undo step. An older vault's quick collection is the first one and the target, and agents get `library.quick.create`, `.rename`, `.delete`, `.target`, `.add`, `.remove` and `.list`.
- A headless node for a NAS: `helios-node`, shipped in the Linux tarball and the Windows zip, runs from a config file (`--config node.toml`), links to the desktop over ssh with a pairing token, shares the library with it (supports, copies, rules, photos and their thumbnails), and receives the desktop's backups, placed by support class and node preference.
- Help › Report a problem now shows a diagnostic report before the issue opens: what Helios did in the last 5 minutes (commands, refusals, facts), the shape of the library (how many photos, raw, JPEG and pairs, and what limits the view, never a name or a path), the layout and the settings you changed. Paths are hidden, photos are named `photo-1`, `photo-2`… and private commands read `<private>`. Nothing is sent: the button copies the report and opens the issue page, where you paste it.
- Helios can reset its own data (everything, the caches only, or the settings only), never touching a photo: everything but the caches is moved to a dated `helios-reset-<stamp>` backup folder, and a reset whose folders hold photos is refused. The Settings danger zone that runs it comes next.
- After a reset of everything, the first-run setup offers the photos back: it lists the photo folders the reset kept and, on Finish, adds their photos to the new library where they are, nothing copied or moved. Settings > Danger zone gains "Forget accounts…", which removes the account sign-ins and AI keys Helios keeps in the system keyring (and no other application's) once FORGET is typed; a reset of everything can forget them too. Both are kept from agents.
- The Library's Results show as Details too: a row per photo with columns (name, capture time, rating, flag, labels, size, camera; lens, exposure, ISO and modified from a header's menu), sorted as the gallery by a click on a header, widths and columns kept per view. In List and Details, Enter or a double click opens a photo and a drag from a row carries photos out. A narrow Results bar shows Compare as an icon; the Library window's Filters scroll to the bottom.
- Settings > Display lists each screen with what the system says it shows (sRGB, wide gamut, HDR or not described) and a correction: choose what the screen really shows, or Auto to follow the system. The correction wins over the system's report, survives a screen being plugged in again and the next start, and a screen not connected stays listed while it has one. Agents correct a screen with `helios.display.screen_override`. HDR is detected and shown only: an HDR screen is drawn as wide gamut for now.
- On Wayland with colour management, Helios now reads what each screen shows (sRGB, wide gamut or HDR) from the compositor, at start and when a screen is plugged in, so a window on a plain sRGB screen no longer asks for a wide-gamut image. `helios doctor display` lists each screen's description and what it shows.
- The Library's search knows what to suggest while a key is typed (`cam` offers `camera:`), how the suggestion keyboard moves (Up, Down, Enter, Tab, and Escape closing the list, then clearing the text, then leaving the field), and how each term of the search reads as a chip in words ("camera is Z 8"); the search field draws them in a later step.
- Settings has a Danger zone: Reset Helios puts its settings, workspaces, catalogue and logs aside in a dated backup folder and removes its caches, then starts again on the first-run setup. It says what goes, what stays (your photos, counted), offers a catalogue snapshot first, and runs only once RESET is typed. Settings only and caches only are offered too. Photos and sidecars are never touched; agents cannot run it.
- Paired nodes of one library share it: each node's supports, verified copies, backup rules and imported photos reach the others over the node link, the last change winning and each one journaled. A photo a NAS node imported shows on the desktop with its thumbnail, greyed while the NAS is away, and a copy on the NAS's disks counts towards the backup strategy.
- A new tip, "Your Studio", among those shown on the first runs: Window ▸ Studio for the side bars and the saved arrangements, and Window ▸ Panels or the + at the end of a tab bar to bring a closed panel back. In English and French.
- The View menu lists the photo's zoom: zoom in, zoom out, fit to the view and actual pixels (100 %), with their keys, and Show or hide Scopes.

### Changed

- Google Photos: an import and the import window's thumbnails share one request budget per account (120 a minute, two at a time), so running both together never asks more of Google than it allows; downloads go before thumbnails when both wait. A connector declares it in its manifest's `[limits]`, now with `per_second` and `parallel`.
- Importing from a service (Google Photos): when the service asks to wait (a rate limit or a daily quota), the import now pauses and goes on by itself at the time the service gives, instead of failing after a few waits. When the service refuses the account's sign-in, the import pauses until you sign in again (or try it again). The Queue panel shows the import as paused, with why and when it goes on. What was already imported stays; a photo cut mid-download never enters the Library.
- Import window: photos chosen in Google Photos fill the grid page by page as their picking is listed, with "Listing… N photos so far" in the status bar, instead of after the whole picking. Import takes the photos ticked among those listed; the picking stays open until its last pages are listed and imported too, so an early import loses none of them.
- Import window: a service's album fills the grid page by page as it is listed, before any thumbnail, and the status bar says "Listing… N photos so far". Import takes the photos ticked among those listed without waiting for the rest of the listing or the thumbnails. Cancelling a download from a service now stops it at once, and nothing half-downloaded enters the Library.
- Queue panel: every item that is not a workflow run is a promise, as the Activity focus shows it; a job without one (an export inside a batch) is no item of its own. Its Cancel runs the new `activity.cancel` command (a job of this process stopped here, a connected node's through its relay, else `promises.cancel` on the node), which agents can run too.
- Library: the Folders, Albums, Keywords and Imports sections are drawn by egui-pop's places panel. Folders and keywords are trees opened with Right and folded with Left; counts show as badges; an offline volume and its folders are dimmed with when they were last seen; a folder, an album and a keyword chosen together are each highlighted. Drops, drags and menus work as before.
- Library: the search field reads its whole text with the vault's search grammar: `-flag:reject`, `(label:red OR #beach)`, `iso:<=800`, `captured:last:30d`, `+label:red +label:blue` and the rest work as typed, and `library.filter.apply` takes the same text. A workspace's library query keeps any such terms too (`search`), not only stars, labels, flags and tags.
- With several Compares open, the arrow keys, Delete and the `compare.*` commands without a `surface` act on the Compare that has the focus, else on the one focused last in that window, else on the first: they no longer always move the first Compare. Window ▸ Panels lists each open Compare by its tab title ("Compare 2"…), ticked.
- Importing from Google Photos: once Helios has used the day's quota of requests (10,000, downloads and previews together), the import no longer waits silently. It pauses, the Queue panel saying when it goes on, and goes on by itself when the quota starts again at midnight Pacific time, or at once when you press Resume.
- The status bar no longer reads a paused import as running: it shows a pause mark (and no spinner when every task left is paused), why it waits and when it goes on by itself in its tooltip, and a click opens the Activity window on it. The title bar's tasks mark does the same.
- The undo history each photo keeps while you work on another is now held within a RAM budget of its own (64 MiB), each history counted by its size, instead of a fixed 20 photos: past the budget, the photo left longest ago loses its parked history first. Opening that photo again rebuilds its history from its saved versions, as after a restart. Settings > Storage > Caches lists the parked histories as "Undo histories" and can clear them.
- Zen mode's shortcut tooltip names the panel zen will show, as View ▸ Zen does ("Zen: Compare"); with nothing to choose, both name the centre's active tab ("Zen: Library") instead of the word "centre".
- `library.aggregate`'s `session` grouping measures the gap from the end of the previous shot (its capture time plus its exposure time, when stored), so a long exposure no longer splits its session from the next shot.
- The culling strip's tab reads "Culling strip" (« Bandeau de tri » in French), the name of its View menu entry, instead of "Library 2"; the title is kept with the layout.
- Settings › Developer › Agents' "Agents may read private data (people, places, paths) without a grant" now applies everywhere: switched on, an agent withheld private data by its grant also runs the commands marked private, and reads the journal with their arguments; switched off, both are withheld again at once.
- Background tasks show in one place, the status bar and the Activity focus. The import window no longer draws its own progress line for each import. In full screen, the title bar's tasks mark now follows the same tasks and opens the Activity focus on the one clicked, not the old Jobs panel. The Queue panel's table and the status bar's items use the shared widgets.
- An agent's export asks the user first only when it overwrites files (`clash: overwrite`); other exports run at once.
- Under `HELIOS_AGENT_PRESET=scenario` (or `scenario+private`), Helios pairs the scenario runner at start with a token from `EGUI_POP_AGENT_TOKEN`, or one it writes to the file `EGUI_POP_AGENT_TOKEN_FILE` names; the runner says `hello` with it (`scenarios --token-file PATH`). Only that runner and agents the user pairs get the scenario grant: unpaired clients only read again. `HELIOS_AGENT_WRITE` was removed: it grants nothing and logs a warning.
- Scenario and test runs give agents their rights with `HELIOS_AGENT_PRESET=scenario` (private data withheld) or `scenario+private`. `HELIOS_AGENT_WRITE=1` still works for this release as an alias of `scenario+private` and logs a deprecation warning.
- The Calibration and Camera look module headers are drawn through the interface kit: the profile list is the kit's drop-down, the switches its checkboxes, "Make a profile…", "Refit", "Presets" and the camera default's buttons the kit's buttons with its tooltips, and their notes in the muted text role.
- The title bar's profile name and pending-decisions bell show their tooltips in the kit's tooltip, like the rest of the interface, and give that text to screen readers as their description.
- The profile's name in the title bar is drawn by egui-pop's bar text button, the same small frameless button its breadcrumbs use; it looks and behaves as before.
- Compare is one surface for one to sixteen photos (egui-pop 0.14): a single photo fills it as a loupe, more are laid out side by side or in a grid. Drag photos from the Results or the filmstrip onto it to add them where the bar shows, drag a pane's caption to reorder it or out of the surface to take it out, or use its × button or Delete. `compare.add` takes an `at` place.
- The Duplicates panel is drawn through the interface kit: "Keep all", "Skip all" and "Clear the answered" are the kit's buttons, each file's "Keep" and "Skip" its row buttons, the list its scrolling region, the file's full path its tooltip, and the panel's notes (no duplicates, where the copy is, what became of it) in the muted text role.
- Helios moves to egui-pop 0.13. Every window has a thin line around it, with rounded corners while it floats free (Wayland). Dragging a floating panel now only moves it; hold Ctrl (Cmd on macOS) to dock it. A centre left without panels says "Drop a panel here" and takes a dropped panel. Number fields and sliders are named for screen readers.
- Helios moves to egui-pop 0.15. A detached panel's window has the same move handle at the end of its tab bar as the main window, and the tab menu's Move group is on by default. The Keyboard shortcuts page says where a key listens when that is not every window ("in the main window"). Ctrl+B, Ctrl+J and Ctrl+Alt+B fold the main window's areas only when pressed in it.
- Helios moves to egui-pop 0.17 and egui_hud 0.10. The workbench's tabs are announced as tabs to screen readers, and the open tab's body as a tab panel named after it. A floating panel without a title bar has a Close button beside its move handle. The import window's thumbnail size is a count per row: a wider window grows the thumbnails. Agents with HELIOS_AGENT_WRITE=1 may still write without pairing.
- Helios moves to egui-pop 0.18.2 and egui_stack 0.30.2: a floating panel's edges resize from the left and top too, as from the right and bottom.
- Helios moves to egui-pop 0.18 (egui_stack 0.30, bus-contract 0.5 with its journal, defer and crossing contract crates, bus-kernel 0.3.1) and egui_hud 0.10 on it. A floating panel with a single tab group no longer shows a second "Close all tabs" ×. The jobs centre follows Helios's jobs through typed events: the desktop says each `helios.job.*` fact, its own or a node's, to egui-pop on `pop.job.event`, instead of renaming its facts `job.*` in egui-pop's journal. Bus point ids are checked when made, and listener ids when they register.
- Opening a raw whose embedded preview is very large (a Nikon Z6 II's 6048 px) shows its first pixels sooner: the preview is now decoded at 1/4 of its size (1512 px) instead of 1/2, a first paint about 0.9 of a 1920 x 1080 screen's fit, which the developed image replaces soon after. Raws with smaller previews are unchanged.
- Opening a raw whose embedded preview is large (a Nikon Z6 II's 6048 px) shows it sooner: the preview is decoded at 1/2, 1/4 or 1/8 of its size straight from its JPEG coefficients (DCT scaling, as libjpeg's scaled decode that darktable and Lightroom's quick previews rely on), at the smallest scale that still covers a full-screen viewport, instead of being decoded whole and then shrunk. Its colours are converted from the 8-bit pixels directly, with the same values bit for bit, without a floating-point copy first.
- The Library's grid, the import window's grid and the file picker keep their thumbnails' size when the window is resized: a wider window shows more columns, as catalogue apps do, instead of larger thumbnails. The zoom (Ctrl and the wheel, + and -, the View as menu) sets the size, and the workspace keeps it; a count per row kept by an earlier version becomes the size it gave, once.
- The title bar's start (the menu button, Helios's logo and its name) is egui-pop's frame block with Helios's logo given to it, no longer a block Helios redraws; the logo is now named for screen readers ("Helios logo").
- French translation completed for the command palette: the commands added lately (controls, window, import accounts and history, Filters panel) and their categories now read in French.
- French translation completed for the reset wizard, the task progress lines, the health check's "changed outside Helios" notice and the colour calibration module's illuminant settings: Helios is now entirely in French when French is chosen.
- French translation completed for the settings window, the import accounts and history, the connection steps and the screen correction: those pages no longer fall back to English.
- The Graph panel's chrome is drawn through the interface kit: the wires' style as the kit's drop-down (named "Wires" for screen readers), its label and the "no workspace" hint in the kit's text roles, and a node's state detail as the kit's tooltip.
- The shown photo's full-size step (its demosaic) is now kept while the photo is shown, so fitting it again, zooming or the next edit no longer demosaic it again when memory runs short; recent photos' steps stay kept within a new budget, Storage › Caches › "Kept photo states" (12.5 % of memory by default, 1 to 4 GiB). Kept states are counted once and listed among the caches, and each one let go is said on the bus as `image.state.evicted`.
- The preview the scopes and the navigator follow is now asked of one image-state service: windows asking the same preview share one render, a newer edit withdraws the older ask instead of rendering it to the end, and each step of its life (requested, computing, ready, failed, cancelled) is said on the bus as an `image.state.*` fact.
- The import window's browser switch and folder tree are drawn through the interface kit: the switch's chips and the tree's folders as the kit's selectable rows, a folder's path as the kit's tooltip, and the tree in the kit's scroll area, filling its strip beside the grid.
- The import profile editor's Into and Name choices are drawn through the interface kit: the Into folder is the kit's button with its hint as a tooltip, the layouts and name presets its selectable labels, the custom pattern its text field (named "Name", the pattern's words as its tooltip), the examples in the muted text role and a pattern that is not one in the danger tone.
- The import window's Include and Apply During Import sections are drawn through the interface kit, as the rest of the import profile editor: the kit's fold for each section, its chips for the named filters, the rating and the label, its checkboxes, its fields for the name patterns, the days and the keywords (each named after its label for screen readers), its number fields for the sizes in MB, its row buttons for "Save filter as…" and "Delete filter" (in the danger tone) and its tooltips.
- The import window's History is drawn through the interface kit: its title and empty message in the muted text role, each import's line in the body role with its details as the kit's tooltip, and Import again and Show in Library as the kit's row buttons, each still named after its import for screen readers.
- The import profile editor is drawn through the interface kit, as the rest of the import window: its title in the title role, Copy, Naming, Filter, Apply and Advanced under the kit's section titles (Copy's hint in the muted role), the example in the code role, New, Duplicate, Rename and Save as the kit's buttons, Delete in the danger tone and Done as the primary action, the name typed in the kit's field, the kit's checkboxes, radios, list and tooltips.
- The import window's Sources column is drawn by egui-pop's places panel: the same sections, each folding and saying when it is empty, each source with its line under its name (now read out as its description), its pin and its menu; an account to reconnect leads its line with a warning mark, said with its name. History's imports and an account's albums sit under their section and account as before.
- A change of the panels' layout (a panel docked, detached, moved, opened or closed, a split resized) is saved once, as soon as it is let go, and the workspace's copy of the layout follows it; nothing is saved while a panel or a splitter is still being dragged.
- While the Library is open in its own window, the main window's Library panel says so in the kit's secondary text (the theme's muted colour) instead of egui's weak text.
- The Library is now an explorer of two linked panels: Filters (search, filters, sources; no photos) and Results (the photos). Results show as thumbnails of several sizes or as a list ("View as"), kept per view in the workspace. Auto-advance is per view: a fast-forward toggle in each Results bar. The Library window shows both parts side by side.
- Library: the grid's and the filmstrip's status badges are icons now (offline, missing, changed outside, quick collection, edited, backup state, soft focus, blown highlights, crushed shadows), each tinted by its tone, named in its tooltip and said after the photo's name to screen readers. The file type (RAW) and the versions count stay short text.
- The Library's Keywords section is drawn through the interface kit: each branch as the kit's tree row (its disclosure toggle, leaves lined up with branches), its row as the kit's selectable label with the full path as the kit's tooltip, the list as a side panel section's scroll region, and the "no keyword yet" hint and the drag hint over a photo in the kit's text roles.
- The Library in its own window no longer redraws on every pass of the main window: it draws when something came in for it (thumbnails, renders, marks, a read answered). The Library and import windows ask the main window's pass on the bus (`window.main_pass`) instead of repainting it by hand.
- The Log panel is drawn through the interface kit: its warnings and errors in the kit's warning and danger tones, its Clear button as a secondary action, the "nothing to report yet" hint in the muted text role, and its lines in a new log scroll region that fills the panel and keeps the newest line in view.
- The circle, ellipse and gradient mask handles go through helios-rack, on egui_hud 0.11's handle kinds (a point, a radius, a feather, an angle, a band across a line), each with its own maths; a path's handles keep theirs behind egui_hud's code hook. Dragging, Shift, Ctrl, the wheel, a double click and Escape behave as before, one undo step per drag. A handle's hover card and edit area now cover the same 24-point target the drag does.
- The Masks panel's actions are drawn through the interface kit: "Invert", "Opacity" and "Show mask" are the kit's toggle chips, "Take out" and "Add…" its buttons, every hover text its tooltip, and the panel's notes (whose mask, an empty mask, no mask) in the muted text role.
- The command rows of Helios's own menus (the Library's context menus and the other menus it opens) are drawn as egui-pop's menu rows, the shortcut muted at the end in the menu's key font; the first-run "Coming from darktable?" notice sits on egui-pop's popover surface.
- The darkroom's Modules panel is drawn through the interface kit: its Bypass is the kit's toggle chip (a checkbox for screen readers), its rows the kit's selectable rows (a bypassed module's name muted and struck through), a macro's arrow the kit's tree toggle (named for screen readers, opened and folded with the keyboard too), its "Update to", "Interface…", "Save as workshop…" and "Publish…" the kit's row buttons, "Make macro…" its button, and its tooltips the kit's.
- Opening a raw develops its first frame sooner: the steps on the full-resolution mosaic (the source copy, rawprepare, white balance, highlights), colour calibration and the first paint's colour conversion run in row bands over every core, as darktable runs its per-pixel loops, with the same pixels bit for bit. The small renders' straight-from-the-mosaic demosaic reads its rows without a per-photosite lookup, and a module's output is no longer copied once more when it is wrapped as an image.
- On Unix, a node followed with `--node` sends its facts to the desktop over bus-bridge, on a socket next to its inspect socket: a fact reaches the desktop in well under a millisecond, the first link starts from the node's present, and a link back resumes where it left off. Windows keeps the inspect stream.
- The library's node stops as its own quit request (`helios.node.quit`): the backups, the image map, the health check, the exports, the job mirror and other jobs each stop as a named listener with its own deadline, then the library closes, always last. A listener past its deadline is cut and the quit goes on. The node says which listener runs and what each did as facts: the closing splash shows "Waiting for: exports", and the quit report (`last-quit.json`) names the node's listeners that were cut. An import's cancel is now heard as it is asked, not polled.
- Opening a photo is faster: the viewport's first image, the preview and the fitted frame now share one full-size demosaic instead of computing it up to three times (Nikon Z6 II, Fujifilm X-S10, Panasonic FZ1000 II among others). The pictures are unchanged, pixel for pixel.
- Opening a raw is faster before its first frame: building its graph no longer hashes the sensor data 4 bytes at a time (about 430 ms on a 24 MP raw, now a few tens), the decode converts the mosaic row by row and hashes the file beside it, and the embedded preview is drawn from its own thread beside the decode, scaled to 2560 pixels by a block mean before its colours are converted, its smaller previews no longer decoded too. Drawing the embedded JPEG while the raw develops follows darktable and Lightroom. The `open-timing` bench now times the first pixels apart from the first developed frame.
- The command palette no longer lists four commands twice: "Show all commands", "Toggle full screen", "Fold the end side bar" and "Fold the bottom panel" are gone in favour of the library's own Command palette, Full screen, Toggle secondary side bar and Toggle panel. The darktable keymap's Ctrl+Shift+R and Ctrl+Shift+B now run those; a script calling `workbench.palette` or `workbench.fullscreen` calls `app.palette` or `app.fullscreen`.
- Faster photo opening: the RCD and Markesteijn demosaic, the slowest step of opening a raw, now runs in small tiles on every processor core, with the same pixels as before. A render that is no longer wanted can give it up between tiles.
- The Parameters panel's sections (a macro's groups) fold under the kit's section band, keyboard and screen readers included, and remember whether they are open; the import window's "Import automatically" submenu opens like the kit's other submenus. The panel's "No parameters" line is now translated.
- The Parameters panel goes through helios-rack: egui-pop's widgets, chosen by egui_hud, draw every parameter. A text field is a compact field beside its label, a long list's summary is a chip that opens its values, a mask group's per-member lines and its operator menu (each choice with its preview) are drawn the same way as everywhere else.
- The darkroom decodes the photos next to the one it opens ahead of time: their neighbours in the Library's order are said near on the bus (`helios.photo.shown`, `helios.photo.near`, `helios.photo.hidden`), and a warmer asks the image-state router for their decoded state in the background, never while the shown photo's states compute. Opening a neighbour takes the warmed decode, or joins the one in flight; a photo that leaves is withdrawn.
- The first run's "Coming from darktable?" notice is drawn through the interface kit: its close button is the kit's icon button (its name is its tooltip), its text in the body text role, and its two answers as secondary actions.
- Opening a raw shows its first developed frame and its histogram sooner: renders at a quarter of full resolution or less (the viewport's first proxy, the 256 px preview the histogram and scopes read) no longer wait on the full demosaic. Each of their pixels is the mean of each colour's photosites under it, read straight from the mosaic, as darktable's thumbnail pipes do (its half-size and third-size X-Trans demosaic zooms). The fit and zoom still demosaic at full resolution, which the shown photo keeps held.
- The Queue panel shows the workflow level's queues: a connected node's run rows at the selected graph node, with their state, attempts and error, followed live from the node's facts. Retry, Move to top, Move to bottom and Cancel act on the node's run (`helios.workflow.retry`, `helios.workflow.prioritize`, `helios.workflow.cancel`, with `helios.workflow.pause` and `helios.workflow.resume` beside them, the same commands for agents). Long jobs that are not runs (an export, the trash, a backup) show as their promises.
- A quick collection opened in a panel of its own now has the collection's name on its tab, instead of "Results 2", and the tab follows when the collection is renamed.
- The closing splash lists every quit step in order and names the one running: the library's node told to stop and the window's disconnection are listeners of `helios.app.quit`, one per frame, and a step past its deadline is cut while the quit goes on. A quit report (finished, late, failed or left steps, possibly lost work) goes on the journal and the next start says what the last quit cut, after qubit-event-bus's `ShutdownReport` (https://github.com/qubit-ltd/rs-event-bus).
- Quitting is one request on the bus (`helios.app.quit`), asked whenever closing the main window would end Helios. Its listeners run in a declared order, each within its deadline, and one may keep Helios open with its reason (jobs running ask first, as before). A listener that fails or does not answer in time is logged and the quit goes on. The waits left on the quit path are woken by what they wait for instead of polling a clock.
- When an edit could not be saved, quitting asks with the classic three buttons, "Save" (the default, Enter), "Quit without saving" (in the danger tone) and "Cancel", instead of a list with a filter field. "Save" tries the save again, as "Retry saving" did.
- Quitting with an edit whose save failed now asks first, as a named listener of the quit request (`helios.quit.unsaved`, before the running jobs' question): "Retry saving" tries the save again (asked again if it still fails), "Quit without saving" quits and loses the edit, Cancel keeps Helios open. The closing splash's time limit and the wait for the library's node after the window are now derived from the listeners' declared deadlines plus a margin, under a hard ceiling, instead of fixed constants.
- The scopes panel draws its mode buttons and its Stops toggle with the kit (Stops is now a toggle chip, a checkbox for screen readers), its separator as the kit's divider and its empty hint in the muted role, and its words are translated (French included).
- The menus Helios opens itself (the Library's context menus) draw their separators as the kit's divider and their submenus as the kit's submenu rows, the same as the declared menus, and a row whose command does not apply says why in the kit's tooltip.
- The start and end splashes are drawn through the interface kit: the title is the kit's spinner, which names it for screen readers, the steps' marks and labels the kit's text roles (the running step in the strong role, the others muted), a step that lasts says why under its label, and "Quit now" is the kit's button.
- The Stacks panel is drawn through the interface kit: "Suggest stacks", "Accept all", "Accept the checked" and "Decline" are the kit's buttons, each group's "Show" its row button, the group's check box and image names its check box and selectable labels, the proposals their scrolling region, the hints (why a group, why its top, the images left out) its tooltips, and the panel's notes in the muted text role.
- Window ▸ Studio says "Studio layout" where it said "arrangement": "Save the Studio layout as…", and the save dialog names it so, in English and French. Window ▸ Panels starts with Open panel… (Ctrl+Shift+O), which lists every panel in the command palette and opens the one chosen where it was.
- The Library's thumbnails zoom by how many share a row: one per row fills the view, and the zoom is kept when the panel or the window is resized. The View as menu offers 8, 5, 3, 2 or 1 per row; + and -, Ctrl and the wheel step through the counts. A size kept by an older workspace is turned into the count it gave, once.
- The import window's folder tree indents each folder by the theme's indent and tells screen readers its level; the Graph panel's node states are drawn by egui-pop's graph editor in the node's title bar, in the theme's `state.*` colours, their detail as a tooltip and part of the node's description read aloud.
- Changes to the same module now amend the photo's open undo step, as in darktable: dragging the exposure several times in a row is one Ctrl+Z, and a drag after another kind of change stays its own step under its own name. Another module, an undo, a workspace change or leaving the photo seals the step, and the new Commit command (`photo.commit`) seals it by hand. A value typed into a parameter's field stays an undo step of its own. The history rebuilt after a restart keeps the same steps.
- Ctrl+Z follows the focused view. In the image, its modules, masks,
  parameters, scopes or navigator, it undoes the photo's edit; in the
  graph or the Workshops, the workspace's edits; in the Library, the
  Library's. It no longer takes whichever step is newest. With the focus
  on none of them (the menu bar), it goes to the one focused last.
  Ctrl+Shift+Z redoes in the same history.
- The edit's marks (the Modules panel's dots, the status bar's "edited"), the workspace's state after an undo or a redo, and the workshop session's record now follow the values on the application's bus (`values.changed`) instead of checking them every frame: a change made while the panels draw shows in the same frame, and one made from a window drawn apart or another thread at the next. A change made before the drawing reaches the photo before it is drawn again.
- A value written from a window drawn apart (the calibration window) now wakes the main window, and a value written while the panels draw reaches the photo in the same frame: each change to the values is said once on the application's bus (`values.changed`), and the darkroom follows it there instead of checking the values every frame.
- The Library's versions strip draws its heads as the kit's selectable rows (the current one in the kit's selected fill, each with the photo's thumbnail, number and name) and its title in the kit's body role.
- The viewport's "No image" goes through the catalogue (French: "Aucune image") and is drawn as the kit's secondary text, centred over the display as before.
- In the darkroom, the photos next to the one you are looking at are now developed ahead with their saved edits, so moving to a neighbour shows it and its histogram almost at once. Scrolling fast or flicking through photos starts no such work, and the work stops when you leave the darkroom. Agents can list what the image service keeps with `image.state.list`.
- In the darkroom, the photos next to the one you are looking at are now also rendered ahead at the size of your viewport, so moving to a neighbour draws its image at once instead of after a short render. Resizing the window or the panels renders them again once the size settles.
- Windows apart are woken through egui-pop's window-addressed wake instead of hand repaints. What comes in for the import window off the interface's thread (a scan, a card, an account read, an import of chosen photos ending) is said on the bus (`import.window.news`), whose listener is registered for the window; the Library and calibration windows are woken by name.
- Menus: View now holds what is shown (palette, activity, theme, zoom, full screen); Window holds where things are. Window ▸ Panels lists every panel, ticked while it shows: a closed one opens again where it was, a ticked one closes. Window ▸ Studio holds the areas, the saved studios (named arrangements of panels) and saving one, which leave View. A "+" at the end of each tab bar lists the closed panels that group can take.
- A panel still waiting for its content shows its title in the kit's secondary text (the theme's muted colour) instead of egui's weak text.
- The workspace's edits (network graph, macros, sub-workspaces, workshop design, name, icon, keys, tools, reset) now have their own "Workspace" history, and "Edit" holds only the photo's steps. Each is undone and redone on its own whatever order the edits were made in, and switching photos drops only the photo's steps; Ctrl+Z still undoes the newest step of the two for now.
- Zen mode (View ▸ Zen mode, Ctrl+K Z) shows the panel that matters alone, full size, wherever it is docked or detached: the focused view, else the surface a double click reaches (Compare while culling), else the centre's active tab. Any tab's menu has "Zen this panel". Escape brings the layout back exactly as it was.
- View ▸ Zen names the panel zen mode will show ("Zen: Compare" while culling or with Compare focused), from the same choice the command makes; "Zen: centre" when there is nothing to choose.

### Fixed

- Queue panel: an export batch shows again at the graph node it renders, as its promise (failed with the count of its failures, or done), now that the panel lists promises only: the batch's job names its node, as its exports do.
- The search grammar reads a Windows path as typed, quoted or not: its backslashes are no escapes (only a run of them before a `"` is, as on Windows command lines), so a `folder:` term with a Windows path selects its photos again instead of searching for a word.
- Google Photos: its connector now says it picks (`caps.picks`), as its manifest's `picker` browser declares, and a test keeps every bundled connector's reported capabilities in step with its manifest.
- A right click on a photo, an album, a folder or a keyword in the Library window (Window › Library) opens its menu in that window, at the pointer, instead of at the top left of the main window. Every menu a panel asks for now opens in the window it was asked from: a detached panel's, a focus window's or the main one.
- `photo.history` refuses a negative `from` or a `limit` below 1 with a clear reason, instead of reading the newest page as if they were absent.
- An agent's undo or redo that names no history again goes to the one holding the newest step, and is refused when that step is yours, instead of doing nothing since Ctrl+Z follows the focused view.
- Compare no longer moves the gallery's cursor or changes its selection. Moving the active photo with the arrows, rating or flagging it, keeping the best, and entering or leaving Compare leave the filmstrip where you were browsing; the marks go to Compare's active photo, which it keeps on its own.
- Compare can be left again. Escape (unless a mask path is being drawn: Escape stops the path first), C or the gallery bar's button (now a toggle that reads "Back to grid" while comparing), the new "Back to grid" button in the Compare view, closing the Compare panel or the breadcrumb's back all return to the grid the comparison was opened from; a workspace reopened on a comparison is left the same way.
- In Compare, the mouse wheel now zooms like in the image view (with the darktable pointer profile, the wheel alone zooms), and panning several photos together no longer drifts them apart (egui-pop 0.13.1).
- Escape pressed while dragging (a slider in the Settings window, a chart corner while calibrating) now cancels the drag and puts the value back, instead of closing the window; the next Escape closes it.
- A photo's full-size step is reused again when its content is already there: a reduced render reads a full-resolution render that is ready or being computed instead of growing past it and computing it again, and small images (a side under 1024 px) are no longer grown by the 64 px whole-image margin.
- Switching photo no longer clears the undo of graph edits: a change to the workspace network (a node added, removed or delegated, a macro) can still be undone on the next photo, while the previous photo's own steps stay with it.
- A drag on the curve editor, a colour wheel, the histogram or the navigator goes on to its release again: it used to stop after its first frame when a "modified" mark or a button showed up above the tool once its value moved, or when the histogram's panel turned stale under the drag (egui-pop-viewport 0.13.1).
- In the Import window, the focused list or grid of photos gets its own arrows, Home, End, Page Up, Page Down, Space and Enter before any shortcut bound to those keys for every window, and the arrows never step through the main window's Library.
- Keys pressed in the Import window (or any other window) no longer act on the main window: its arrows no longer step the library, Delete no longer removes the library's selected photos, digits and flags no longer mark them. Every default key now declares the window or panel it listens in; the Library window keeps the library's keys.
- Opening the Library no longer adds a "Workspace" undo step: the grid turning its default zoom into a thumbnail size is not a change of yours, so Ctrl+Z undoes your last change in the Library and not that. An undo or redo of the Library whose writer fails unexpectedly is refused and put back instead of leaving the undo thread stuck, which kept Helios from closing.
- Google Photos' own texts (its name, description and "Download into" setting) are translated again: its catalogues were refused because of the source setting's words.
- The Queue panel lists each export of a batch again, done or failed, at the node exported: a job that names its graph node without a promise of its own (an export inside a batch, a desktop without a node) shows as itself, as the jobs centre holds it.
- A dry run asked of a command that does not take one (from an agent, a script or the palette) is now refused before it runs, instead of running for real; before, only commands sent to a window were checked. Helios's requests (opening or closing a photo, starting an export, the Library's writes, the Stacks and Decisions answers) now use the bus's own refusal: a step that fails or takes too long always stops the request.
- A reset (Settings > Danger zone) or a catalogue restore confirmed while Helios could not quit (unsaved work, running jobs) and then cancelled no longer runs at a later, ordinary quit: cancelling that quit drops it, and a notice says nothing was reset or restored.
- Setting the library folder by command (`init.libraryFolder` with a `path`) while the first-run setup is open now closes the setup, so its Finish can no longer write the setup's own value over the folder just set.
- A render that several parts of the window share (the viewport, the preview) is no longer lost when one of them gives up: it runs until every one of them has, and a render given up is never kept as an answer, so asking again computes it again.
- The arrow keys on a focused slider or knob in the Parameters panel step its value as long as they are pressed, and no longer move the keyboard to the tab bar after the first press (egui-pop-core 0.13.2).
- A Parameters slider keeps its drag once its value changes: the drag goes on, ends as one undo step, and Escape puts the value back (egui-pop-core 0.13.3). Focusing a panel no longer focuses its first slider, so the wheel over an unfocused slider scrolls the panel; Tab enters the panel's widgets (egui-pop-api 0.13.1).
- A snapshot taken just before switching photo or closing it is no longer lost: leaving the photo saves its edit and pins the snapshot with it, and it is found again when the photo reopens.
- View state is no longer an undo step. Each Library view's zoom, sort, auto-advance, folder and album, and the workspace's import and export choices, are still kept in the workspace's files, but Edit › Undo (Ctrl+Z) never takes them back and never stops on them: after opening panels, zooming or sorting, it undoes your last real edit. An undo or redo of a workspace edit leaves the view as it is.
- Windows: an agent confined to its roots can no longer pass a path starting with a backslash (`\x`, the current drive's root) or a drive letter without its folder (`C:x`) in a command's parameters: such paths are checked against the roots, and refused.
- Windows: the photos seen in a folder (to forget the folder, or list what was seen there) are found whether their paths were recorded with `\` or `/`, and the whole tree when asked from `/`.
- Windows: photos imported from a card or a folder are recorded with Windows separators throughout, as the image map writes them; the Folders tree starts at each drive's root instead of showing a lone drive-letter row; files pasted as file links to a drive or a network share are found; importer plugins no longer record extended-length (verbatim) paths.
- Library: a folder chosen with a long path no longer stretches the Filters side bar past its edge (its chip's remove button and the section headers out of reach): the chip's text is cut in its middle, whole in its tooltip. Windows tests: the vault contract's folder keys carry the drive, the 128 MiB GPU binding test skips when a software adapter does not answer in time, and a failed run keeps its snapshot images.
- The View menu's 100% zoom entry reads "Image: actual pixels, 100 %", short like the other menu entries.

### Security

- An agent's call to a destructive command (moving photos to the trash, deleting an album, a keyword or a version, signing an account out, resetting a photo or a workspace) now waits for your yes in a confirmation naming the agent. Agents' calls with arguments that do not match the command are refused before they run.
- An agent's bridge call running a private command (a folder, a file, an account) no longer leaves that command's arguments in the journal agents and bug reports read: the call's own entry loses them, as the command's dispatch already did.
- Commands that touch folders, files, accounts, people or places are now marked private: an agent whose "Private data" switch is off in Settings › Developer › Agents is refused them, and the journal agents and bug reports read no longer records their arguments.
- The `url` library moves to 2.5.9, which fixes a stack overflow on deeply nested `blob:` URLs (RUSTSEC-2026-0592).

## [0.92.0] - 2026-11-17

### Added

- The import window's card rows and the Storage page's card rows now say whether each card an import left short of its backups is "safe to format" or "not safe to format yet", from the same list the toast and the health check read, as soon as the check that follows a backup ends.
- The display route is chosen per window: a detached viewer takes the route of the screen it is on (sRGB on a screen said to show sRGB only, `display/screens/<name>`) and follows it when moved to another screen (`display.window_screen` on the bus). The `helios.display` snapshot lists each window's screen, wish and route.
- An edited photo now shows it: a module whose parameters changed from their defaults carries a mark in the Modules panel and on its header in the Parameters panel, with a Reset that puts its parameters back (its bypass kept), and the darkroom's status bar says "Edited" or "Original", its card offering "Reset all" (the photo back to how it came) and the before and after. Each reset is one undo step; `node.reset` and `edit.resetAll` reach them from the palette and for agents.
- A photo whose edit changed it carries an "edited" badge on its thumbnail in the Library and the filmstrip; "Reset all" removes it. The vault keeps it with each edit step saved (the photo's `edited` field), so it survives a restart; photos not edited since this version show no badge until their next step.
- An export asked for now starts in the same frame and says so on the journal (`export.started`), or says why it did not (`export.refused`, with the reason: no library open); agents can wait for either. A workspace change to the network is followed by named listeners of `workspace.applied` (`library.heads`, `darkroom.network`), listed in the journal's `ran`.
- The panels that follow the photo shown (Scopes, Navigator) say when what they show is not current: from the moment another photo is selected until its data lands, and while an edit's preview renders, their content is dimmed with a busy mark in their corner and on their tab (only after a short delay, so a fast update does not flicker); a failed render dims them with a failed mark that gives the reason. The mark clears with the new data.
- vkdt's local contrast, shadows and highlights (`vkdt_llap`): a local
  Laplacian pyramid as deep as the image allows, with vkdt's ten tone curves
  (sigma, shadows, highlights, clarity). Its defaults leave the image as it
  is. The tone curves and the pyramid's reductions run on the GPU, the rest
  on the CPU; the nightly check compares it with vkdt's own render.

### Changed

- The Activity window is drawn with the same controls as the rest of Helios: its filters, buttons, progress bars, details and log frames follow the theme. A running job's bar shows its name and percentage above it.
- The Activity window draws its last parts with the theme too: dividers, the log and console lines in the code font, a failed job's state and a photo's error in the danger colour, and a small Cancel button that keeps job rows compact. With no job, it shows the empty-state picture and sentence. The empty states ("No photos yet", "No background jobs"…) and the Retry of a failed place are now in French too.
- The Calibration focus is drawn with the theme: its titles, report lines, muted hints, warnings and errors, its path and name fields, check box, buttons, profile cards and scroll areas are the theme's. The patches' table is shown under the report in the theme's grid, no longer folded away.
- What follows the image open in the darkroom (its pinned snapshots, the labels and locks its edit was saved with, the workshop session's photo) is updated once, in a declared order, when an image is opened or closed (`image.opened`, `image.closed` on the bus), instead of being compared at each pass; the workshop session now learns the photo in the same moment, not a frame later. The journal's `image.opened` and `image.closed` say which followers ran (`followed`).
- The Decisions panel is drawn through the interface kit: each decision in a card, its title in the section role, hints muted, Accept and Record in the accent, the answer form's numbers as the kit's sliders (their label inside the bar) and its drop-downs, check boxes and text fields in the kit's style, the model's confidence as the kit's progress bar. The "Accept all above" threshold is the kit's slider showing its percentage, and the answer form's sliders and the threshold now have a name for screen readers.
- Helios's own windows are on egui-pop's bus (ADR 0029): the Library, Activity and Calibration windows and the import window open as their owner's `window.open` request and close their state with their window's `window.close`, whatever closed it (its title bar, a command, Escape, the compositor, the main window closing), in the same pass. A window closed by the person brings the main window forward through `window.activate`.
- The History panel (the edit's undo steps) is where you look for it: a tab beside the Modules in the darkroom, Window > History and Ctrl+Shift+H everywhere. Each step reads as the edit it made ("Exposure +0.30 EV"), in the panel and in Edit > Undo and Redo.
- The import window's accounts are drawn with the theme: the connection and plugin consent dialogs are the theme's dialogs (titles, warnings in the warning colour, Connect and Allow as primary actions, the page's address in a read-only field), and an account's part of the Detail column uses the theme's spinner, text roles and buttons, its "Open it again" and "Copy the link" now small buttons.
- The import window's Sources column is drawn through the interface kit, as the rest of the window: its title in the same title role as the other columns, Add… and the albums' "More albums" as the kit's buttons, each panel (Favorites, History, Folders, Cards and cameras, Services) a fold under the kit's section band, an item's detail line in the meta role, its mark in a tone, hints in the kit's tooltip and empty panels in the muted role.
- The import window is drawn through the interface kit: its column titles, hints, dividers, drop-downs, check box, buttons and tooltips, Import as the window's primary action in the accent, a missing library or backup in the warning tone. A source's menu items are the kit's buttons and radio buttons.
- The import window's "Add…" and "Edit source…" wizard is drawn with the theme: its title and text in the theme's roles (descriptions muted, an account's state as small print, warnings in the warning tone), the folder and name fields are the theme's text fields, its buttons are the theme's (Next, "Add the source" and "Save the source" as the primary action), the kinds, cards and accounts are the theme's selectable rows, the profiles and "Import automatically" the theme's radio buttons, hover texts the theme's tooltips, and the steps scroll in the theme's scroll area.
- The account connection form's fields are the theme's text fields, a secret in the theme's masked field (bullets, never read out by a screen reader), and the Workshops panel's "Describe what you want" box is the theme's multi-line field: two lines tall, growing with its words up to eight lines, then scrolling; Enter still starts a new line.
- `library.changed`'s listeners (the volumes, the Library read again, the albums, the stacks) are local listeners on the interface's thread, each doing its own part inside the pass, instead of marking their place for the persistence layer to do their part afterwards. The bus's order dump marks them `local`.
- The Library's Folders, Albums, Keywords, Imports and Metadata sections fold under the theme's section band, and the folder and album set trees show the theme's disclosure marks. With the keyboard, Left folds a section or a branch and Right opens it, Space and Enter toggle it; screen readers hear whether each is open, and a volume's or a folder's toggle is named after it. What was open stays open.
- The Library is drawn with the theme: its Import, Compare and album buttons, sort menu, check boxes, facet buttons, folder, album and import rows, hints, tooltips and the Compare panel's bar are the theme's controls.
- Each Library view keeps its own search, filters, album or folder and selection: the main window's Library panel and the Library window no longer change each other, and the workspace keeps each one's scope apart. A workspace saved before opens its album or folder in the main window's panel only, so the Library window no longer opens empty with it.
- The macro interface editor is drawn with the theme: its titles, muted hints and warning, its text and number fields, check boxes, rows, buttons, drop-down, tooltips and scroll areas are the theme's. A semantic slider's range fields are named From and To, its points' fields x and y, and the parameter it drives is a drop-down named "Driven parameter".
- The Library's Metadata section is drawn through the interface kit: the photo's name or the selection's count in the section role, hints and "‹mixed›" muted, the capture details as the kit's details grid, the title, description, creator and copyright as the kit's text fields (their "‹mixed›" hint as a placeholder), the template list as the kit's drop-down, Apply and Save as template as plain buttons and Delete in the danger tone, every hover text the kit's tooltip.
- The smart album rule editor is drawn through the interface kit: the theme's dialog, title and divider, its drop-downs, text fields and buttons (Apply in the accent), each group of rules in a card and a fault in the danger tone. Escape or a click beside it still cancels, and every box keeps its name for screen readers.
- The Workshops panel's review of a run is drawn through the interface kit: the title and each photo's name in the section role, the counts muted, each photo in a card, its flags in the warning tone, a value set by hand typed in the kit's number field, Refresh, Close, Set, Decide, Accept and Revert as the kit's row buttons, every hover text the kit's tooltip; the list of photos scrolls in the kit's form height, so the workshops below stay in reach.
- The experimental Workshops panel is drawn with the theme: text in the theme's roles (group titles as section titles, versions as small print), the "Find" field is the theme's text field, buttons are the theme's (Confirm as the primary action, a row's Apply, Keep, Accept and Reject as small row buttons), the preview switch and "Make it automatic"'s choices are the theme's checkbox and radio buttons, hover texts the theme's tooltips, and the list scrolls in the theme's scroll area.

### Fixed

- Signing out of an import account, or removing it, while photos are being chosen in its service's page now cancels that choice at once (it used to run on for up to half an hour), and the import window shows the account signed out or gone in the same moment.
- The image map and the thumbnail re-check no longer look stuck in the Activity window ("Running, 0 so far" forever). Each now shows how many files it has checked, the file at hand, or what it waits on (up to date, another job, mains power, a pause). A background job that goes silent while working for five minutes is flagged in the log and in its detail.
- The cache sizes changed in Settings > Storage > Caches (the render cache's budget or share of memory, the thumbnails' cache, the thumbnails' textures) apply at once; before, they applied only at the next start. A plugin's settings changed in Settings reach the running plugin in the same way, through the one "setting changed" event every follower listens to.
- A closed Settings window no longer stays on screen frozen until another window is brought forward (GNOME under Wayland), and detached panels' windows no longer freeze while they cover the main window: when the system withholds the main window's redraw (a window it does not show gets none), Helios's event loop paints it itself, and that pass lets the closed window go and draws the detached panels.
- Commands run through the node's endpoint are checked in one place before they run. A client connecting to the endpoint can no longer run commands as `user`: that origin belongs to the desktop's own calls. A dry run of a desktop window command that takes no `dry_run` is now refused instead of running for real. `midi` and `remote:NAME` are accepted the same way by node and window commands. A refused window command is logged as refused, with its reason, not as run.
- A panel detached into a window of its own (the scopes, say) stays in its window when another photo opens, instead of coming back as a tab. On Wayland, a panel's tab dragged from the main window and let go over a detached window now joins that window's tabs.
- A panel detached into its own window keeps the width it is given: it no longer jumps back and forth during and after a resize (GNOME on Wayland). A floating palette can be widened from its left edge and made taller from its top edge, as from the others.
- A lost GPU, or a module that fell back to the CPU, is always told: a long burst of rendering work between two redraws no longer pushes the notice out unread, and its arrival redraws the window at once.
- Files and folders dropped on any Helios window, not only the main one (a focus window such as the Library's, a detached panel's window, the import window), open the import window on them; before, a drop outside the main window was lost. While files hover a window, it shows whether something takes them.
- An undo that takes away the sub-workspace shown now leaves it in the same frame, and the Library's import sessions are read again when an import is recorded (any client's) instead of every 10 seconds, so an idle desktop no longer asks the node for them in the interface's thread.
- A health finding's fix that takes a while (it finishes on a later frame) no longer has its re-check run before it ends: the checks run again once the fix's command is done, and the Health page shows the new answer by itself. Each module's health checks now answer one collect point, `health.report`.
- Opening another photo in the darkroom saves the edit of the photo open first, whichever way the photo is opened. When that save fails (the library is busy or refuses it), the photo stays open with its edit and a message says why, instead of switching and leaving the edit unsaved.
- A memory card short of its backups is followed again after an import that ends as a line (a host running it by hand): the end keeps the cards the import read, so the card is said safe to format once a backup ends.
- Every import now ends the same way, whichever way it ran (a folder or a card, photos chosen in an online service's page, the background node): its end passes once through the `import.ended` (or `import.failed`) listeners, in a declared order, on Helios's one bus (undo step, backups, Library fill, Log, toast, session, selection). Photos chosen in an online service's page now take their camera's default look, and their batches end with one undo step and one backup.
- An import session counts photos as the Library does, a RAW+JPEG pair once, in the Library's Imports section and the import window's History; it is named by the card or folder picked, not by its first file and "(+5)". The import window's History lists an import as soon as it ends.
- The Library is read again once per change: an import or an undo used to read it twice (the import's end and the vault's own event each asked), and the photos an import brought are now selected in the frame they appear, not a frame later. What changed in the library (photos put in or taken out, where their copies are, capture times, stacks) passes once through the `library.changed` listeners (volumes, Library, albums, stacks), in a declared order, on Helios's one bus; `library.filled` follows once the Library shows it. The albums are no longer compared every frame.
- Each Library view (the main panel and the Library window) keeps its own cursor: the Metadata section, the versions strip and the commands that act on the photo under the cursor follow the view's own photo, never the other view's. Text typed in one view's Metadata fields is kept while the other view shows another selection.
- Photos and keywords can be dragged between windows: photos dragged from the main window's grid onto an album or the quick collection of the Library window go in, and a keyword dragged onto a photo there tags it (on Wayland too).
- The colour label, pick and reject buttons of the Library say their keys again in their tooltips ("Red label (6)", "Flag as pick (P)"), a key you rebound included: the buttons' new built-in tooltips had replaced them with the bare name.
- A monitor unplugged while no Helios window moves or changes scale is now noticed within a few seconds (Helios re-reads the monitors every 3 seconds while one of its windows has the focus or more than one screen is connected), so a window left on it is moved back without waiting for an event. An idle Helios still repaints nothing.
- A monitor unplugged while Helios runs (X11, Windows) no longer leaves windows off-screen: the main window and the import and settings windows on it move onto a screen left, and a detached panel's window on it docks back. On Wayland, where Helios never knows a window's position, nothing moves.
- A dialog, a menu or a decision asked from a panel (a Decisions card's Accept, a context menu, a confirmation) is now answered in the frame it is asked in, and the toast of a snapshot restored from the History panel shows at once, instead of waiting for the next input to draw them.
- The commands plugins bring are now in the app: reading an image's metadata through plugins (`metadata.read`), the camera commands (`device.list`, `device.info`, `device.capture`, `device.download`) and the commands a plugin contributes, such as ExifTool's version, can be run from the palette, menus and agents, each still held to the capabilities the plugin was granted. A plugin slow to start no longer holds up calls to the other plugins, nor the Settings > Plugins page.
- Quitting stops each background job as a named step on the closing screen, within its own deadline, then closes the library. When the system ends Helios (logout, shutdown, `kill`), the quit now has time to close the library; if it still ends with the library open, the next start reports an unclean end instead of a clean one.
- The "Quit Helios? N jobs are running" question is asked by the main window's close itself, whatever closes it: Quit, Ctrl+W, the window's own close button or the system's close. A close the question holds back leaves every window open: closing the main window from its own title bar while jobs ran used to close the other windows before asking.
- The scopes fill their panel at any size: the histogram no longer stops growing past 600 points when its dock window is enlarged, and the waveform and the RGB parade are computed at the panel's size in pixels and drawn sharp, instead of a small picture stretched until it turned blocky. While a resize drag is held the picture keeps its last size, and it is computed again once the drag ends.
- Closing the Settings app in its own window no longer leaves a black window without decorations behind: the window and the app close in one step, and the window draws its last page until the system takes it away.
- Closing the Settings in their own window (Health check included) can no longer leave a window behind without a word: egui-pop closes every application window one way, and its paint guard now watches each window, not only the main one. A window that paints nothing says which it is in the log, once, and shows a page with a Close button; a closed window the system still shows is hidden. The first-user journey closes the Settings' Health check window and checks the main window is left alone; the `settings-close` bench job closes it by every way, on labwc or mutter.
- A save that fails slowly (a busy library, a slow or stuck disk) no longer lets the darkroom switch to another photo: the photo stays open with its edit and its undo history, and Helios says the edit was not saved. Any failure of a listener asked whether a switch may go on (an error, a crash, an answer past its deadline) now refuses the switch.
- `gui.snapshot` by name waits for its target: asked while the region is not drawn yet (the darkroom entered a frame after the photo opened), the picture is taken from the first frame that draws it, and fails as not shown only after 3 seconds. The first-user journey pictures the image region in one ask.
- A backup that runs when a disk is plugged in now starts once Helios has checked where the photos' copies are: plugging the library disk back in while the backup disk is there backs its photos up at once, instead of skipping them as still offline. The import window's cards, the Storage page and the health check hear a disk come or go through the same ordered event.
- A window kept on a monitor that is no longer plugged in (X11, Windows) opens on a screen left: Helios now tells egui-pop the screens, read at start and again when a window's scale changes or a window moves, by their names so a monitor plugged in again is recognised. The main window, detached panels and the import and settings windows are all brought back. On Wayland, where Helios never knows a window's position, nothing moves.
- On Wayland, the main window and detached panel windows open again at the size they had, maximised or full screen when they were; on X11 and Windows, a detached panel comes back where it was. Dragging a panel tab out of the main window on Wayland now outlines the detached windows that can take it.
- The graph editor and the Workshops panel now follow a workspace change (an edit, an undo, a redo) at once, even while hidden, and agents can wait for `workspace.applied` on the journal, which says what changed.

## [0.91.0] - 2026-11-15

### Added

- The Activity focus takes on more of the old jobs centre: each job's detail shows its console (the lines the job wrote), Cancel works on jobs relayed from a connected node, and a batch or a trash job offers "Show in Library" on exactly its photos (`library.show`). The headless `helios-node` lists its own jobs as promises too, an import by rule counted once. The desktop's end-of-job notifications and the agents' `helios.jobs` snapshot no longer read the jobs centre.
- AI calls have limits per provider in `ai.toml` (`[limits.providers.<id>]`: calls at once, calls per minute): a call over them waits instead of failing, and a local runtime runs one vision call at a time by default. A run may make at most `limits.run_remote_calls` remote calls (500). Agents check a run's model nodes before it starts with `helios_ai_check`: what nothing can serve, and which images would leave the machine and to whom.
- Import profiles are kept by the node: agents and scripts list, read, save and remove them (`import.profiles.*`), `library.import` takes a `profile` beside its options, and automatic imports use the profile their source points at. The profile editor offers only what the selected source can do: no copy-or-add choice for a source that is always copied, only the names it can give.
- The Library has a Keywords section: keywords written with `|` levels (`Animals|Dog`) as a tree, each branch with how many photos carry it. A click shows a branch's photos, with the other filters. Drag a keyword onto a photo to tag it, or photos onto a keyword; its menu adds it to or removes it from the selection. Rename a branch, or merge it into another (its menu, or drop it on the other), on every photo at once: one step Undo takes back.
- The Library has a Metadata section: the capture details of the photo under the cursor (camera, lens, exposure, date), and the title, description, creator, copyright, rating, colour labels, flag and keywords of the whole selection. A field the photos share shows its value, else ‹mixed›; a value typed is set on every selected photo, the others kept. Each edit is one step Undo takes back. Templates keep a set of fields and keywords to apply to a selection.
- RAW+JPEG pairs become one photo: "Pair RAW+JPEG Files" (Library context menu) makes each RAW and JPEG of one shot among the selection one photo, the JPEG its camera file, or pairs two photos as they are. The RAW keeps its marks where both have one (the conflicts are said), labels, tags and albums are merged. "Unpair Files" splits them again. One undo step each. The health check offers to pair the photos imported as two.

### Changed

- Import window: a photo the Library holds already shows a check icon in the top right corner of its thumbnail, whether or not "New only" is on; a photo on a volume that is not plugged in shows a plug icon there, and a RAW and its JPEG show a short "R+J" chip in the bottom right corner. Each one's name is its tooltip and is said with the photo's name to screen readers.
- Import window: the grid and the Import count preview the import profile's filter. A photo the filter skips is dimmed with a funnel icon (its tooltip says why) and left out of the count, so "Import N" is what the import brings in. Picking another profile or editing its filter updates them at once.

### Fixed

- The Activity window can be opened when no background task runs: the status bar always shows a quiet Activity icon that opens it on the history, and View › Activity… (Ctrl+Shift+J) does too.
- A window that goes empty or black now says why in helios.log: one line for each change of place and the places restored at start, the Settings app and the setup wizard opening and closing, the first-run check and the required step it misses, `health.fix` with its finding and command, and the pairing's result. A darkroom left open on an image that has since left the Library (removed, or a JPEG paired into its RAW's photo) is no longer restored: the window goes back to the Library and says so.
- The health check no longer calls a new library without a catalogue snapshot a problem: it says the first is taken a few minutes after Helios starts and offers "Snapshot the catalogue now". Snapshots none of which is verified yet are a warning with the same fix.
- The health check no longer warns that a source plugin no account uses yet (Google Photos on a fresh install) waits for a permission: it says the plugin is not used yet. Once an account uses it without its permission, the warning offers "Allow" with the permission named.
- Importing a card or folder with RAW+JPEG pairs makes one photo per pair, as the import window shows them: the JPEG becomes the raw's camera file in the same undo step, so the Library no longer counts each pair twice and the health check has no pairs left to offer. Imported again, a pair's JPEG stays its raw's file. The import window's History lists the folder of files chosen one by one, not each file.
- Library: clicking an import session under Imports shows its photos again, instead of failing with "the rules must be a group".
- Import window: pressing Import again while those photos are being imported no longer starts a second import. The button waits for the running import to end, and its tooltip points to the import's line and to Activity. Two imports of the same raws ending at once no longer give a photo its camera's default look twice, which showed it as two versions.
- The Library no longer looks empty when it is limited: the album, folder, import or set it shows is a removable chip under the search, with "All photos" beside it. When nothing is left to show, it says why ("This album is empty", "No photo matches") with the way out ("Show all photos", "Clear the search"). A workspace kept on an empty or deleted album opens on that hint instead of an empty grid.
- The first-run wizard offers the library folder in the platform's own Pictures folder: the Pictures known folder on Windows (moved to OneDrive included), the XDG pictures folder on Linux, ~/Pictures on macOS. It no longer trusts a HOME variable written for another system.
- The Library's marks bar says what its buttons do: each colour label, pick and reject shows a tooltip with its name and the keys bound to it now ("Red label (6)", "Flag as pick (P)", "Reject (X)"). Menu entries no longer show a command's notes: "Storage…", "Copy Files", "Copy Image as PNG", "Paste Files or Image", "Run Workshop on Selection…". Tests now fail on a clickable control without a clear name and on a menu entry reading as notes.
- A Google account signed in twice as one address is merged once at start: the account used last stays, the saved sources become one (with the most recent profile and choices), the photos imported through the other keep their origin in the import history, and the extra account's keyring secret is deleted. The Log panel says so. Any connector taking one source per account gets the same.
- The node's warnings and errors are now written to its log file (`.helios/NAME.node.log`), with their time and source, at the `info` level by default (`HELIOS_LOG_LEVEL` sets another); a command the node refuses is said there too. They were dropped before. The `helios` and `helios-mcp` tools print their warnings on standard error.
- The Storage page no longer blanks while it refreshes: it keeps its rows, marked "Refreshing…", until the new ones come. A service account signed in to twice shows as one storage row, with the import sources using it. A connector whose source is the account itself (Google Photos) takes one source per account: the Add wizard and `import.sources.add` refuse a second one, also on another account signed in as the same address, and offer to open the source already there.
- Settings › Storage no longer waits for its values: its labels and its volume list show at once, from what was last read, and the cache sizes and the volumes' space, photos and state are read in the background and fill in as they come. The values are kept between visits and read again on their own (cache sizes every few seconds, volumes when a disk comes or goes and now and then), never blanking the page.
- When the main window draws nothing for two seconds, Helios now logs why (screen, places, layout) and shows a "Nothing to show here" page with "Reset the layout" and "Back to the start", instead of staying black.

## [0.90.0] - 2026-11-14

### Added

- Cards and disks are recognised on macOS and Windows too: Helios lists the mounted volumes with their identity (the volume UUID on macOS, the filesystem's serial number on Windows), so a card's saved import choices and its automatic import follow it there as on Linux. A FAT or exFAT card has the same identity on Windows and Linux.
- The Library in a window of its own: Window › Library (Ctrl+Alt+1) opens it, or brings it to the front. It is the same Library as the main window's (folders, albums, filters, grid, marks, versions, stacks): a photo selected there is the one commands act on, and a mark made there shows in both. Export and copying files work from it too. The Library and Activity windows open again at the next start, where they were.

### Changed

- Every background job now shows in the Activity focus: exports, the trash, backups, catalogue snapshots, calibrations, workshop runs and the capture and focus passes, beside imports, each with its progress bar (or none when it cannot say), its per-file outcome, and Cancel where it can stop. The image map and the thumbnail re-check show as ongoing work the status bar does not count. A finished job links to its result: "Open folder" for an export, a backup or a snapshot; "Show in Library" opens an import's photos; "Import history" opens the import window.
- Undo and redo of library steps no longer freeze the window while the library is busy: the step moves at once, the status bar says "Undoing…" until the library answers, a second Ctrl+Z queues behind the first, and a refused step comes back with a toast saying why. The Calibration window likewise waits off the frame, saying it is waiting for the library, and shows each answer as it lands.
- Helios's window now opens at once on its start splash: opening the library, reading the plugins and building the interface run while the splash shows them, each ticked as it ends, instead of before the window appears.
- The import window's Sources column has one "Add…" button instead of "Choose a folder…" and "Add a source…". Its wizard lists the connectors installed, asks what the one chosen needs (a folder, a card, an account sign-in), then which import profile to use (Everyday preselected, "Customise…" opens the profile editor), with automatic import when offered. Agents add the same source with `import.sources.add`.

### Fixed

- `helios import` waits for the import and prints its report again (its progress on the terminal), exiting non-zero when it fails; `--no-wait` returns the promise at once. `helios run` waits likewise for a command answering with a promise. A closed output (a pipe whose reader is gone) no longer makes `helios` or `helios-gui --version` panic.

## [0.89.0] - 2026-11-14

### Added

- The Activity focus: every background job (imports, the trash, exports, whoever started them: you, an agent, the command line) in one window, as two panels. Jobs lists them, running first, with a progress bar when the job says how far it is, filters by kind and state, and "Clear finished". Job detail shows the selected job's source, times, time left, current file, per-file outcome, log, and Cancel, Retry or "Show in Library". A click on the status bar's job opens it on that job; View › Activity and Ctrl+Shift+J too.
- The headless node (`helios-node --vault`) runs the saved sources' automatic imports with no window: a card plugged in and new files in a watched folder are imported with the source's choices and the same safeguards; a batch held (paused, a first run not confirmed, above the limits) is said, not imported. The import history records automatic imports as `auto:<source>`.
- Automatic imports ask before surprising you: a source's first automatic import opens the import window on it, where Import confirms it; more photos or gigabytes than Settings > Library > Automatic imports allows become a toast that opens the window; and one switch (Settings, quick settings or the "Pause automatic imports" command) pauses them all.
- An agent's command batch is one step of the library's history: the window commands it runs (rotations, removals, album changes) are listed as "Agent: 3 commands", one undo takes them all back and one redo puts them again. A batch stopped by a failed step keeps one step for what ran; a batch that changed nothing undoable leaves none.
- Helios now shows a splash as it starts and as it closes: its mark, its version, a spinner and one line per step (opening the library, reading the plugins, building the interface, reading the library; saving your changes, stopping background jobs, closing the library), each ticked when done. A step that lasts says why, and at the end "Quit now" leaves it when that is safe.
- The camera look's tone half has its own Amount slider, which blends the fitted tone and chroma curves toward none, one undoable step per drag. The Camera look header gains "Compare with the camera's JPEG": the before and after split shows the raw's embedded JPEG left of the split and the render right of it, as a view that is never an edit step. A photo with no embedded JPEG says so.
- Camera look from several photos and per camera: "Fit a camera look from the selection" (the Library's menu) fits one look from photos of one camera as a job with its progress, refuses a selection of several cameras with the reason, and writes the look into each photo as one undoable step. The Camera look header saves the open photo's look as the camera's default, says when that default is in use, and clears it.
- Camera look at import: raws of a camera with a default camera look are imported with it, as their first version, undone with the import. The import window's Choices show "Apply the camera's default look", on by default, when the library keeps one. The Camera look header has a Presets list whose "Camera look" puts the camera's default look on, or fits one to the camera's JPEG when the camera has none, as one undoable step.
- Several commands in one call: `command.batch` on a node's endpoints, `helios_command_batch` in `helios-mcp` (compact mode too) and `helios batch-run` in the CLI. Each step gets its own result in order; the first failed step stops the rest unless `stop_on_error` is false. Not atomic, at most 256 steps, and a step's `request_id` is applied once.
- A first-run setup: on the first launch, and whenever a required step is not done, the Settings app's wizard asks for the library folder (a suggested Pictures/Helios, "Choose…", checked writable with room left). "Set up Helios…" in the Helios menu opens it again. The import window asks for the folder first, then opens; left, it says why it cannot import. Health also warns when the folder is missing or read-only. Agents fill steps with `init.set`.
- The health check warns when no library folder is chosen (the folder imports copy photos into), with a "Choose a folder…" fix that asks for one through the folder chooser. Agents can set it with `library.chooseFolder` and a `path`.
- Each health check runs when its declaration says: every few minutes or daily, and at once when a disk comes or goes for those that ask. A run of some checks keeps the others' findings. Help > Health check groups the findings by the module or plugin whose check found them. Plugins declare `every_minutes` and `on` in `[[health]]`.
- `helios run` chains commands: steps between `--` or a script (`--file`, `-` for the standard input), run in order as one batch, one line per step (`--json`: one JSON object each). The first failed step stops the rest unless `--keep-going`; exit 1 when a step failed, 4 when the outcome is unknown. Each step is keyed after `--request-id`, so the same chain run again applies a step once.
- A memory card is known by its volume in the import window's Favorites and History too: pinned or imported from at one mount point, it is the same single item when mounted elsewhere, with its last import, and "Import again" reads it where it is now. Another card mounted at the same path is another source. A copy import notes the card's files on the card's volume, so they are "already seen" wherever the card is mounted next.
- A saved import source keeps a filter and the tags its photos get. Include picks the files taken (raw, JPEG, video, other; name patterns; a day range; a size range; new photos only), and a filter saved by name is picked again on any source. Apply During Import gives every photo imported keywords, a rating and a colour label. Manual and automatic imports both use them, and the import history records them.
- The import history records imports from a connector's source too: the photos picked in Google Photos are listed under History in the import window, with the account's name, who asked and what came in. Such an import runs again from its source in the window, where photos are picked anew.
- Modules declare the setup steps they need first (the library folder to begin with), with what each fills, when it is done and what it comes after; import requires the library folder. Agents read them on the node with `init.steps` and `init.status`, which says what each module still misses.
- Duplicate in the Library: Ctrl+' (Lightroom's virtual copy), Ctrl+D with the darktable keys, or the grid's context menu make a new version of the selected photos from their current edit, beside the others; "Duplicate Original" (Ctrl+Shift+D with the darktable keys) starts from no edit. The grid counts each photo's versions in a badge. Through the node's new `library.images.duplicate` and `library.versions.heads`.
- The Library lists every import in a new Imports section; a click shows that import's photos, with the other filters, nothing copied or moved. Smart albums take "import session" and "import date" rules. When an import you start ends, the Library shows it with its photos selected (setting "After an import, show it in the Library", on by default; never for automatic imports, and while you edit, its notice offers it). The import window's history offers "Show in Library", and Edit › Run Workshop… runs on the Library's selection.
- The Library groups the selected photos into a stack (Group into Stack, Ctrl+G), merging the stacks they are in, ungroups them (Unstack, Ctrl+Shift+G) and puts a photo on top of its stack (Move to Top of Stack), from the grid's context menu too. Each is a step that Undo takes back. Switching or removing a version inside a command batch is now part of the batch's single undo step.
- "Remove from Library" takes the selected photos out of the Library (Delete in the grid, as Lightroom and darktable, or the grid's context menu): their flag only, files, marks and edits kept, and Ctrl+Z puts them back. Through the node's new `library.images.remove`, which answers the step; `vault.library_changed` is announced, so every reader of the library refreshes. Command `library.remove`.
- Rotate in the Library: Ctrl+[ and Ctrl+] (as Lightroom and darktable), or the grid's context menu, turn the selected photos a quarter left or right, and "Reset Rotation" turns them back. The grid, filmstrip and Compare show them turned, thumbnails without decoding again; Ctrl+Z turns them back. Through the node's new `library.images.rotate`; commands `library.rotateLeft`, `library.rotateRight`, `library.resetRotation`.
- The Library selects none (Ctrl+Shift+A), inverts the selection (Ctrl+I, as darktable: the import-cull-dedupe template no longer takes Ctrl+I for its import, which stays on Ctrl+Shift+I) and selects the photos similar to the selected ones, taken the same day or in the same stack. A photo's marks (rating, colour labels, tags, title) are copied and pasted onto the selection, merged or overwriting, as darktable's metadata copy: `library.select.*` and `library.marks.copy`, `library.marks.paste`.
- "Move to Trash…" (Ctrl+Alt+Shift+Delete) and "Delete Rejected…" (Ctrl+Backspace), as in Lightroom, in the grid's context menu: the photos' files go to the system trash after a question naming the count and the place. A journaled job records each file's outcome and can be resumed. Files on a memory card or a backup volume are never touched, with the reason said. The photos leave the Library; the system trash restores them, Undo does not.
- The Library shows the versions of the photo under the cursor in a strip, each with its number, the current one highlighted; a click makes another one current, the one the darkroom opens. "Remove Version…" removes a copy after a question, and Undo brings it back.
- `helios-mcp` caps waits and batches: a `timeout_ms` over 10 minutes and a batch over 256 steps are refused with a clear error. An image in an answer over 2048 px on its long edge or 5 MiB is left out with a note saying why. A node's endpoints serve at most 64 connections at once and answer one more with "too many connections".
- `helios-mcp` caps what agents send and get: a request is at most 1 MiB and a `limit` at most 1,000 items, refused past that with a clear error. An answer's lists and text are cut to 1,000 items and 8 MiB with a "truncated, N more" note, never silently. Text from photos' metadata or files (titles, tags, camera strings, paths) is marked in the answer as untrusted data, never instructions.
- `helios-mcp --tools compact` lists only the generic command pair (`helios_commands_list`, `helios_command_run`) and the sandbox pair: four tools instead of about a hundred, for agents with a short context. Every command stays reachable through `helios_command_run`.
- `helios-mcp --tools generated`: one MCP tool per command of the registry (`helios_cmd_<id>`), generated from it, with the command's params schema as its input schema and `readOnlyHint` as an annotation, beside the five compact tools. A call is checked against the schema, then runs as `helios_command_run` would, with the same caps, roots and request key. `full` stays the default.
- Agents on `helios-mcp` can be confined to folders: `--read-root DIR` (repeatable) and `--write-root DIR` refuse any path a tool is given outside them, before anything reaches a node. Links leading out of a root, `..` and relative paths are refused, and the refusal names the roots granted. Without a root the server works as before.
- New node commands `calibrate.offer` and `calibrate.open` (a photo's calibration header and its camera's default profile on first open) and `library.storage.get` (the backup strategy and the known disks). The desktop now opens a photo's calibration and copies catalogue snapshots to the backup disks through them.
- New node commands `storage.volumes`, `storage.statuses`, `storage.volume.save`, `storage.volume.mark`, `storage.strategy.set` and `storage.card.safety`. The Storage page, the backup badges and the "safe to format" check now go through them off the frame, and a catalogue snapshot taken by hand no longer freezes the window while another writer holds the catalogue.
- New read-only node commands `library.version.get`, `export.plan`, `import.known` and `import.recorded`. An export is now planned off the frame, so starting one no longer freezes the window while another writer holds the catalogue; exports, the Compare panel's head renders and the import window's "in your Library" prefilter and offline listings read through the node instead of the catalogue directly.
- New node commands `workshop.photo`, `workshop.version.add`, `workshop.book.get`/`.set` and `workshop.record.get`/`.set`: workshop runs and their review read and write the library through the node. The image map's job and the thumbnail re-check now run as the node's jobs, stopped before the catalogue closes.
- Promises on the node: a long command can answer at once with a handle to its result to come, kept in the library so it survives a restart. `promises.get`, `promises.list`, `promises.wait` (answers when it settles or at a timeout), `promises.cancel` and `promises.retry`, with the events `promise.progress` and `promise.done`. A promise cut by a crash is resumed or failed `interrupted`, never left running.
- A request sent to a node whose answer never came is now reported as "outcome unknown" instead of "cannot reach the node": the connection closed after the request left, so it may have been applied. `helios` exits with code 4, the MCP tools' error starts with "outcome unknown", and a node client answers the call -32008. Read the state before sending it again; never resend a change blindly.
- A change sent to a node may carry a request id (`_meta.request_id`). Sent again with the same id, as after an "outcome unknown", the node applies it once and answers the first result marked `already_applied`. The MCP tools that change something and `helios run` / `helios control` send one (`request_id`, `--request-id`), named after an outcome unknown. A node keeps up to 1,000 ids, for 10 minutes each.
- Import from a service's albums: an account whose service lets Helios list its albums shows them under it in the import window's Services panel, page by page ("More albums"). Clicking an album selects it as the source: its photos fill the middle, "in your Library" marked, and Import copies the ones ticked with the account's choices, the history naming the album. Google Photos lists none: its API no longer lets an application read the albums.

### Changed

- A copy import run again, a resumed card import say, no longer reads the files it already copied: the card's file is noted in the image map once read, and an unchanged file (same place, size and time) already in the Library is left out without a read. A file changed since, or a photo taken out of the Library, is read and copied again.
- The desktop's albums, album sets, smart albums and quick collection are read and changed through its node, off the frame, each change still one undo step. The node gains `library.albums.list` and `library.albums.edit`, whose answer carries what the change did, for any client that keeps an undo history.
- The steps of the edit shown and its snapshots are written through the desktop's node, off the frame: a library held by another writer no longer stalls the darkroom while a slider moves. The node gains `library.edit.add` (a step of an edit session kept by its client) `library.snapshots.get` / `.set` and `library.changes.apply` (the library's undo and redo); `library.edit.head` answers the whole version.
- The desktop's library grid reads through its own node, off the window's thread: its photos through a cursor and a read cache kept true by the vault's events, the search filter's photos and facet counts through the node too, shown at a coming frame. A sort, a refill or a search no longer stalls a frame. New node reads: `library.facets`, `library.changed.list`, and photos' locations on `cursor.window` and `library.fields.get`.
- The desktop's Library filter history, its Folders counts and its workshop sessions' records are read and written through its node, off the frame: a vault busy with another writer no longer stalls the window. The node gains `library.documents.get`/`.set`, `library.folders` and `library.workshop.sessions.list`/`.set` for any client.
- The desktop's stacks and stack proposals go through its node: the Stacks panel's proposals, answers and the stacks shown are read and written with the node's `library.stacks.*` commands, read off the UI thread, so a busy library no longer holds a frame. The node also accepts calls made from MIDI and remote controls.
- The first-run setup is a focus screen: it fills the main window, with nothing else to see but the title bar, even when the Settings app opens in a window of its own. When it ends, the library comes back. A partial run, such as the import window asking for the library folder, lists only its own steps.
- The Google Photos source is simpler: the account shows once (one row under Services, one header line with a menu: Reconnect, Use another account…, Manage accounts…), and its screen has one button per state: Choose photos in Google Photos…, then Choose more photos…. While Google's page is open a status line with Cancel replaces the dialog. Errors say what happened in one sentence, with one action. The connector no longer asks for a library folder: Into in the Choices column decides.
- Photos chosen in Google Photos no longer import as soon as you press Done there. They fill the import window's ordinary grid in the middle, with Google's small previews and "in your Library" on the ones you have. Connecting, Choose photos and Choose more… stay in the Detail column on the right. No folder is asked: Import downloads them into Download into, pre-filled as Pictures/Google Photos/<account> in Parameters.
- `helios import` hands the import to the node and answers at once with a promise: the import goes on in the background and survives a restart, picking up where it stopped. `--wait` waits for its outcome as before, and `--new` imports only what the library does not know. Agents start the same import with `library.import {source, rule}` and wait with `promises.wait`.
- Photos chosen in Google Photos are imported in the background like a card's: Import answers at once, the import window shows the download's progress photo by photo and its outcome (with Cancel and Retry), the status bar follows it, and the window may be closed while it runs. A rate limit or an expired download address is waited out and the import goes on; photos chosen again later skip those already imported.
- Import options become import profiles. The import window shows the profile in use and what it does in one line ("Copied into Library/2026/2026-11-14, original names, duplicates skipped"); "Everyday" is the built-in default. "Manage profiles…" opens an editor: new, duplicate, rename, delete, default per connector, and every option grouped with a live example. Sources point at a profile; old presets and named filters are migrated once.
- The import window's sources are now in collapsible panels, as in Lightroom: Favourites, History, Folders, Cards and cameras, Services. Every source shows the same way (an icon, its name, one line such as its path, last import or account), and a pin adds it to Favourites. One source is imported at a time: a click selects it, highlighted, and the photos and the detail on the right follow it.
- The import window reads as three zones: the sources on the left, their photos in the middle, the selected source's detail on the right. The detail shows the choices every source shares on top (duplicates, darktable edits), then that source's own section under its name: its account and "Choose photos" for Google Photos (no longer in the middle), copy or add, where copies go and how they are named, and the connector's own parameters.
- The import window no longer waits for its import: Import hands it to the background and the window shows its progress, with Cancel, then its outcome, and may be closed while it runs. The status bar shows the tasks running ("Importing 120/412") and a warning badge when one fails; a click opens the import window. Import again works the same way.
- The calibration and camera look headers go through the node: a profile chosen, a camera look fitted or the camera's default put on no longer hold the window while the library is busy, and the result shows a moment later. A workshop's dry run and its review actions run in the background too. New node read `look.camera.default`; calibration writes answer their `changes`, and `look.camera.fit` can be cancelled.

### Fixed

- The AI tools no longer crash the node on bad input: `helios_ai_prompts_set` refuses a `prompt` that is not an object, and `helios_ai_local_pull` refuses a `size_mib` above 4 TiB, each with a clear error.
- A camera look no longer clips bright, saturated colours such as blue skies and flowers. Its tone step now brings an out-of-range pixel back under white by desaturating it toward its own brightness, keeping its hue, instead of clipping its strongest channel. Such shots are no longer refused for clipping highlights, and the preview and the export render them the same way. Looks fitted from now on record fitter version 3.
- A dialog opened in the import window (a confirmation, a form) is cancelled when that window closes, instead of coming up again over the main window. Storage… or the health check asked from the import window, with the Settings shown over the main window, now brings the main window to the front instead of opening the page behind the import window.
- Helios's own messages now reach its log file (`helios.log` in the state folder): every notice the window shows, how each picking and account connection ended, and the failures that only reached the terminal. The file is opened as Helios starts, so what it says before the window opens is kept too. docs/gui.md says where the file is and what it holds.
- The import window's grid, its count and its Import button now always show the source selected in the Sources column. Clicking another source no longer leaves the previous source's photos in the middle, whether that source was still being read or already read through.
- A library refresh after a scan or an import is again one cursor refresh and one read of what changed. Reading the cursor's order through the node had asked the store once per 500 photos; a `cursor.window` that asks no field now answers from the cursor's snapshot, without a store query.
- A vault on disk reads through connections of its own beside its single writer: with many clients on one node, reading an image, its edit, its fields or the stacks no longer waits behind imports and saves.
- Closing Helios no longer leaves a black window on screen for seconds. The quit's own work takes a few dozen milliseconds, but the window toolkit only left its event loop at the next window event; Helios now finishes the quit without waiting for it, so the window and the process go at once.
- A photo copied from a card is read from its Library copy again: export, culling, metadata reads, thumbnails, the darkroom and camera calibration no longer open the card's file (noted since a resumed copy import skips what it copied), which may be unplugged or wiped. The card's file is read only when the Library copy is gone; with neither, the photo is said missing.
- A number setting with a wide range, such as Files seen kept (up to 100 000 000 files) or Missing files kept (up to 3 650 days), is typed in a field with its unit and small up and down arrows instead of a slider where one pixel was thousands of files. The arrow keys and the wheel step it; a value out of range or not a whole number is refused with its reason. Settings with a short range keep their slider.
- The Settings window, opened as a window of its own, draws Helios's menu bar, as the main and import windows do: the menu button, the logo and the name, then Helios, File, Edit, View, Window and Help. Its commands run in the Settings window, and those that act on the main window (Export…, Copy files) are greyed there.
- Library thumbnails of phone photos (a Pixel's Ultra HDR or Motion Photo JPEG, say) show the photo in colour again: the thumbnail read took the grey gain map stored beside the picture, which showed the photo in black and white, or as a blank white cell. Colour streams are now read before grey ones, and the grey thumbnails already cached for such files are read again.
- A notice raised by what the import window asked (Import with no library open, a folder that cannot be forgotten, Storage… failing) now shows in the import window instead of the main window.
- The `window-audit` and `import-close` bench probes wait for the main window to be listed before opening the import window. The agent socket can answer before the main window is mapped; the probe then took the main window for the import window and closed it with the compositor, so `close-with-picker` failed while the import window itself behaved.

## [0.88.0] - 2026-11-13

### Added

- Colour chart calibration measures raw shots: `calibrate.chart` (the `helios_calibrate_chart` tool, `helios control calibrate-chart` and the desktop command) now reads a raw chart shot on its own sensor data, before the camera's input profile, and reports each patch, the light and the correction found. Patches clipped on the sensor are left out, and a chart placed off the image is refused with its reason.
- Calibration profiles apply to photos: `calibrate.apply` puts a profile on photos' edits (a new `chartprofile` step right after input colour), or with `auto` the camera's profile nearest the shot's light, refusing with the reason when none fits; `none` turns it off. `calibrate.profiles.setDefault` chooses which profiles a camera's photos may get. On the desktop an apply is one step Ctrl+Z takes back.
- Colour chart calibration works end to end: a raw opened for the first time gets its camera's default profile (the status bar says which, or why none fits); the chart profile module's header in the Parameters panel names the profile, camera and light and switches profiles in one undoable step; "Develop one image" (version 3) carries the module; `calibrate.profiles.export` and `.import` share a profile as a `.helios-chartprofile.json` file, checked on import.
- Calibrate camera colour… opens the Calibration focus in a window of its own: open a ColorChecker shot, drag the four corner handles onto the corner patches, read the report (Delta E before and after, quality, light, clipped patches), name and save the profile, optionally as the camera's default. Its Profiles list sets defaults, exports, deletes and imports profiles. The chart profile header's "Make a profile…" opens it.
- Colour chart calibration saves profiles: `calibrate.chart` with `save` (`--save` on `helios control calibrate-chart`, the MCP tool, the desktop command) keeps the correction found as a calibration profile in the library, with its camera, light and quality, and answers its id. `calibrate.profiles.list`, `.get` and `.delete` read and remove them; on the desktop a save or a deletion is undone with Ctrl+Z. A raw from the library is measured with its own edit's settings.
- Chart profiles can now carry a residual table: after the matrix, a hue and saturation table (DNG's layout) corrects what the matrix leaves on the chart. It is kept only when it lowers the Delta E of patches left out of the fit; the Calibration report says whether it was kept, with Delta E without and with it. Profiles with a table export and import; older profiles still load and render as before.
- `look.camera.fit` fits a camera look to each raw's embedded JPEG and writes it into the edit, all photos as one undoable step, from the command line, agents (MCP) or the desktop's commands; a photo it cannot fit is answered with the reason in words and left as it was. The look's colours now follow colour calibration, and every template showing a raw gets the look's tone step, so no view of a looked edit renders flat.
- The darkroom's Camera look entry: "Fit to the camera's JPEG" fits the open raw's look and says how well (held-out Delta E against the default render's) or, refused, why in words; a switch turns the look on and off, and Refit fits it again. Each is one undoable step of the edit; with a chart profile on, the colour half stays off and says so.
- The camera look has its place in the raw chain (not yet turned on from the app): "Develop one image" carries its colour half after the chart profile and its tone half before sigmoid, both off, so renders are unchanged. On, they render a fitted look exactly as the fit computed it; a chart profile keeps the colour to itself, the look's tone staying on top.
- The camera look fit (not yet in the app) follows the camera's JPEG more closely: a hue/saturation table catches the hue twists a matrix cannot, kept only when it clearly helps; the colour matrix is refined on Delta E 2000; and a nearly black frame gets a tone curve alone instead of a refusal.
- Agents and the `helios` CLI reach the desktop's window commands through its library's command endpoint: `commands.list` lists them beside the node's (`scope`: node or window), each saying whether it applies in a given window and, when greyed, why ("Only in the Helios window"); `command.run` runs one in a window under the agent's name, refused with that reason where it does not apply.
- Every command reaches agents and scripts through one pair generated from the registry: `helios commands` lists the node's and the desktop window's commands with their params' schema and, when greyed, why; `helios run ID --param k=v` (or `--json`) runs one as the CLI. `helios-mcp` offers the same as `helios_commands_list` and `helios_command_run`, run as the agent, a greyed command refused with its reason.
- Assisted culling in the Library: photos measured soft, with blown highlights or with crushed shadows carry a badge in the grid; a Culling facet and the `cull:sharp`, `cull:soft`, `cull:clipped` and `cull:unmeasured` filters select them in the vault; the sort menu orders by sharpness, sharpest first; smart album rules can test `focus`, `clip_white` and `clip_black`. The Stacks panel says why it proposes a photo on top.
- Google Photos: pick more photos whenever you want. "Pick photos…" is in the account source's menu and header, and a finished picking offers "Pick more photos…": each opens a new picking, its photos are added to the same source, those already imported are said so and left as they are. Download addresses that expired are renewed on the way. The account's address is shown ("Google Photos — name@example.com"); an account connected before asks one reconnection to show it.
- Plugins can declare their own health checks in their manifest, through the same contract as Helios's modules: Help > Health check runs them through the plugin, with a time limit, and a check whose plugin crashes or does not answer in time shows as that check's problem. The Google Photos plugin uses it to say which account needs reconnecting, with a Reconnect button.
- Import history: every import leaves a record in the library (its sources, choices, counts, when and who asked), whether the desktop, the node, the CLI or an agent ran it. The import window lists the latest under its sources, each with Import again, which runs the same import with the same choices. Agents use `import.history.list` and `import.history.again`.
- Import glances for remote sources: a connector that gives previews (Google Photos does) has its items' glances kept in the glance cache, in memory and on disk, by connector, account, item and its version, so a pick opened again, even after a restart, asks nothing of the service. Reading ahead keeps to the limits the connector declares (requests a minute, a daily hint; a source plugin's manifest says `thumbnails` and `limits`) and to the cache's budget, never pushing out a glance shown.
- Library: drag photos from the grid or the filmstrip onto an album or the quick collection in the Albums section to add them, one undo step. The selection goes when the photo under the pointer is in it, else that photo alone. A smart album or an album set refuses the drop and says why. "Add the selected photos" in an album's menu stays the keyboard way.
- Library: album sets group albums, smart albums and other sets, as Lightroom's collection sets. The Albums section shows each set as a group that opens and closes, with how many photos its albums hold together; a click shows them all in the grid. "New set…", "Move to set…" and deleting a set (its albums kept, or deleted with it) are each one undo step.
- Library: the quick collection. B puts the selected photos in it, or takes them out when they are all in, one undoable step per press. It is pinned first in the Albums section with its count, a click shows only its photos, and each photo in it has a "quick" badge in the grid. Its menu saves it as an album (emptying it or not) or clears it.
- Library: the recent filters, as darktable's collection history. The filters used are kept per library, newest first, ten at most, and survive a restart; a filter can be pinned. Ctrl+Shift+K lists the pinned and recent filters and the smart albums; type to narrow, Enter applies one to the grid.
- Smart albums: "Edit the rules…" opens a rule editor for any tree of rules: add, remove and reorder conditions and nested groups, switch a group between all, any and none, pick each condition's field, operator and value, undo and redo each edit. A condition that is not valid says why under it, and the rules are applied only once all are valid. The capture date takes relative periods (today, this year, the last N days, weeks or months), kept relative so the album follows the calendar.
- Smart albums: an album whose rules choose its photos, kept up to date. "New smart album…" in the Library's Albums section asks a name and conditions (stars, colour label, flag, tag, camera, file type, folder, a range of days), all or any of them; agents may set nested rules over more fields (lens, ISO, aperture, title…) with `library.collection.rules`. A smart album shows with its own mark and its live count, scopes the grid like an album, and each change of its rules can be undone.
- macOS: the menu bar follows the window in front. With the import window or Settings in front, the main window's commands are greyed as in that window's own bar, and what is chosen runs in that window. Menu entries show their Cmd shortcuts where the menu can answer them without taking a key from a text field; Cmd+C, Cmd+V, Cmd+Z and the other editing keys stay with the field.
- Clients read the library at scale through the node: cursors page a query's photos window by window (`cursor.open`, `cursor.window`, `cursor.rank`, `cursor.refresh`, `cursor.close`), each photo read once even while another client writes, and a cursor left unread expires. `library.fields.set` writes photos' fields. A client cache keeps repeated reads off the node and drops exactly what the node's events say changed.
- Plugins now receive the settings set for them: their own (Settings > Plugins) when they start and with each call, and a source plugin also its account's and its source's. A change reaches a running plugin at once, or restarts it when the setting asks for that. Secrets go from the system keyring to the plugin alone. In the import window, a source's parameters and its account's settings use the same controls as Settings, and a refused value says why.
- Quick settings (Ctrl+Shift+Q, or File > Quick settings) edit the settings changed most often, such as the theme, the interface size, the language and the decision nodes, without opening Settings, in the window you are working in. The settings you changed lately follow them, typing searches every setting, and each one links to its page in Settings.
- Settings > Accounts manages the import accounts: each shows the sources using it, when it was last used and its status (OK, needs reconnecting, or access refused when the service refused its token). Rename an account in place, reconnect it, or disconnect it: Helios revokes its access where the service allows, forgets its tokens, and asks whether the sources using it are kept or forgotten. "Add account…" is offered per service.
- The Settings window edits the focus it was opened from: opened from the main window, its library and workspace; opened from the import window, the library it imports into. While both windows are open, a header names the focus edited ("Settings for") and a switch picks the other.
- Settings > Plugins: each installed plugin has a page with its permissions and the settings its manifest declares, drawn from its configuration contract (toggles, numbers within their range, choices, paths, and secrets typed masked and kept in the system keyring). Values are saved at once: the app's in `plugins.json`, a library's (where the plugin allows one) with the library. A value a plugin's contract refuses is left out and said, and a change made by another window shows live.
- Workshops (experimental): Make it automatic now writes the workshop's limits, prefilled from the test photos: each slider's range and how far it may move from the test value, each target's tolerance, how far a photo may be from the test photos, each AI junction's minimum confidence, the AI calls a run may make, and whether a breach is flagged, held or stops the run.
- Workshops (experimental): a run's review. `workshop.review` and the Workshops panel list the run's photos, those to review first, with their flags, where each value comes from and the values before and after. Per photo: accept a held one, revert a written one, set a value by hand, or decide a junction left to its fallback, recorded in the decision book so a re-run takes it. Re-run the held and decided photos. Your agent can decide junctions and fix values over MCP.
- Workshops (experimental): `workshop.run` runs the applied workshop on the Library's selection, the photos in view or given photos, as a job. Each photo is aimed, its AI junctions answered within the run's budget and recorded, so a second run asks nothing, and checked against the limits: written with each value's provenance, flagged, held or the run stopped. A dry run says the photos, J, A and what is already answered. The run is one undo step.
- Workshops (experimental): a second test photo joins the workshop session once you move the workshop's sliders on it, and Make it automatic reads every test photo. A row kept as AI can now be confirmed: the workshop keeps it as a junction, asked on each photo, with the test value as its fallback.

### Changed

- The `helios` CLI and the agents' MCP server use the running Helios: while the desktop has a library open, `helios import`, `import-darktable`, `stacks`, `batch --sidecar --vault` and an agent's macro step on an image reach the desktop's library instead of opening it a second time. With no Helios running, they start a background node that exits when idle.
- The desktop's library writes ratings, flags, colour labels, tags and stack expansion through its own node, off the window's thread: a busy library no longer stalls a frame while a mark is saved. `library.fields.set` takes an `op` (`add`, `remove`, `set_if_absent`), and `library.fields.get` reads photos' fields back.
- A memory card or camera is recognised by its volume (the filesystem's UUID or serial, else its label and size), not by where it is mounted: the same card in another reader keeps its saved choices, browser and automatic import, and another card mounted at the same place is another source. Sources saved before take their card's identity the first time it is seen. The card's label and identity show beside it.
- The import window has the main window's title bar and menus: the menu button, the logo and the name, then File, Edit, View, Window and Help. What only the main window does (Export…, Copy files, Copy the image) is greyed there and its tooltip says where it runs; the rest acts from the import window. File > Close window (Ctrl+W) closes the window it is chosen in.
- The Settings window saves through one store: Helios's settings go to their layer (your own and the library's through the node, this machine's in its file) away from the interface, and the interface's own settings to `interface.json` in the configuration folder. A failed save shows in the Settings window. A setting another client of the node changes shows at once, and nothing is written back.

### Fixed

- "Choose a folder…" in the import window opens its folder picker over the import window, not over the main window: the import window waits for the answer, the main window stays usable, and closing the import window closes its picker too. The same holds for the library folder asked when picking from an account and for "Change…" where copies go.
- Closing the import window while the main window is hidden (behind the browser opened to pick Google Photos, or minimised) no longer leaves a black, frozen window on screen: the import window hides at once and the main window comes back to the front.
- Many clients editing the same photos through one headless node no longer slow every other call down: opening a photo's edit (`library.edit.head`, `library.edit.save`) found its newest version by reading its history from the vault once per diverged version, holding the vault the whole time. It now reads the photo's versions once.

## [0.87.0] - 2026-11-13

### Added

- Every desktop command now has an icon, shown in menus and the command palette: the ones that had none (collections, macros, masks, the network, workshops, scopes, zoom, labels and flags) take a Phosphor icon. The status bar's items (images, zoom, history, picks and rejects) show an icon before their text.
- An import now measures, for each photo, how sharp it is and where its sharpest area lies, how much of it is blown to white or crushed to black in each channel, and its brightness (mean, median and spread). Photos imported before are measured by a background job in the jobs centre, which can be paused or cancelled and resumes where it stopped. These measures will help pick the best frame of a burst.
- Dialogs can be copied for a bug report. A failure's toast offers "Details": an error dialog whose Copy button copies the message with Helios's version and commit, the system and display server, the command that failed and its error, in a collapsed "Details" section too. Questions copy their text with the same details, hidden. No secret is ever copied (client ids, tokens) and the home folder is written `~`.
- Saved import sources can import on their own: "Import automatically" in a source's menu, or in the wizard's choices step, sets a card to import when it is plugged in and a folder to import new files as they appear (once a file holds still). The import runs without the import window, with the source's own choices; photos already in the Library are skipped. A change made to the sources by another Helios window is followed.
- The import window's Contents column shows the selected source in one of the ways its connector offers, with a switch between them: "All photos" (one flat grid), "Folder tree" (a folder and its subfolders at a time) and "By date" for folders, "All photos" and "By date" for cards, "Pick in the service" alone for Google Photos. The way chosen is remembered for each source.
- "Edit source…" in the menu of a source in the import window's Sources column opens the add-a-source steps on it: its folder or account and its connector's own parameters, its import choices (copy or add where they are only when the source allows both), and its name. A recent folder or a card is saved that way. "Forget this source" takes a source off the column. Both can be undone.
- "Add a source…" in the import window is now a wizard: choose the kind of source (a folder, cards and cameras, or a service such as Google Photos, each with a line saying what it does), set it up (pick the folder, or sign in to an account), set its import choices (those the source cannot honour are left out) and give it a name. The source is then listed under "Saved sources" with its own choices, selected and ready to import from. Cancel at any step adds nothing.
- macOS: the menus are in the system's menu bar, with the application menu (About Helios, Settings… Cmd+,, Services, Hide, Quit Cmd+Q) and the Window menu's Minimize and Zoom. Closing the last window keeps Helios running, as macOS applications do: the Dock icon or File > New Window brings the window back, Cmd+Q quits. Linux and Windows are unchanged.
- The node's inspect, control and batch endpoints speak JSON-RPC 2.0: the method is a command's id, errors carry standard and Helios codes, one connection carries several calls and the event notifications of `events.subscribe`, `node.hello` gives the protocol version and the client's permissions, and `$/cancel` stops a wait still running. The older `{"cmd": …}` requests are still answered. See docs/protocol.md.

### Changed

- Stack suggestions now propose the best frame of a burst on top using the culling measures: the sharpest frame that is not blown to white, with the reason given ("sharpest, not clipped"). Photos not measured yet keep the previous choice and are never preferred over a measured one.
- `helios import`, `import-darktable` and `stacks` no longer open the vault: they run on the node holding it, found beside the vault (`.helios/NAME.node.json`) or named by `--node` / `HELIOS_NODE`. With none running, the command starts `helios-node --idle-exit`, shared by commands run at once, which exits when idle.
- In Settings, a setting can be set for one library or workspace only where that makes sense: the library defaults (decision nodes, finished batches kept) may differ per library; every other setting is app-wide and no longer shows a "Set for" choice. Where the choice remains it is labelled, and its tooltip says what "This library" and "This workspace" mean and which wins. A value saved for a library or workspace on a setting that is now app-wide moves to the app's value, so none is lost.

### Fixed

- A raw shot with the camera set to Adobe RGB now shows its embedded preview in the right colours: the preview is read in the colour space the raw's Exif names, no longer always as sRGB, which made it look dull.
- Connecting or reconnecting an account (Google Photos) and "Pick photos…" open the browser at once: the page is opened as soon as it is ready, through the system's own opener (the desktop portal inside the Flatpak), instead of waiting for the import window's next frame. The dialog shows the page's address, to copy, with "Open again". Every "Pick photos…" starts a new picking session; the dialog says which account the browser must be signed in to, and a session that expires is reported ("The picking session expired, start again") with "Start again", instead of being waited out.
- The Flatpak release build now includes the built-in Google Photos sign-in client, like the other packages.
- Closing the Import window no longer waits on work it left: a connection in progress is given up, and a source's choices are saved to the library off the interface's thread, so a busy library cannot hold a frame. If the interface is ever held more than 2 seconds, Helios now logs what it was doing and leaves a `stall-*.txt` note in its crash folder.
- The Import window no longer freezes while the library is busy or a plugin is slow to stop: its accounts are read in the background, and allowing a plugin's permissions stops and restarts it off the interface's thread. Finishing or cancelling an import in a window that took the main window's place (the main window closed first) now brings the library back instead of quitting Helios.
- "Pick photos…" copies the picked photos into the account's own Into folder, else the import window's, else the library folder; when no library folder is known yet, it is asked for (and remembered) before the picking page opens, instead of the import failing afterwards. Signing in to Google Photos now asks for offline access, so the account stays connected beyond an hour instead of needing a reconnection.

## [0.86.0] - 2026-11-12

### Changed

- Import previews keep what you looked at. A preview shown in the import grid is kept longest; previews read ahead for the rest of a source go first when the cache is full, and reading ahead stops instead of pushing out what was shown, going on when room comes back. A folder's previews are now kept on disk like a card's, so a folder opened again, even after a restart, shows them without reading its files. Settings > Storage > Caches says how much of the previews is shown and how much read ahead.

## [0.85.0] - 2026-11-12

### Added

- The node lists its commands and runs them by id: `commands.list` gives every control verb with its label, the JSON schema of its params, what it needs and whether it can run here, with the reason when it cannot (a debug-only verb, a vault verb on a node started without `--vault`); `command.run` checks the params against that schema, then runs the verb as its request would, saved under the origin that ran it (`cli`, `user`, `agent:NAME`) with its undo group. Both are served by the batch endpoint in every build; `helios control commands` and `helios control run ID JSON` use them.

### Changed

- Google Photos no longer asks for an environment variable: release packages carry Helios's own OAuth client, and Settings > Accounts > "Use my own OAuth client" takes yours (client ID and secret, kept in the system keyring) and says which client is used. With no client at all, connecting says to set one there. The `HELIOS_GOOGLE_PHOTOS_CLIENT_ID` and `HELIOS_GOOGLE_PHOTOS_CLIENT_SECRET` variables still work, after your own client and before the built-in one.

## [0.84.0] - 2026-11-12

### Added

- Each import source keeps its own choices. The import window's Choices column follows the source selected (the folder ticked last, or an account clicked): changing a choice saves it on that source, with Undo, and "Reset to defaults" gives it the default choices again. The sources are kept by the node with the person's settings, so they come back after a restart. Choices a source cannot honour are hidden: a remote source such as Google Photos always copies and has no darktable edits to read. Cards keep the default choices.
- Plugins ask before they act: an action of a plugin that lacks a permission it declares (connecting a Google Photos account) opens a dialog listing each permission with the plugin's reason, Allow or Don't allow, instead of failing with "grant it with `plugin.grant`". The answer is remembered in your settings and follows you; Settings > Plugins lists every plugin's permissions with a switch each, and a permission a plugin's update adds is asked for again.

## [0.83.0] - 2026-11-12

### Added

- Albums in the Library: an Albums section in the Library panel lists them with how many photos each holds; "New album…" makes one from the selected photos, and each album's menu adds or removes the selected photos, renames or deletes it. A click shows only the album's photos, kept with the workspace. Every change is one undo step, and agents have the same commands (`library.collection.*`).

## [0.82.0] - 2026-11-12

### Added

- The person's and the library's settings follow live: when another client of the node changes them, the desktop reads them again and the Settings app shows the new values without a restart. `helios-node --vault` reads and writes these settings through its control endpoints (`helios control settings-get LAYER`, `helios control settings-set LAYER TOML-FILE`, the `settings.layer.get` and `settings.layer.set` requests, also on the batch endpoint), each change announced on its bus as `settings.layerChanged`.

## [0.81.0] - 2026-11-12

### Added

- Colour chart calibration, first call: `calibrate.chart` measures a ColorChecker shot (a decoded picture) from the centres of its four corner patches and answers the report, writing nothing: Delta E per patch before and after, the light found, the exposure, the matrix. As a node request (`helios control calibrate-chart`), the `helios_calibrate_chart` MCP tool and a desktop command. Raw shots come next.
- `helios-node --vault` imports through its control endpoints (`helios control import FOLDERS-OR-IMAGES...`, the `library.import` request, also on the batch endpoint): each import is announced on the node's bus as `library.imported`, and the node then runs the backup strategy's after-import backup, as the desktop does.
- `helios-node --vault` runs what the desktop runs without a window: it watches the machine's disks and cards, backs up to a backup disk of the strategy when one is plugged in, and runs the health check on its schedule. It opens the vault once, and SIGTERM or Ctrl-C now stops it cleanly: running backups are cancelled after their current copy, and the vault is closed and marked clean.
- macOS on Apple silicon: each Release now carries `helios-<version>-macos-arm64.dmg`, a disk image holding Helios.app, with the command line inside it. It is not notarised yet: see the README for how to open it the first time.
- Settings open in a window of their own, as the import window does: Helios's title bar, their own size and place kept, closing alone, and Window > Settings opens them. Closing the main window while they are open moves them into it. "Pop in" still shows them over the main window, and that choice is kept.
- Experimental workshops: "Make it automatic" in the Workshops panel turns a piloted session into rows, one per slider you set (a target a measure explains, the same value, or kept as AI) and per AI zone (a fitted parametric mask), with how much AI per photo is left. Confirm writes the workshop's next version as one undo step. Agents read and amend the rows over MCP (`helios_workshop_generalise`); only you confirm.

### Changed

- The desktop notification of a long job's end now covers every job the desktop sees, whoever started it: imports, backups (an after-import backup, a disk plugged in), health checks and the jobs of a followed node, beside exports and batches. The image map's upkeep and the exports inside a batch stay quiet.

### Fixed

- Closing the main window while the import window is open moves the import window into it at the import window's size and place, with its title bar: its title and the minimize, maximize and close buttons. The import window draws Helios's title bar rather than the system's. The Window menu no longer offers Switch to window…; it keeps Helios's windows and the list of those open.

## [0.80.0] - 2026-11-12

### Added

- Pick photos from a source plugin in the import window: a connected Google Photos account shows "Pick photos…", which opens Google's picker in your browser, waits until you press Done (Cancel stops it), then imports what you picked as copies. A sign-in Google refuses marks the account "needs attention" with Reconnect.
- A Google Photos source plugin, bundled with Helios: sign in with your own Google OAuth client, pick photos in Google's Photos Picker, and Helios lists, downloads and imports them as copies (Google keeps Exif but drops the location). A refused or revoked access asks to reconnect the account. Setup is in docs/google-photos.md.
- A right click on a folder or a volume in the Library's Folders section offers "Show in file manager", "Scan this folder" (the folder is read again for new or changed files) and "Import new photos here" (the import window opens on it); greyed for a disk not plugged in. The folder chosen in the tree is kept with the workspace: it is there again when the workspace opens.
- The Library's Folders section starts at the volumes the photos are on (each disk or card by its name, with how many photos it holds), their folders below. A volume not plugged in is greyed and says when it was last seen; its folders still show their photos, from the thumbnails Helios keeps.
- Sources that sign in with an online account (OAuth) open the system browser on the service's consent page and get the answer back on a local port, with PKCE. The tokens are kept in the system keyring, renewed when they expire, and revoked on signing out; an access the service no longer honours shows the account as needing attention. The client id comes from the environment (`HELIOS_<SOURCE>_CLIENT_ID`), never built in.

### Changed

- Settings has two panes: a tree of sections on the left, the page on the right, with a divider you can drag and whose width is kept. The import window's carousel follows the thumbnail size control, its middle photo no longer drawn over its neighbours. A folded side bar unfolds on a click anywhere on its strip, and cards, tips and popups stay in a steady order over the panels.

### Fixed

- A backup keeps running when its window closes: it finishes, and any other window's Queue panel shows it. Quitting while a backup runs asks first; confirming cancels it, and the copy under way is recorded before Helios closes the library. The health check keeps its schedule with or without a window.
- An export keeps running when its window closes: it finishes, and any other window's Queue panel shows it. Quitting while an export runs asks first; confirming cancels it before Helios closes the library.
- A card or disk plugged in is noticed with the import window closed: the library's node watches the volumes, so the card's toast comes, the import window opened afterwards lists the card, and a backup disk plugged in is backed up, whatever window is open.
- Ctrl+Q quits Helios from any window, asking first only when jobs are running. Ctrl+W closes the window in front, as its close button does. Closing the main window while the Import window is open no longer quits: the Import window takes its place, and closing the last window quits. The Import window has a short menu bar, with File and a Window menu listing Helios's windows.
- Window > Main window brings the main window back after it was closed while the Import window was open: the Import window goes back to a window of its own, and the main window shows the library again.

## [0.79.0] - 2026-11-12

### Added

- The import window's Sources column gets "Add a source…" for sources that need connecting first, such as an online account: Helios walks through the steps the source asks for, then lists the account with its state. Settings > Accounts lists every account with Reconnect and Sign out; passwords and tokens never go into the library.
- The Library has a Folders section: the folders holding your photos, each with how many photos are there or below, counted when the section opens. Clicking a folder shows only its photos (the rest of the search is kept); clicking it again shows the whole Library.
- Import from a Lightroom Classic catalogue: pick a .lrcat file and Helios brings in its photos with their stars, rejects, colour labels, keywords (with their hierarchy) and collections (as tags under "Lightroom collection", until albums arrive). The catalogue is only read, from a copy while Lightroom has it open. Virtual copies are folded into their master photo; develop settings are not imported yet.
- Lightroom catalogue import reads each photo's develop settings (from the catalogue, else its .xmp sidecar). Exposure, white balance as shot and orientation are mapped onto Helios's exposure, white balance and flip modules, not applied yet; every other basic-panel setting (contrast, highlights, shadows, whites, blacks, texture, clarity, dehaze, vibrance, saturation, custom white balance, crop) is listed per photo with its value in the import log.

## [0.78.0] - 2026-11-12

### Added

- A memory card plugged in again shows its import previews at once, even after Helios restarted or with the card mounted elsewhere: each card's previews are kept on disk, by the card, the file's path on it, its size and modification time. Nothing is read from the card but the files that changed. Previews not seen for 30 days are pruned, and the Caches page counts and clears them with the other caches.
- The Library's whole search runs in the catalogue: words, dates, rating, labels, flags, tags and backup state, and new keys for the camera, lens, file type, folder and presence (`camera:"Z 8"`, `type:nef`, `folder:/photos/2024`, `presence:offline`). While a filter is in force, the Library counts its photos per rating, label, flag, camera, lens, file type, presence and backup state; a click on a count adds it to the filter.
- The Library can be sorted by capture time, import time, file name, rating, last edit or file size, either way, from a menu in its toolbar or by an agent. Photos show by capture time, oldest first, unless sorted otherwise; each window keeps its own sort with its workspace, and the photo count no longer wraps onto a line of its own in a narrow Library panel.
- Workshops (experimental) can be designed from your words: describe what you want in the Workshops panel ("backlit, the sky too contrasted") and your own AI agent, connected over MCP, proposes a workshop. Helios checks it on the open photo, drops sliders that change nothing and narrows ranges that clip, then applies it as one undo step; the photo's pixels are shared only if you allow it for the session.
- While you refine a workshop (experimental), your AI agent can propose values: they show in the Workshops panel as ghost values you accept (one undo step), override by moving the slider, or reject. Each proposal and each of your answers is kept in the session's record, with who made it.
- Workshops (experimental) now record how you pilot them: each step on a designed or applied workshop is kept with who made it (you or your agent), why, and what the photo's zones measured before and after. The Workshops panel shows the session with a Keep button; a session you do not keep is dropped when it ends.

### Changed

- The Import window opens as a window of its own, beside the main window rather than inside it: the main window stays usable while photos are chosen, and its status bar says which folder or file is being read. Closing it closes the import alone.
- Import glances, library thumbnails and offline previews of a raw file now read only its embedded previews and metadata, not its sensor data: about a tenth of the file for NEF, ARW, RAF, CR2, DNG and ORF, a third for CR3. On a card reader, a network share or a slow disk, previews come up faster. The pictures are the same as before.

### Fixed

- The graph's navigation hint, hand mode indicator and overview now lie under any window, palette, menu or dialog over the graph, instead of being hidden while one covers it (egui-pop 0.9).
- Where Helios has a single window (in the browser), the Import window opens centred in it again, with a close button, rather than in the top left corner over the menus.
- The Import window fits its content to the window again: only the photo grid scrolls, its last row is no longer hidden under the buttons, and the backup line below the choices shows again. The choices scroll on their own only when taller than the window.
- A workspace holding two macros whose files sort in another order than they were added (a workshop designed twice) no longer reads its own files as changed outside Helios: the layout is no longer reloaded under the panel in use, and no false "changed outside Helios" note shows.
- A workspace whose files change outside Helios reloads only the part that changed: a new network keeps the panels open on screen, a new layout applies without touching the network, and files rewritten with the same content reload nothing. The layout copy saved with the workspace now follows every layout change, so a reload never brings back an older layout.

## [0.77.0] - 2026-11-11

### Added

- Compare is now a workspace of its own: File > New workspace offers "Compare", and C (or the Compare command) on two to four selected photos opens them side by side, each drawn from its edit. Zoom and pan stay synchronised unless you turn that off, the arrow keys move the active photo, and its rating, flag and colour label are at hand.
- Builds made between releases carry their own version, a pre-release of the next patch counting the commits since the last release (`0.76.1-dev.18+be34c639`), shown in About, in crash reports and by `--version`; a release build shows its plain version.
- Helios for Linux as a Flatpak: each release now carries `io.github.quazardous.Helios-X.Y.Z-x86_64.flatpak`, a sandboxed bundle that sees the Pictures folder and removable media (see docs/releases.md, "The Flatpak", for its permissions and how to grant another folder). The tarball now also carries Helios's AppStream metadata.
- Semantic sliders for macros and workshops (experimental): one slider of a macro's interface can move several inner parameters at once, each along a curve of up to 8 points ("Backlight lift" raising the exposure while easing the contrast). The interface editor creates them with "New semantic slider" and draws each curve; agents give the same `drives` list to `macro.interface`. Moving one is a single undo step.
- Workshops (experimental) can aim a target inside a zone: a workshop names zones such as a sky or a foreground, each a mask drawn from the photo, and a target such as "sky midtones at -1 stop" is measured on that zone's pixels only. Two new measures help with backlit photos: a zone's contrast, and the gap in stops between two zones.

### Changed

- The import window's reading line names the folder or the file being read, shortened in its middle when the line is too narrow.
- The search field's dates now mean the day a photo was taken, by the camera's clock, instead of the day its file was last modified, and they are filtered in the catalogue in one query. Capture time (with its time zone offset when the camera wrote one), camera, lens, focal length, aperture, shutter, ISO, size, orientation and file type are kept for every photo at import; a background job fills them for photos imported earlier, and resumes where it stopped.

### Fixed

- Helios ended by the system (a plain `kill`, a logout or a shutdown, Ctrl+C in its terminal, its terminal or console closed, the Windows session ending) now closes as Ctrl+Q closes it, and the next start no longer says it closed unexpectedly.
- The import window's thumbnails fill fast: the photos in view are read first, on a few threads at once, each preview scaled down before its colours are converted, instead of one file after another in the folder's order. A photo already in the Library shows its Library thumbnail, and the previews read stay in memory (within a budget), so opening the window again on the same folder shows them at once.
- The import window draws a photo with its thumbnail at once when the thumbnail is already known (read earlier in the session, or in the Library's thumbnail cache): opened again, or scrolled, its cells no longer show empty first. Only photos never read fill in afterwards.
- A Library of more than about 32,000 photos opens again: it could not be read at all past that size. The Library is now read 2,000 photos at a time, each batch in one query, and never touches the photo files while reading: offline and missing badges come from the last scan, sizes and dates from what the import saw. After an import, a scan or an undo, only the photos added and those whose copies moved are read again.
- Cached thumbnails show at once: the cells in view are read from the thumbnail cache on the frame that draws them (on a few threads, within a frame's time), instead of waiting in the reading queue behind the rest of the library, so a library opened again no longer fills its grid one picture after another.

## [0.76.0] - 2026-11-11

### Added

- Settings › Storage › Caches shows what each cache holds (thumbnails and large thumbnails, against their budget) and clears them: one kind with its "Clear", or all with "Clear caches"; photos, edits and the catalogue are never touched. The thumbnail folder is tagged as a cache (`CACHEDIR.TAG`), so backup tools skip it, and existing thumbnails stay valid. `helios-node` answers `cache.stats` and `cache.clear` too.
- Windows has an installer beside the portable zip: `helios-<version>-windows-x86_64-setup.exe` installs Helios for the current user, without administrator rights, adds it to the Start menu and uninstalls from Settings. It is not signed yet, so SmartScreen warns on first start.

### Changed

- On Windows, Helios's window opens without a console window beside it, shows its icon in Explorer and the taskbar, and draws sharp on high-DPI screens; started from a terminal, `helios-gui --version` still prints there.

### Fixed

- The graph's navigation hint ("Middle-drag, Space+drag or H to pan…") and its overview no longer show on top of the import window or a dialog lying over the graph; the hint comes back once the window is closed.
- Exports render on the desktop's own engine: they share the render cache and its budget, so exporting the image open in the darkroom does not compute again what it already holds, and a large export no longer grows memory without bound (the exporter's own cache had no limit).
- The desktop applies Settings › Storage › Caches › Render cache (`system.cache.budget`, or `system.cache.share` of memory): only `helios-node` did, the desktop kept a quarter of memory whatever was set. The render cache is listed on the Caches page and cleared with the others, and evicting many entries at once no longer scans the whole cache for each one.

## [0.75.0] - 2026-11-11

### Added

- Scenarios run live: `HELIOS_AGENT_WRITE=1` lets an agent on the socket change the image and the library, quick open goes to `file:<path>`, and the box's `scenarios` job replays `crates/helios-gui/tests/scenarios` (import a folder, exposure in the darkroom, undo and redo) on a throwaway library in a headless compositor, with invariants after every step, shots and the journal (docs/gui.md, "Agents").
- The agent socket can be turned on from the settings (Developer, "Agent socket"): it starts and stops at once, read-only; `EGUI_POP_AGENT_SOCKET=1` still turns it on (docs/gui.md, "Agents").
- `EGUI_POP_AGENT_SOCKET=1 helios-gui` serves egui-pop's debug bridge, read-only, on a private socket in the runtime directory, for agents; `egui-pop-agent-mcp` connects an MCP client to it (docs/gui.md, "Agents").
- Agents and scenarios read Helios's state from three debug collectors: `helios.library` (images shown, picked and rejected, the selection, the image under the cursor, the size of the image open), `helios.values` (the image's parameters by path, as `param.get` reads them) and `helios.jobs` (jobs counted by state, each job's kind and state), so a scenario checks `Expect(Value(..))` instead of a command's result.
- Backups in view: the import window says what backups the photos will get ("2 copies: Backup disk (plugged in), NAS (not seen for 3 days)", or "No backup set up" with a Storage button). Library thumbnails show each photo's backups (backed up, short, unverified, no backup) and the search takes backup:met, backup:short and backup:none. A card left in the reader is said safe to format once a backup completes its photos.
- Backups: the Storage page sets the library's backup strategy (how many copies, on which disks, one off site, after each import or when a disk is plugged in) and has "Back up now". Each copy goes to Helios Backup/ on the disk, from the Library copy, written aside, read back and checked before it counts, never overwriting; the job pauses while the disk is unplugged. A card is safe to format only once its photos have their backups.
- Catalogue snapshots: Helios takes a verified copy of the catalogue (ratings, tags, edits) daily and on demand ("Snapshot now" on the Storage page), keeps five next to it and copies each to the backup disks of the strategy plugged in, under Helios Backup/catalogue/. The Storage page lists them, here and on the disks, and restores one after a confirmation: the current catalogue is kept aside and Helios starts again on the snapshot. The health check reports the last one, whether it can be restored, and warns past 7 days.
- The controls gallery's bench saves and loads a bench as text, in the browser as natively; its presets are buttons of their own.
- The controls bench gains a context bar (task, detail, image, tool, device, density, and the space its width gives), a switch between panel, dock, toolbar, float and HUD, a pane saying where each control is placed and why, saving and loading a bench (`controls.bench.save`, `load`), and headless scenarios measuring steps, reach, shift and reachability.
- The controls gallery has a bench page: drag controls from a searchable shelf (business controls by purpose, implicit controls by value type) onto a card laid out by the slot engine, reorder, remove and group them into cases with a legend, help and a separator, resize the bench, and try every value live with undo. Agents build it with `controls.bench.add`, `remove`, `move`, `case`, `list` and `clear`.
- Controls draw by their slot: the controls gallery shows exposure as a full, compact or vertical slider, a knob and a read-out, each in a box of its own width, and a card of implicit controls where a curve and a colour wheel draw their editors when wide and fall back to rows of their values when narrow. Parts a card folds wait under "More (n)", which says why on hover and shows one again on a click.
- The default library: without `--vault`, Helios opens `library.db` in its data folder (`~/.local/share/helios` on Linux, `%LOCALAPPDATA%\helios` on Windows, `~/Library/Application Support/helios` on macOS), made on the first launch, so File > Import… works from the desktop entry. A library that cannot be opened is said in a toast, and the import window then shows why with its Import button off.
- A web demo of the controls framework: a mixer channel and a light declared as data, composed on the bench (shelf, cases, width handle, context bar, modes, presets, undo and redo, and why each control takes its form), at https://quazardous.github.io/helios/egui_hud/.
- The health check watches the backups: a warning when no backup strategy is set, when photos are short of their copies, when a backup disk has not been plugged in for more than 14 days (a setting), when copies are not verified yet, and for each inserted card not yet safe to format, each with its fix (Back up now, or the Storage page). It also checks that the library opens and that its disk keeps 5 % or 2 GB free.
- The health check also says which GPU Helios renders on, with its driver (a software adapter while a GPU is present is a warning), compiles every GPU kernel once per adapter and lists those falling back to the CPU, starts each plugin to see it answer its handshake (a crashing or unsupported one is shown with its log and a fix: disable it or open its folder), and says there are no catalogue snapshots yet.
- The image map's blacklist: Helios never records system folders, its own data, caches (CACHEDIR.TAG), build trees, hidden folders, trash and other photo apps' libraries, with defaults per OS. The settings system.map.exclude (globs, global or per volume, ! to re-include), system.map.defaults, system.map.record, system.map.limit and system.map.keepMissing are declared.
- Forget what the image map saw: "Forget this folder" in a source's menu of the import window and "Forget what was seen here" for each volume on the Storage page drop the files not in the Library, and the folder is not recorded again until listed on purpose (commands library.forgetFolder and library.forgetVolume).
- The image map's background job (kind map in the jobs centre) reads the files it knows: those in view in the import window first, then Library files never verified, volumes just plugged in, duplicates to confirm by their full hash, and the rest. It never reads blacklisted places, waits while an import, export, backup or render runs and on battery, can be paused and cancelled, and prunes the map at most once an hour.
- The image map records what the import window lists: every file of a folder, card, drop or paste, with its volume and path there, size, time, the partial hash when already read, and its capture time and camera once glanced. Blacklisted and forgotten folders are left out; a file listed again unchanged keeps what was read of it. The vault can forget a volume or folder and prune the map (system.map.limit, system.map.keepMissing).
- The image map scans a volume when it is plugged in: the folders it knows there first, then the rest, a stat per file and no read, in the background, pausable, giving way to imports and other jobs. Which volumes it scans follows system.map.record (every one, those with a role, or none when only imports record); once a scan ends, the cap on files outside the Library drops those seen longest ago. library.map.scanNow scans a volume, or every one allowed, on demand.
- The import window has presets (named choices saved and deleted from its footer), totals of the photos ticked, and a Contents column that takes the spare width. Files or folders dropped on Helios, or pasted, now open the import window on them instead of the old form.
- Importer plugins speak a version 2 of their protocol: a scan streams its photos in pages, with progress and a cancel between pages, and an image may carry its edits as a darktable history. The darktable library importer uses it: each photo's edit is rebuilt from library.db, so edits with no .xmp (write_sidecar_files off) are no longer lost; when both exist, the newer one is taken, and the import's log says which and why.
- Settings app: Helios's own settings (caches, image map, workers, decisions, history, workbench, experimental) get a page for the first time, in the Library, Storage, Hardware and Interface families. Each is edited where its kind belongs: machine settings on this machine, decisions and history for the library too, the person's in their profile; `--set` shows as the command line's value. Changes take effect at the next start.
- Backups: "Set up backups…" on Settings › Backup › Strategy opens a wizard: how many copies, which disks (required before Next), one off site (asked only for two copies or more), when copies are made, then a summary; finishing sets the whole strategy at once. Cancel asks first once something was entered. Agents run it with `admin.wizard.*`, or set the strategy directly with `library.setUpBackups`.
- Settings › General › Advanced exports your settings to a file and imports them back. Export takes every setting you changed, or one family or section, a library's or workspace's values, and your shortcuts if you like; secrets are never written. Import shows each change (now and in the file) to tick, and what is left out and why (unknown, retired, wrong type or out of range); the changes apply as one undo step. Agents use `settings.export` and `settings.import`, with `dryRun`.
- The Settings app's search now finds keyboard shortcuts, by the action's name or by its keys, and the settings on pages that draw their own controls; choosing a result opens its page with the item highlighted. A setting such a page edits no longer shows a second time on another page.
- Settings app: the Storage scope lists the volumes in a table (state, kind, roles, space, photos, backup) with "Backup disk on/off", "Scan now" and "Forget" on each, and holds the catalogue snapshot settings; the Backup scope shows the strategy and its disks plugged in, with "Back up now". The scope and section titles are translated. The Storage window stays until the pages cover it.
- Read-only commands for the storage: `library.volumes` lists every volume known (state, roles, space, photos, whether the backup strategy copies to it) and `library.backupStrategy` the library's strategy with its disks plugged in; `library.volumeRole` gives a volume a role or takes it back. Commands now declare whether they only read, which the Settings app and read-only agents rely on.
- Thumbnails follow their files: in the background, the photos on screen first, then those shown recently, then the Library, Helios checks each cached thumbnail against its file (size and time, then a partial and a full read only when they changed) and makes a new one when the original was edited elsewhere. It waits on battery and while imports, exports, backups or renders run.
- `helios --version` and `helios-gui --version` print the version of Helios.
- A Windows build: each release now carries `helios-<version>-windows-x86_64.zip`, a folder that runs where it is unpacked, with `helios-gui.exe` (the window) and `helios.exe` (the command line, `helios batch` included). It is tested on Windows without a GPU, so processing runs on the CPU. There is no installer and no signature yet.

### Changed

- A Library photo whose file another application rewrote stays in the Library with its marks and edits: Helios records the file's new content (keeping the old one in its history), makes its thumbnail again and marks it "changed outside" in the grid. The Health page counts these photos and offers to acknowledge them, which clears the mark.
- The Compare panel renders an edited raw again once a slider drag ends, not at each in-progress save while the drag goes on.
- Controls bench: the generic controls, one per value type (a number, a toggle, a choice, a curve, a colour, a text), are listed under "Miscellaneous", last on the shelf, with any control given no group. A checkbox stays a checkbox whatever its domain: the egui_hud demo's mute, power, colour tag and effect are now uses of the generic toggle and choice, not controls of their own.
- Controls bench: a case is a group inside the bench's one card, framed across the card's width: its parts still pack densely under its legend, but a later control never moves up above the legend or into the case.
- The Parameters panel draws each module as a card of the controls layer: every parameter has its control (exposure's `exposure` and now `black`, through the new black level control with a detent at 0) or its implicit one, laid out by the slot engine in the panel's width and drawn by the managed renderers, with the same gestures, undo steps, marks, menus and accessible names as before. `controls.context` reports the panel's own box.
- egui_hud separates controls (a value and a behaviour) from faces, a library per value type that draws them: checkbox, switch, push button, lamp; slider, fader, knob, endless knob, scrub field, meter, read-out; menu, segmented buttons, radio list; the curve, colour and text editors. Kits name the faces a control accepts (`"faces": ["fader", "knob"]`), numbers may wrap (the demo's hue, on the endless knob), and the bench picks a control's face.
- The file choosers use egui-pop's file browser, with its view modes and their switcher; a dragged tab is refused by the window's bars.
- Exposure is the first business control: its slider holds briefly at 0 EV while dragged (Alt drags through), steps by 0.01 EV with the arrows and the wheel (Ctrl 0.001), and resets with a double click. Agents get `controls.catalogue`, `controls.describe`, `controls.set`, `controls.nudge` and `controls.reset`, and a new controls gallery shows each control's forms (docs/design/controls.md).
- The import window's Contents is egui-pop's file browser: details, thumbnails, filmstrip, columns, carousel or agenda by day (Ctrl+1 to Ctrl+6), the mode kept for the window. The selection is what is imported; badges say RAW+JPG, in your Library and offline. A folder whose disk is unplugged lists what the image map recorded, with the library's cached thumbnails. Folders or cards dropped on the window open as its sources.
- Undoing an import no longer forgets what Helios saw: the photos leave the Library, but Helios keeps knowing the files, so importing them again is instant and reads nothing. Files already seen are imported without being read again, and photos only seen (or whose import was undone) are no longer taken for duplicates.
- An image opened from the library shows its cached 1024 px thumbnail at once, scaled to fit, instead of a blank view; the full render takes its place when it is complete (docs/performance.md, "The loupe's first frame").
- Ctrl+, and File > Settings open the Settings app. Preferences > Keyboard shortcuts opens its Input › Keyboard shortcuts page, and the pointer gestures, the fonts and the theme editor are its pages too. The settings window of before stays under General › Advanced.
- The health check now opens in the Settings app at Health, and its old window is gone. The findings are listed worst first with their tone, each with "Fix…" (a fix that is not easily taken back asks first) and "Ignore", the ignored ones last with "Show again"; a status line and "Check now" sit above. "No backup is set up" opens Backup › Strategy. The catalogue's snapshot controls show only with a library open.
- Storage now opens in the Settings app at Storage › Volumes, and its old window is gone. Each volume's name is edited in place, with a toggle per role, the off-site and RAID flags, a space bar and where it was last seen. "Mark this disk…" and "Forget…" ask first. Backup › Strategy edits the strategy in place, and Storage › Catalogue lists the snapshots with "Snapshot now" and "Restore…", which asks first.
- Library thumbnails come from a cache beside the catalogue (.helios/thumbs, 2 GB by default, setting "Thumbnail cache"): they show at once on the next start, and offline photos keep theirs, with an "offline" badge. A miss reads the file's smallest embedded preview, scaled while decoded, on a few threads, the photos in view first. A file with no readable preview shows its type and a "no preview" mark instead of an empty cell.
- Large libraries scroll within a graphics memory budget (Thumbnail textures setting, 512 MiB): thumbnails out of view are freed, oldest first, and read back from the thumbnail cache when they return. The cache is no longer listed while the window opens. Compare shows the cached 1024 px picture at once while the full render comes.
- The image is a canvas of egui-pop's navigation commands: with the pointer over it, Ctrl+Plus, Ctrl+Minus, Ctrl+0, Shift+1 and Ctrl+arrows zoom, fit and pan it, as they do the node graph. With no canvas under the pointer, Ctrl+Plus and Ctrl+Minus still zoom the image in the darkroom.

### Fixed

- The thumbnail cache and thumbnail texture sizes set in the library's user settings now apply: they were refused there (they belong to the machine), so the defaults were used. They are read as this machine's and move to its settings file at the next save.
- A darktable edit opened in Portrait retouch or the blank workspace puts darktable's exposure (its first instance, whatever its name) on the whole-image base exposure, no longer on the masked exposure above it. In "Develop one image" a named first instance now lands on the exposure too.
- The darktable library importer now opens libraries on Windows: it built a `file:/D:/…` address that SQLite refuses, now `file:///D:/…`. A library from a darktable older than 4.0 is refused with a message naming its schema and asking to open it once in darktable 4.0 or later, which upgrades it.
- darktable drawn masks land right on turned photos: importing darktable sidecars or a darktable library places each masked module's shapes on the raw and turns them as darktable turns the image, by the EXIF orientation or by the edit's own flip (a flip set by hand wins, a disabled flip leaves the photo unturned). Masked modules were left out before for lack of the image.
- Scrubbing a parameter that has no dedicated control now crosses its range in a couple of hundred points of drag (feather, 0 to 200 px: one pixel a point) instead of a fixed hundredth a point, which took 2000 points to reach 40 px. Whole numbers move by one at least every four points; Ctrl still scrubs ten times finer.
- The import window keeps its size: it no longer grows on its own, frame after frame, up to the size of the main window. It opens at four fifths of the main window (1200×800 at most) and changes size only when you resize it; its three columns and footer fit in the room it has.
- Import without a library open (Helios started without `--vault`) no longer fails with "no command `library.import`": the import window says "No library is open" and its Import button is off, and the import commands refuse with the same reason, before anything is queued.
- helios-node gives a picture's EXIF orientation to the modules reading it, as the desktop does: a network or a workflow run with a `flip` step turns a JPEG, PNG or TIFF shot in portrait upright.
- JPEG, PNG and TIFF pictures shot in portrait show upright: their EXIF orientation turns them through the flip step, as raws are turned, in the viewer, exports, thumbnails and the import window, and a flip set by hand still wins. darktable drawn masks on pictures are now applied, turned with the picture, instead of being left out.
- A raw shot in portrait now gets an upright thumbnail when it is read from its embedded preview, as darktable turns that preview by the raw's EXIF orientation, and its preview shown before the development (or through a network that takes pictures) is upright too.
- A picture shot in portrait whose thumbnail was cached before pictures were turned no longer stays sideways: the thumbnail cache marks the entries it stores with its reader's version, and an older entry of a picture its EXIF orientation turns is read again, while those of untagged pictures and raws are kept, with no rebuild.
- Windows: catalogue snapshots are taken again (they failed with "Access is denied"), so schema upgrades, scheduled snapshots, their copies on backup disks and restores work there.
- Settings: a toast in the corner no longer covers a wizard's Finish button (as "Use this strategy" in the backup wizard) and takes its click; toasts keep off the wizard's footer.

### Security

- The SQLite built into Helios is updated from 3.53.2 to 3.54.1 (RUSTSEC-2026-0459, CVE-2026-119375): older versions could return stale memory when opening a database whose -wal file has a different page size. Helios only opens its own library and darktable library files, so the risk was low.

## [0.74.0] - 2026-11-07

### Added

- File > Storage… lists every disk Helios has seen, online first, to name it, give it its roles, mark it off site or RAID and, for a weakly known disk, write its identity file. Photos on an unplugged disk show an "offline" badge and say which disk to plug in, and missing photos a "missing" one.

## [0.73.0] - 2026-11-07

### Added

- Help > Health check lists what Helios's background checks found (free space where Helios writes, the catalogue's integrity), each with a fix and "Ignore", and a status bar badge shows when something needs attention.

## [0.72.0] - 2026-11-07

### Added

- The import window's Choices column: copy into the Library (the default for a card) or add where they are, a destination with its folder layout (by day, month, year or one folder) and a naming pattern, each with a live example, plus duplicates and darktable edits. The choices are remembered per library, and `helios import --layout` picks the layout from the command line.

### Changed

- A photo on a disk that is unplugged is now offline, not missing: Helios
  knows which volume each copy is on and its path there, keeps the photo,
  its marks and its edits, and finds it again when the disk comes back,
  even at another mount point or drive letter. The volumes are scanned in
  the background at start, when a disk is plugged in or out, and every
  five minutes. Repair never marks an offline photo missing.

## [0.71.0] - 2026-11-07

### Changed

- A raw now gets darktable's colour calibration by default: its white
  balance goes to the camera's D65 reference and colour calibration adapts
  the colours from the light the camera measured when the shot was taken,
  as darktable's scene-referred workflow does. A darktable edit's colour
  calibration set to the camera's illuminant now carries over. Edits made
  before keep their look, and pictures are unchanged.

## [0.70.0] - 2026-11-07

### Added

- The import window shows what the ticked sources hold, grouped by day, from their embedded previews: photos already in your Library are greyed ("new only" is on), a RAW and its JPEG share one cell, and a count line and a type filter sit above. "Import 2,980" imports exactly the ticked photos.

## [0.69.0] - 2026-11-07

### Changed

- The Compare panel shows each raw as it is edited (its latest version
  developed from the sensor data) instead of the JPEG preview the camera
  embedded in it. The preview is drawn first and replaced once the render
  is ready, which runs in the background and follows each change to the
  edit. An image opened from the library no longer holds the window while
  a raw is developed: its embedded preview shows meanwhile. Pictures show
  as before.
- A raw opened in Portrait retouch or in a blank workspace now gets the
  same default exposure as in the other workspaces (+0.7 EV, with the
  camera's exposure compensation taken back), under the masked
  adjustment. A picture looks as before.

## [0.68.0] - 2026-11-07

### Added

- File › Import… (Ctrl+Shift+I) and the empty Library's "Import photos…" open
  the new import window. Its Sources column lists the cards and cameras
  inserted first (by label and capacity, refreshed as they come and go),
  then recent folders, favourites and "Choose a folder…"; several sources can
  be ticked, and the first card is ticked as it opens. A card inserted while
  the window is closed shows a toast that opens it on the card. Import copies
  a card into the Library and adds a folder where it is.
- A raw shot in portrait is shown and exported upright: a `flip` step, as
  darktable's, applies the camera's orientation. It can be set by hand
  (none, 90° clockwise or counter-clockwise, 180°, mirror), and a
  darktable edit's orientation carries over. A darktable edit's drawn
  masks do not follow a turned image yet.

## [0.67.0] - 2026-11-07

### Changed

- A panel's tab dragged to another area of the window now offers the same
  drop zones as inside one area: join a group of tabs, split it on a side, or
  slot the tab between two others. An area a panel cannot go to shows why.
  Dialogs keep their buttons in view when the window is short.

## [0.66.0] - 2026-11-07

### Added

- An import is one undo step: Edit › Undo (Ctrl+Z) with the Library shown
  takes back the photos an import added, with their darktable edits, and
  Redo puts them back. Files are never touched: copies stay in the library
  folder.

## [0.65.0] - 2026-11-07

### Added

- After copying photos from a card, the import says whether the card is
  safe to format: every photo on it is in the Library with a checked copy,
  or how many are not. Helios never formats the card itself.

### Changed

- A card or folder taken out during an import no longer fails every photo
  left: the import pauses, says "Reinsert EOS_DIGITAL to go on" (with the
  card's name), and goes on by itself once it is back. It can still be
  cancelled while it waits.
- Copying photos into the library reads each one from the card only once:
  the copy is checked against what was read, then takes its name. Imports
  from slow cards are faster for it.

## [0.64.0] - 2026-11-07

### Added

- A template's source can now take an image, a picture or a raw: a raw
  file then goes through its sensor data (levels, white balance,
  highlights, demosaicing and camera colours) before the rest of the
  network, instead of its embedded preview.

### Changed

- A raw now opens brighter, as darktable develops it by default: +0.7 EV,
  with the exposure compensation set on the camera taken back. Pictures
  keep their exposure as they are.
- "Develop (preview)", "Batch export", "Import, cull, de-duplicate",
  "Portrait retouch" and a new blank workspace now show and edit a raw
  from its sensor data, as "Develop one image" does, instead of its
  embedded preview. A workspace made before keeps its network: make a new
  one from the template to get this.

### Fixed

- A darktable edit imported with a raw now applies its white balance,
  highlights, demosaicing and input colour settings in every workspace that
  develops raws, not only in "Develop one image"; its white balance was
  left out everywhere before.
- Exporting a raw now always develops its sensor data, at its full size,
  as the darkroom shows it. It is never exported from the small preview its
  camera embedded: a workspace that cannot develop raws fails that photo
  and says why.

## [0.63.0] - 2026-11-07

### Added

- Export photos from the library: File > Export… (Ctrl+Shift+E), the
  Library's context menu or the palette writes the selected photos, or every
  photo the library shows, as JPEG, PNG or TIFF, in the colour space, size
  and file names you choose. Each photo is an export of its own under one
  "Export N photos" job, in the jobs centre and the Queue panel; a photo
  that fails is listed in the Log panel with the reason, the others still
  written, and the end offers to open the folder. A new "Batch export"
  workspace template opens on your picks with the export ready.

## [0.62.0] - 2026-11-07

### Added

- File > Import from → darktable library brings in the photos of a darktable
  library (darktable 4.0 to 5.6): pick darktable's configuration folder, and
  each photo comes with its stars, reject, colour labels, tags, title and
  description, its edits through its sidecars as before. The library is only
  read, from a copy while darktable is running; photos on a drive not plugged
  in are counted in the Log panel.

## [0.61.0] - 2026-11-07

### Changed

- Helios Dark and Light draw far fewer lines: panels have no outline, so
  where the image meets a side panel a single thin line is left. The line
  between two panels of one area, and the scroll bars, show only under the
  pointer.
  
  The drag cursor now shows on hover only where dragging is the only thing
  to do (elsewhere it appears once the drag starts), splitters show a split
  cursor, and a name too long for its row ends with "…" with the full name
  under the pointer.

## [0.60.0] - 2026-11-07

### Added

- Plugins can now add importers: each appears under File > Import from, asks
  for the folder or file it reads, and brings the photos into the library with
  the ratings, labels and tags it knows, without overwriting what the library
  already holds; what it found and left out is listed in the Log panel.

## [0.59.0] - 2026-11-07

### Added

- Importing photos is always within reach: File > Import… (Ctrl+Shift+I),
  an "Import photos…" button in the empty Library and Filmstrip, and files
  or folders dropped on the window. A workspace without an import source
  asks where the photos go (referenced in place, or copied into the library
  folder) and can remember the answer. Imports also bring each photo's
  darktable edits (its `.xmp` sidecars, duplicates included) in as versions,
  on by default; what darktable had that could not be applied is listed in
  the Log panel, which now shows import reports. The Vault panel is now
  called Library.

### Fixed

- In a narrow side bar, the Masks panel keeps each row's eye and lock in
  view, and the Vault's search bar and empty-library text wrap instead of
  running past the panel's edge. A macro's buttons in the Modules panel wrap
  under its name the same way.

## [0.58.0] - 2026-11-06

### Changed

- Helios moves to the latest egui-pop. Every draggable shows a cursor for its
  kind of drag, panel content no longer shifts when hovered, and Helios's own
  lists (queue, parameters, modules, decisions and others) scroll with Page Up,
  Page Down, Home, End and the arrows, their bars in the theme's colours.
  An undo group a command opens is now one step of the image's history, and
  the default themes give plots Rerun's grid and time cursor.

## [0.57.0] - 2026-11-06

### Added

- Experimental: with workshops on, the Workshops panel lists the workshops
  Helios ships, your library's and the workspace's, finds them by what you
  want (the name first, then the keywords, then the intent), applies one
  from its row, and shows an applied workshop's sliders with their targets
  and an "Aim again" button that aims it on the open image as one undo
  step. Agents get `helios_workshop_suggest` and `helios_workshop_aim`.
- Experimental: with workshops on, "Save as workshop…" in the Modules panel
  turns a macro into a workshop: a form asks what it is for, its keywords
  and, per slider, a target the image should measure (prefilled with what
  the open image measures now), saved as the macro's next version in one
  step that Ctrl+Z takes back. Publishing it to your library still asks
  first. Agents get `helios_workshop_save`.

### Changed

- Helios looks like Rerun by default: Helios Dark and Helios Light take the
  Rerun viewer's colours, corners and sizes (near-black or white neutral
  greys, Rerun's blue as accent; values from its re_ui, MIT OR Apache-2.0),
  and which one shows still follows the system's light or dark mode. The
  previous look, warm greys with the sun gold accent, stays available as the
  Helios Classic Dark and Helios Classic Light themes (System › Themes, or
  "Theme: Classic Dark" in the command palette).

## [0.56.0] - 2026-11-05

### Added

- Experimental: with workshops on, the `workshop.apply` command (and the
  `helios_workshop_apply` tool for agents) inserts a workshop after the node
  the image is shown from, its sliders aimed on the open image, as one step
  that Ctrl+Z takes back whole; with workshops off, agents are told which
  setting turns them on.
- Experimental: a macro's file may carry a workshop block, what it is for and
  the brightness or clipping each of its sliders aims at, so a workshop gives
  each image its own values. Agents see it in the description of the shipped
  composites.
- Experimental: Helios ships a first workshop, Lift midtones (an exposure then
  a tone curve), whose brightness is aimed so that the image's midtones land
  at the same level whatever the photo; with workshops off it is a plain
  macro in the graph's Add menu.
- Experimental: a Workshops setting (Interface, Experimental, off by default)
  adds a Workshops panel, empty for now, at the next start; it will find,
  apply and aim macros by what they are for. `helios-gui --set KEY=VALUE`
  gives a setting for one run, such as `--set interface.experimental.workshops=true`.

## [0.55.0] - 2026-11-04

### Added

- The file picker lists the system's folders (Desktop, Documents, Pictures...)
  and the mounted drives in its side bar, lets a bookmark be renamed or moved,
  and has more keys: Alt+Left and Alt+Right for back and forward, Ctrl+H for
  hidden files, F5 to read the folder again.
- Help > Report a problem (also in the command palette and the About dialog)
  opens a new issue on Helios's GitHub repository in the browser, already
  filled with the version and the platform.

### Changed

- The keyboard goes further: the widget the keyboard focuses shows a ring,
  toolbars, the activity bar and the status bar are each one Tab stop whose
  tools the arrows go through, Shift+F10 or the Menu key opens the focused
  widget's context menu, F10 opens the menu bar, and Ctrl+Page Down and
  Ctrl+Page Up go to the next and previous tab of a panel group.
- In the History panel, a snapshot not saved yet keeps its own name, followed
  by "(not saved yet)" in italics, and its tooltip says it is kept at the
  edit's next save. Agents reading the history get a `pending` flag on each
  snapshot instead of a name to parse.

## [0.54.0] - 2026-11-04

### Added

- Hovering a step or a snapshot in the History panel shows the image as
  it was there, with what differs in the tooltip; moving off it shows the
  live image again. Nothing is changed or saved by a preview.
- Macros: Publish… in the Modules panel copies a macro's version into
  your library (`<config>/composites/`), and every workspace's graph
  offers it in its Add menu, under "Macros ›". A dialog asks first and
  says where the file goes: publishing is not undone (remove the file to
  take it back), and a later change is published as a new version.
  Agents use `helios_macro_publish` (with `dry_run`); the file is written
  only once you accept.

## [0.53.0] - 2026-11-04

### Added

- Macros: folding a macro changed while open asks what to do with the
  changes: save them as the macro's next version (the default), expose
  them, discard them, or keep it open; each is one undo step that keeps
  the image's look. Other nodes on the macro keep their version, and the
  Modules panel offers them the newer one ("Update to 2"), carrying their
  values by name. Agents pass `changes` to `helios_macro_fold`.

### Fixed

- The graph's edits (add, connect) know the workspace's own macros: a
  second node of a macro made in the workspace can be added and wired.
- Macros: moving a macro to another version (Update, or a new interface)
  keeps the image's values that did not need to change; they went back to
  the macro's defaults on the desktop.

## [0.52.0] - 2026-11-04

### Added

- History snapshots: "Take a snapshot" in the History panel names the
  edit as it is, kept with the image once the edit is next saved (shown
  "not saved yet" until then). A click restores it as one step that Undo
  takes back, with a toast saying so. Agents have
  `helios_history_snapshot` and `helios_history_restore`.

## [0.51.0] - 2026-11-04

### Added

- Macros: Interface… in the Modules panel (and next after making a macro)
  chooses the parameters a macro shows, with their names, labels, groups,
  ranges and defaults, saved as a new version of the macro as one undo
  step that keeps the image's look. Agents have
  `helios_macro_interface`.
- The Parameters panel shows a macro's parameters under the groups its
  author gave them, each heading folded and unfolded by a click.

## [0.50.0] - 2026-11-03

### Added

- Macros: Ctrl+G in the graph (or Make macro… in the Modules panel) packages
  the selected nodes as one node, keeping the image's look; Ctrl+Enter opens
  it in place or folds it, Ctrl+Alt+G dissolves it. Each is one undo step,
  and agents have the same as MCP tools.

## [0.49.1] - 2026-11-03

### Fixed

- Editing the workspace's network with an image open (adding or removing
  a node, a reset, an import) no longer clears the image's undo history:
  the image stays open through the new network with its values, and the
  edit can be undone like any other step.

## [0.49.0] - 2026-11-03

### Added

- A composite file can now say how each parameter it exposes is shown: a
  label, a description, a unit, a section, a narrower range, a soft range,
  the options a choice keeps and a default. Exposed sliders also keep the
  inner module's unit, steps and soft range.

## [0.48.0] - 2026-11-03

### Added

- What Redo would have made again is no longer lost when a new step
  follows an undo: the History panel's "replaced" toggle shows those
  steps, and a click on one brings the edit back there.
- The History panel's "Undo this step" takes back one step of an image's
  edit alone, even under later steps, as long as none of them changed the
  same values; it is then on the redo list. Agents reach it as
  `history.undo_step`.

## [0.47.0] - 2026-11-03

### Added

- A workspace template may say which images its library opens on: a
  `library.query` with a minimum rating, colour labels, flags and tags (the
  picks only, for instance), checked against its schema. The workspace's
  library settings (File › The workspace's library) take it as typed in the
  search field, `flag:pick rating:3`, and an undo takes it back.

## [0.46.0] - 2026-11-03

### Added

- A new built-in workspace template, "Develop one image", develops a raw file
  from its sensor data rather than from its embedded preview: its levels,
  white balance, highlights, demosaicing and camera colours, then exposure
  and a tone curve. "Develop (preview)" stays for JPEG, PNG and TIFF pictures.
- A workspace template can now say that its image is a raw file's sensor
  data rather than a picture: its network then starts from the raw itself,
  with the camera's levels, colour filter, white balance and colours handed
  to the modules that develop it.

## [0.45.0] - 2026-10-29

### Changed

- `helios import-darktable` now keeps a darktable sidecar whose photo is
  missing from its folder, instead of only listing it: the vault keeps its
  whole text and what the import made of it, so nothing a darktable user had
  is lost.
- A darktable edit set to a mode Helios does not have yet (highlights
  reconstruction other than clip, a demosaic method other than RCD or
  Markesteijn, sigmoid's RGB ratio) is still applied with the closest mode
  Helios has, and now says so: the import report lists it under
  `substituted`, with the mode asked and the mode used, the history step
  records it, and the import's warning names it.

## [0.44.0] - 2026-10-29

### Added

- The file picker shows a preview of the selected file: images, text,
  Markdown and folders, and the system's thumbnails for other files, RAWs
  included where the system has a thumbnailer for them.

### Changed

- When the History panel cannot undo, redo or jump to a step (a drag still in
  progress, a step that is not yours), it now says why in a short notice.

## [0.43.0] - 2026-10-29

### Added

- Agents can hold the places and modes of the desktop that has a workspace
  open, with the new `helios_context_hold` and `helios_context_release`
  MCP tools: while held, moving to another place or mode is refused with
  the agent's reason. `helios_context_read` lists the holds.
- Sub-workspaces can be entered: a double click on one in the graph, `I`
  with the graph focused, quick open or `subworkspace.enter` shows its
  nodes only, in the Graph, Modules and Parameters panels, its name in the
  breadcrumb and a layout of its own. Inside, a value of a node outside
  it cannot be changed, by the user or an agent; `U` goes back up. A
  sub-workspace deleted while shown, or gone when the workspace opens
  again, is left with a notice.
- Tips: on the desktop, a small card now and then teaches one thing about
  Helios (the command palette, full screen, the zoom keys, typed values,
  ratings and picks, the mask display, profiles...), showing the keys as
  you bound them. A tip for a command you already use never shows, and
  none comes twice in a day; "Got it" dismisses one for good and "No more
  tips" all of them. Help > Tips… lists every tip. In English and French.

## [0.42.0] - 2026-10-28

### Added

- A batch running on a node can now be steered while it runs:
  `helios control workflow-cancel`, `workflow-retry`, `workflow-prioritize`,
  `workflow-pause` and `workflow-resume` (and the matching MCP tools)
  cancel or retry some of its images or all of them, move images to the
  front or the back of the queue, and pause or resume it; a paused batch
  stays paused when the node restarts.

### Changed

- Ctrl-C on `helios batch` attached to a node now cancels only its own
  images: images another client added to the same run go on.

### Fixed

- A PNG tagged Rec.2020 by its cICP chunk with the 10- or 12-bit BT.2020
  transfer code, as video tools write it, is now reported as Rec.2020 rather
  than by its raw code points. Its colours were already read right.
- Colours on the edge of an export's colour space, such as the pure blue of a
  loaded sRGB picture, are now written unchanged. The rounding in colour
  profiles places them a hair outside the space, and the gamut mapping then
  drained part of their saturation: a reloaded sRGB blue exported again came
  out a duller, greener blue.

## [0.41.0] - 2026-10-28

### Added

- Help > About Helios opens a dialog with Helios's logo, version, licence and
  source code link, and a "Copy version info" button for bug reports; the
  system menu's About opens the same dialog. Agents read the same facts with
  the `about.read` command, and scripts open it with `about` instead of
  `workbench.about`.

## [0.40.0] - 2026-10-28

### Added

- The graph view's add menu offers composites (such as the masked
  adjustment) next to the modules, each at its newest version.
- Selecting a node in the graph view brings up the Parameters panel, opening
  it again if it was closed, so its settings are at hand.
- The graph view keeps the wire style you picked (curves, orthogonal or
  straight) from one session to the next.
- Agents edit a workspace's network node by node through the MCP server:
  connect, disconnect, move, add, remove and paste copied nodes, each one
  step they can undo, with a dry run. When a desktop holds the workspace
  open, the edit shows in its graph view at once and is one step of its
  Edit > Undo.

### Changed

- `helios batch` now hands its images to the node as one batch the node
  works through itself: running the same batch again only exports what is
  new, and with `--vault` a batch interrupted or cut short by a crash is
  finished by running it again, writing no file twice (`--again` starts
  over). A batch that needs a person to answer a decision now ends with the
  images left reported, instead of waiting.

### Fixed

- A node added in the graph view (or by an agent) is kept while it waits
  for its wires, instead of the addition being refused; only the nodes the
  image or an export reads from need every input wired.
- The graph view's node headers follow what the viewport renders: a node
  reads done as soon as the tiles on screen are computed instead of idle
  until a full-size render, and says cached when it was served from the
  cache without computing.

## [0.39.0] - 2026-10-28

### Added

- An agent's edit through the desktop (a workspace, network, sub-workspace
  or paste tool) is one undo step, named with the agent in the History
  panel. An agent can pass the same `group` name to several calls to make
  them one step labelled with that name; a step that changed several
  values says how many.
- "Undo an agent's last changes alone" in the command palette takes back
  what an agent last did even after you went on working, unless you have
  changed the same values since. Agents undo, redo and jump only through
  their own steps, and can undo one of their batches alone with
  `helios_history_undo` and its `group`.

## [0.38.0] - 2026-10-28

### Added

- A History panel lists the edit's undo steps, newest at the bottom, the
  steps a redo would bring back muted, an agent's named with its origin; a
  click goes back or forward to that step. It sits in the end side bar,
  closed until opened from the command palette. Agents read and walk the same history
  through the new `helios_history_*` MCP tools.
- JPEG, PNG and TIFF pictures now open in the colour space they are tagged
  with (an embedded ICC profile, PNG's colour chunks, or a camera's Adobe RGB
  setting), so their colours are no longer shifted. Untagged pictures are
  still read as sRGB, and the load report says so; a broken profile does not
  stop the load, the report gives the reason.
- A batch kept in a vault now survives its node: started again after a
  crash, the node finishes the batch without writing any file twice, and a
  second node on the same vault takes over the batches of one that died.
  Finished batches are removed after 30 days (`system.workflow.keep_days`),
  or at once with `helios control workflow-forget`.
- An undo, a redo or a jump that takes back a change made in another place
  (the library, the darkroom, a workspace's network) says where in a toast,
  "Undone in <place>", with Go there to go back to it.

### Changed

- Colours an export's colour space cannot hold (for instance the most
  saturated reds and greens of a wide-gamut edit, exported to sRGB) now keep
  their hue and lightness and lose only saturation, instead of each channel
  being clipped on its own, which shifted hues. Colours the space can hold
  are written unchanged.

## [0.37.0] - 2026-10-28

### Added

- A node can now take a batch as a run of the workflow level: each image is
  exported by the node itself, retried when a second try may help, and
  followed per step, and submitting the same batch again redoes nothing that
  is done. Output file names are decided once, when the batch is submitted.
- Agents can read and use the clipboard through MCP: `helios_clipboard`,
  `helios_copy` and `helios_paste` copy from and paste into the desktop
  holding a workspace (a parameter, the graph, the masks, the library),
  each with a dry run, in a slot of the agent's own: an agent never reads
  or overwrites what you copied unless you allow it.
- Files and images now go between Helios and other applications. Edit ›
  Copy files puts the selected images' files on the clipboard as a file
  manager copies them; Edit › Copy the image puts the edited image,
  rendered whole, there for an image editor or a chat. Edit › Paste from
  other applications imports files a file manager copied, or an image a
  browser or an editor copied (saved as a PNG file in the library folder),
  once you confirm.
- Every panel has an icon: a folded side bar shows its panels as icons
  instead of the first letter of their names.

### Changed

- The Masks panel, the Scopes and the Navigator open as floating palettes
  in a new layout, stacked together against the image's right edge
  beside the side bar, out of the image's centre; they dock back from
  their header and a saved layout keeps where they are.
- Icons are now drawn from the Phosphor icon set, and more commands carry
  one: the culling ratings, flags and next image, copy and paste, import and
  export, the views and more of the mask tools.

### Fixed

- In a floating Masks panel, a row clicked keeps the keyboard: Delete and
  F2 act on it as they do with the panel docked.

## [0.36.0] - 2026-10-28

### Added

- Menus and the command palette show an icon beside the commands it fits:
  undo, redo and reset, opening and creating a workspace, zoom, the culling
  flags, the mask tools and the window's buttons.
- Exported JPEG, PNG and TIFF files now carry the colour profile of the space
  they are written in, so other applications show their colours as Helios
  meant them. PNG files also say their colour space in the newer cICP tag.
- The title bar has layout controls, as in VS Code: a button opening the
  layout menu (arrangements, the side bar's side, the bottom panel's width)
  and one toggle per side bar and for the bottom panel.
- In the darkroom, hovering the status bar's zoom offers Fit, Fill and 100 %,
  and hovering its history offers Undo and Redo. On a narrow window the image
  counts stay in the bar longest; the other items go into its "…" menu.
- Helios follows the desktop's "larger text" setting (GNOME and KDE Plasma on
  Wayland, Windows) for its text size, until you pick a size of your own in
  the settings.

### Changed

- Ctrl+Z in the theme editor now undoes the editor's last change instead of
  the image's. Menus keep their entries aligned in an icon column, with ticks
  and radio dots.
- The interface is now drawn in Inter, with values and code in JetBrains Mono
  NL (no ligatures, digits of equal width), both bundled with Helios.

## [0.35.0] - 2026-10-28

### Added

- Images can be copied from the library grid or the filmstrip and pasted
  into another library: the images it lacks are imported from their files
  once you confirm, and paste special chooses whether the files stay where
  they are or are copied into the library folder. Files and folders copied
  in a file manager can be pasted into the library to import them the same
  way.

## [0.34.0] - 2026-10-28

### Changed

- The mask display (the coloured overlay and the grey mask) is now laid over
  the image on the graphics card, so showing a mask no longer sends the picture
  back to the processor when the edit runs on the GPU.

## [0.33.0] - 2026-10-27

### Changed

- The image view now computes on the graphics card that draws the window and
  shows the result straight from there: an edit made of modules that run on
  the GPU no longer copies the picture back to the processor and up again.

## [0.32.0] - 2026-10-27

### Added

- Drawn mask shapes can be copied and pasted, from the image or the Masks
  panel, onto the same image or another one: pasted shapes are scaled to
  the image's size, and the paste warns when its proportions differ.
- Nodes of the graph view can be copied and pasted, with their current
  parameters and the wires between them: a pasted node whose name is taken
  gets a new one (exposure_2), and paste special can take some nodes only.
- A parameter can be copied and pasted: Ctrl+C and Ctrl+V on a focused
  slider, or Copy value, Copy path and Paste in its context menu. A copied
  value reads as it is shown ("+0.30 EV") and now pastes back, onto any
  parameter of the same kind, as one undo step.

### Changed

- Helios now starts on the Photoshop pointer profile, which egui-pop split
  from its former Adobe one: the wheel pans the image (Ctrl and the wheel
  sideways), Alt and the wheel zoom, a drag pans as the Hand tool does, and
  Shift steps a value coarser and Alt finer. A slider still takes the wheel
  only once focused. A saved Adobe profile is read as Lightroom Classic,
  which stays a choice in the settings.

## [0.31.0] - 2026-10-27

### Added

- vkdt's colour module (`vkdt_colour`): the camera's matrix, white balance
  towards the camera's white (as shot, or set by hand), exposure, saturation
  and highlight clipping. A chain using it leaves out Helios's own white
  balance, since vkdt balances here. It runs on the GPU, and the nightly
  check compares it with vkdt's own render.
- vkdt's film curve (`vkdt_filmcurv`): a Weibull tone curve that compresses
  scene light for display, its colour kept by vkdt's default hue-preserving
  step or applied per channel. It runs on the GPU, and the nightly check
  compares it with vkdt's own render.
- vkdt's colour grading (`vkdt_grade`): lift, gamma, gain and offset per
  channel, applied to all tones alike or weighted by zone (shadows,
  midtones, highlights). It runs on the GPU, and the nightly check compares
  it with vkdt's own render.

### Fixed

- The modules ported from vkdt now carry vkdt's copyright notice and its
  BSD-2-Clause licence, shipped with the source, and each ported file names
  the vkdt sources it comes from.

## [0.30.1] - 2026-10-27

### Fixed

- A slider drag held for more than a second and then cancelled with Escape is no longer left as the latest edit if the application quits or crashes right after.
- Each saved step of an edit now records who made it (you, an agent, a script, or the decision answered on a node) instead of always naming the desktop user or the control client.
- Undo after opening another image no longer reaches the previous image: its steps could write its values into the new one.

## [0.30.0] - 2026-10-27

### Added

- Agents and scripts can bypass a node and bring it back (the MCP tool
  `helios_node_bypass`, `helios control bypass NODE on|off`): the node keeps
  its parameters and the image renders as if it were absent. A bypassed node
  is saved with the image's edit, and a template can place a node bypassed.
- The Modules panel lists the modules of the image's network: a click
  selects one, and its Bypass toggle (or Ctrl+/ on the selected module)
  renders the image as if the module were absent, keeping its settings. A
  bypass is one undo step and is saved with the edit.

## [0.29.0] - 2026-10-27

### Added

- A node's exports now say which node of the graph they render, so the
  desktop can list each node's work on its own.
- The Queue panel now shows the work queued at the selected node: each
  export with its state, since when, its attempts and where it runs, with a
  summary and Cancel. With the "Queue panel without a queue" setting off,
  the panel closes while the node has nothing queued.

## [0.28.0] - 2026-10-25

### Added

- A "darktable classic" keymap package adds darktable's own keys over the
  defaults in one step (F1 for the red label, L for the library, Ctrl+Shift+L,
  R and B for the panels) and comes off the same way; the keys it cannot
  take, and why, are listed in the GUI notes.
- A default keyboard map: function keys F2 to F5 label images beside 6 to 9,
  Space and Backspace step through images while culling, Alt+1, Alt+2 and
  Alt+3 zoom the image to 100 %, fill and fit, Ctrl+B, Ctrl+Alt+B and Ctrl+J
  fold the side bars and the bottom panel, and Ctrl+K Ctrl+S opens the
  shortcuts editor. Culling keys no longer act in the darkroom, and a culling
  key taken away in the shortcuts editor stays away.
- Settings › Appearance has a theme editor: the theme in use edited token
  by token, with each colour's contrast, undo and redo, changes shown at
  once, and the dark and light themes edited as a pair. Themes are opened
  and saved as token files.

### Changed

- The command writing the theme in use with its overrides merged into one
  file is now `theme.exportMerged`: `theme.export` is the theme editor's,
  which exports only the tokens changed. Keys bound to the old name need
  binding again.

## [0.27.0] - 2026-10-22

### Added

- A decision waiting for an answer now shows as a card in the new Decisions
  panel: the model's proposal with how sure it is and why, Accept, Correct
  with a form for the answer, and "accept all above" a confidence. A badge
  in the status bar counts the decisions waiting, and agents answer them
  with the `decision.*` commands.
- A model's proposal for a decision now keeps how sure the model is and why,
  so whoever answers it (in the desktop or through a node's decisions list)
  sees them beside the options.

## [0.26.0] - 2026-10-22

### Added

- The Graph panel shows the workspace's network: move, connect, add and remove nodes, each change one undo step saved with the workspace; node headers show the engine's status, the overview folds nodes into stacks under their principal node, and the selection follows the Parameters panel both ways.

## [0.25.0] - 2026-10-22

### Added

- The first time Helios starts, a small notice asks "Coming from darktable?": one click sets darktable's mouse and wheel habits, another keeps Lightroom's. It never blocks the window, shows once, and the choice can be changed later in Settings › Input.

### Changed

- The wheel scrolls the panels again by default: Helios now starts with Lightroom's mouse habits (Adobe's pointer profile), where a slider takes the wheel only once clicked, so scrolling past sliders never changes a value. A pointer profile you already chose is kept, and darktable's stays one choice away in Settings › Input.

### Fixed

- With a pointer profile whose click zooms the image (Adobe's), drawing a path or clicking a shape's edge no longer zooms the image too.
- A parameter's tooltip now names the finer and coarser keys and when the wheel changes the value as the pointer profile in use has them, instead of always darktable's.

## [0.24.0] - 2026-10-21

### Added

- Settings › Appearance › Fonts sets the text size, from 85 % to 200 %, and the interface and monospace fonts; numbers on sliders no longer jitter while dragged.
- Floating palettes can be stacked together or grouped as tabs, anchored to the window's edges, and resized by dragging their edges.

### Changed

- The mouse now works as in darktable: the wheel over a slider changes it (Ctrl+Alt and the wheel scroll the panel), a middle click on the image cycles 100 %, 200 % and fit, and a double click on the image goes back to where it was opened from. Settings › Input picks another pointer profile, or keeps the wheel over sliders from changing values.
- The status bar starts with where you are, from Helios to the image open in the darkroom, and a coloured chip for each mode on (culling, mask editing, compare). It then shows what matters there: the number of images in the library, the zoom and the history in the darkroom, the picks and rejects while culling. A right click on an item hides it or moves it, for that place.

### Fixed

- Opening an image from the library shows it: the darkroom starts from the workspace's default layout, the image in the centre, instead of keeping the library's grid.
- Keyboard shortcuts now work in a detached panel's window, and a dialog opens over the window you were working in.
- Dock tab labels are no longer garbled after switching between the light and dark themes.

## [0.23.0] - 2026-10-21

### Added

- Agents can export a mask as a grey picture of its values (black where the
  mask is 0, white where it is 1) with the export tool's new `as_mask`
  option, the same grey the mask display shows.
- Press M with the image focused (or use the Masks panel's Show mask button,
  or the palette) to see a mask on the photo: the member or group selected
  in the Masks panel, else the module's whole mask, as a coloured overlay
  or alone in grey. It stays on while you edit, and themes set its colour.

## [0.22.0] - 2026-10-21

### Added

- Part of a workspace's network can be delegated to a named sub-workspace, nested if wanted, and deleted again, each as one undoable step with a dry run; templates and workspace edits carry them, and importing a network copies its sub-workspaces. Entering a sub-workspace comes in a later release.

## [0.21.0] - 2026-10-21

### Added

- A third built-in workspace template, "Develop (preview)", sets exposure and
  the sigmoid tone curve on a picture, with the image large and its
  parameters and scopes beside it. A raw file is developed from its embedded
  preview for now, not from its sensor data.
- Workspace templates opened on the desktop may now use the sigmoid tone
  mapper, which maps scene light to the display's range.

## [0.20.1] - 2026-10-21

### Fixed

- An agent that asks for the running jobs right after seeing a job start on the event stream now always finds that job in the answer.

## [0.20.0] - 2026-10-20

### Added

- Settings > Appearance has an accent colour: pick any colour and the theme builds its accent shades from it, in light and dark.
- The theme editor can preview a draft in its own pane before applying it, generate a palette from one colour, and add font files in a new Fonts tab.

### Fixed

- After switching themes several times, docked panels no longer keep the colours of the other light or dark variant.

## [0.19.0] - 2026-10-20

### Changed

- User kits and themes read from disk are compiled once and kept in your cache folder, so the next start reads them faster. A theme file with a broken or unknown token now loads with a warning instead of failing.

## [0.18.0] - 2026-10-20

### Added

- Helios's light and dark themes are now a pair: Settings > Appearance can follow the system's light or dark mode, or keep one, and View > Toggle light and dark switches between them.

## [0.17.0] - 2026-10-20

### Added

- In a narrow window, the menus that no longer fit in the menu bar move into a "…" menu instead of being cut off, and Alt with a menu's letter opens it wherever it is.

## [0.16.0] - 2026-10-20

### Added

- Agents can read and move a workspace's places and modes through MCP (helios_context_read, _request, _go and _set_mode), each with a dry run and a revision check: a desktop that has the workspace open moves at once, otherwise a desktop opening the workspace later comes back where the agent left it.
- The window now knows where you are and how you work: the library, the darkroom on an image and the workspace's network are places with their own arrangement, and culling, mask editing and compare are modes. A breadcrumb and mode chips in the status bar show them; Alt+Left goes back, Escape leaves a compare or a path being drawn, and View offers the library, the network and culling, whose keys then work from anywhere.
- A workspace opens again where it was left, even after a crash: the same place, the image open in the darkroom again, culling and compare as they were. An image that was deleted or moved since, or a network that is another workspace's, is left out with a message, and the rest comes back.

## [0.15.0] - 2026-10-20

### Added

- The title bar shows the jobs going on, the stack suggestions waiting for
  an answer and the profile in use, in full screen too: a click opens the
  Jobs panel, the Stacks panel or the Profiles menu.
- `Ctrl+K Z` enters zen mode, the image alone on the screen; Escape
  brings the bars and panels back.

### Changed

- In full screen the title bar stays, with its menu, logo and buttons: a
  button leaves full screen in place of maximize. Zen mode (View > Zen
  mode) shows the image alone, Escape brings the workbench back.
- A tab dragged in the workbench shows a ghost of itself under the
  pointer, drawn by the theme's kit.

## [0.14.0] - 2026-10-20

### Added

- The keyboard shortcuts editor can change keys for the open workspace alone
  as well as for every workspace (the default), and says after each key
  whether it comes from the workspace's template, the workspace or you. A
  workspace's own keys are kept with it and undone with Edit > Undo.

### Fixed

- An agent editing a workspace that is open on the desktop now goes through
  the desktop: the change shows at once, is one step of Edit > Undo, and the
  desktop's next save no longer overwrites it. A workspace's files changed
  outside Helios are reloaded as one undo step, keeping what you changed
  meanwhile unless the same part changed on both sides, which a warning names.

## [0.13.0] - 2026-10-20

### Changed

- With a mask group selected, the Parameters panel names its operator by
  its effect (union, intersection, …) with a small preview, and lists each
  member's opacity and inversion on a line of its own, by name, instead of
  "8 values".

### Fixed

- A parameter offered as a list of choices in the Parameters panel now
  opens when clicked; it used to close at once, so its value could not be
  changed there.

## [0.12.0] - 2026-10-19

### Changed

- Helios runs on egui-pop's micro-indicators: status dots, badges, flags
  and swatches are drawn by the theme's kit, with shapes that keep each
  state apart without relying on colour alone.

## [0.11.0] - 2026-10-19

### Changed

- Helios runs on egui-pop's visual kits: every themable part of the
  interface (frames, menus, tables, progress and status indicators) is now
  drawn from the theme's data, ready for deeper themes.

## [0.10.2] - 2026-10-18

### Fixed

- With the interface in another language, Helios's own entries in the menus
  (such as opening a workspace in a new window) now show in that language
  too, instead of staying in English.

## [0.10.1] - 2026-10-18

### Fixed

- The workspace entries of the menu (edit, library settings, reset, save as
  template, add parts) now show a short name instead of a long sentence
  written for agents.

## [0.10.0] - 2026-10-18

### Added

- Every event an agent or a script reads from Helios (the inspect endpoint, the
  MCP tools) now says when it happened, as a wall-clock time and as a monotonic
  time for measuring delays.

## [0.9.1] - 2026-10-18

### Fixed

- Launching Helios from the desktop no longer keeps a busy cursor for
  several seconds after its window is up.
- The window manager's focus setting is read while the desktop starts, and
  a desktop slow to answer no longer holds the window up: past a quarter
  of a second the window opens with click to focus.
- The desktop opens its GPU device while it reads its settings and the
  vault, instead of after, so its window comes up sooner.
- An image named at launch, or handed over by a later launch, is decoded
  in the background: the window opens at once and says "Opening…" in the
  status bar until the image shows. An image that cannot be read is now
  said in the window rather than stopping the launch.
- The library is read from the vault while the window opens, instead of
  before it: a large library no longer holds the window up, and the status
  bar says when it is being read and how many images it holds.

## [0.9.0] - 2026-10-18

### Changed

- A workspace created from "Import, cull, de-duplicate" shows the jobs
  centre beside the filmstrip, so an import's progress is in view while
  culling.
- The Vault panel keeps its search field, import button and marks bar in
  place while the library is empty, instead of showing them only once
  images are imported.

## [0.8.0] - 2026-10-14

### Added

- Hovering a mask handle on the image now says its gestures in the status
  line: what Shift snaps, Ctrl for fine moves, and when they apply a
  double click to reset and the wheel to adjust.
- In the Masks panel, a blur, feather or levels refinement is now a row of
  its own under what it refines: select it to edit its parameters. A
  member wired to two ports of a group shows once per port.
- A template can now ask for values when a workspace is created from it
  (the import source, a file it refers to), and carry an icon shown beside
  its name.
- A workspace can now be edited after it was created, and the result is
  kept: its name, description and icon, its library settings, its keys and
  tools. The File menu saves it as a template (after a review of what goes
  in and what is left out), resets it to its template, and adds parts of
  another workspace or template, each as one step that Undo takes back.
- Agents can now work on a workspace through MCP: list its parts, edit
  it, reset it to its template, add parts of another workspace or
  template, and save it as a template, each with a dry run first and an
  undo after.

### Changed

- A mask member's row now says its inversion and opacity in its group in
  words ("inverted", "opacity 30 %", "hidden"), in the interface's
  language, rather than a bare percentage.
- The Masks panel names a group's operator by its effect (union,
  intersection, subtract from the first, exclude, multiply...) rather
  than its formula, with a small preview of what it does to two shapes.

### Fixed

- A workspace's panel arrangement is saved as soon as it changes, not only
  when Helios closes: a crash or a forced quit no longer loses where the
  panels were.
- The Masks panel's buttons, hints and messages are now translated into
  French: some had been left in English.

## [0.7.0] - 2026-10-13

### Changed

- The Masks panel names the module whose mask it shows, and an empty mask
  now says that the module applies everywhere until a shape or a parametric
  member limits it, instead of showing a lone row.
- The Masks panel's buttons are translated and their hints give the keys
  and gestures that do the same (F2, Delete, drag and drop, C, E, G and P on
  the image); the delete button is now called Take out, as in the row's
  menu, and warns that it is not an undo step yet.
- Taking a group that holds members out of a mask now asks first, since its
  members go with it and taking out cannot be undone yet. Shapes and empty
  groups are still taken out at once.

### Fixed

- The Masks panel now shows a blur, feather or levels applied to a module's
  whole mask on the mask's own row: everything that shapes the result is
  listed.

## [0.6.0] - 2026-10-13

### Added

- A process's inspect endpoint pushes its events as they happen
  (`subscribe` with a kind prefix), and a client that reconnects picks up
  from the last event it saw, told when some were missed.
- Cancel in the jobs centre stops a node's job on that node: a batch run
  by `helios batch` can be stopped from the desktop.
- A node shows the jobs it runs now and the last ones that ended
  (`describe jobs`), so a client that lost touch catches up.
- The desktop follows a running node's jobs (`helios-gui --node
  NAME=INSPECT`): a node's batch shows in the jobs centre with its exports
  under it. When the node goes out of reach its jobs show as lost, then
  catch up once it is back, or leave the list after a minute.

### Fixed

- The batch endpoint's refusal now lists every request it answers, in
  English and French.
- A batch whose `helios batch` process dies no longer shows as running on
  its node for ever: the node ends it as abandoned when the process's
  connection closes, or after ten minutes with nothing asked for it.

## [0.5.1] - 2026-10-13

### Fixed

- A freshly opened library now fills in its thumbnails as they are read,
  instead of waiting for the mouse to move or a key to be pressed.

## [0.5.0] - 2026-10-13

### Added

- The Masks panel and the Scopes can float over the image as palettes:
  float them from their tab, drag them by their header, dock them back on
  a side, and hide them all with Tab. The Portrait retouch template opens
  with the Scopes floating over the image.
- A Navigator panel shows the whole image with a frame around the part in
  view: drag the frame or click elsewhere to move the view, zoom from its
  buttons or the wheel, double click to fit. It can dock in a side bar or
  float over the image.
- Ctrl+P opens quick open: type the name of a module of the image's
  network, an image of the library or a recent workspace, and Enter goes
  there. Every command stays in the command palette (Ctrl+Shift+P), with
  its shortcut.

### Changed

- The histogram now measures the edited image as the pipeline outputs it,
  shows when shadows or highlights clip, and moves the exposure when you
  drag it, as in darktable: one undo step per drag, Escape to give it up.

## [0.4.0] - 2026-10-13

### Added

- The library is a culling tool: a fast thumbnail grid and filmstrip,
  Lightroom's culling keys (0 to 5, P, X, U, 6 to 9) with optional
  auto-advance, picks, rejects, colour labels and tags saved in the vault, a
  search with filter chips, and a Compare panel for two to four images.
- A Duplicates panel lists the exact duplicates an import found and what
  its policy did with each. With the `ask` policy, each file now waits for
  your answer there: keep it as one more copy, or skip it.
- A second built-in workspace template, "Import, cull, de-duplicate": the
  library grid with Compare and the loupe, the stack review and the
  duplicates beside it, a card copied and renamed on import with its
  duplicates asked about, stacks proposed after each import, and the
  culling keys with auto-advance.
- Stacks show collapsed in the library, expanded with S or their chevron.
  A Stacks panel reviews the suggested stacks: each burst or bracket with
  its proposed top image, to accept all, accept only the ones you check, or
  decline.

### Fixed

- A value typed in a parameter's slider is now kept when you click
  elsewhere, instead of being dropped, and the keyboard goes where you
  clicked. In French, the space between a value and its unit is a narrow
  no-break space, as French typography writes it.

## [0.3.0] - 2026-10-13

### Added

- `helios batch` shows on the node it drives as one batch job with an
  export job per image under it, and cancelling the batch there (`helios
  control job-cancel`) stops it: the exports in flight are cancelled, the
  others are not started, and no file is left half-written.
- An import now shows in the jobs centre with its progress, the file at hand
  and a log line per file, and can be cancelled from there (or with Ctrl-C
  for `helios import`): it stops before the next file, keeps the files
  already imported and leaves no half-written copy.
- A node's exports are jobs people follow on its bus, and `helios control
  job-cancel ID` (the `job.cancel` command, also an agent tool) cancels one
  by its id, queued or running, without writing a file.

## [0.2.1] - 2026-10-13

### Fixed

- Closing Helios no longer keeps the window on screen under a busy cursor:
  the window goes at once, and the catalog is closed after it.
- Thumbnails are scaled down as they are read, so a large library no longer
  slows the window while they load.

## [0.2.0] - 2026-10-13

### Added

- The GPU calibration reports as a job once the compute manager is given
  the jobs (`Manager::report_to`): each device's reference modules as items,
  its speeds as log lines, a device that failed as a failed item, and a
  cancel that stops it between two modules.
- The desktop has egui-pop's jobs centre: the Jobs panel and the status
  bar's jobs item with its popover list every background job of the
  desktop's process (an export, a calibration) with its overall percentage,
  "n of m", the current item, the time left, a log console per job and
  Cancel. Helios's status line is now a block of egui-pop's status bar. A
  long export or batch that ends while no Helios window has the focus is
  said on the desktop from the job's end.
- `helios_core::jobs`: background work reports how it goes as `job.*`
  events on the bus (started, progress with done and total, the current
  item and step, log lines, an item failed, finished, failed, cancelled),
  the shape egui-pop's jobs centre folds; a job is cancelled by its id
  (`Jobs::cancel`). `Scheduler::canceller` cancels jobs without holding the
  scheduler.
- An export reports as a job (`job.*` events on its bus): started when
  queued, its render, encode and write steps, a log line with the file
  written, and its end; `helios_export::submit_reported` takes the jobs
  whose `cancel` stops it, queued or running, writing nothing.

### Changed

- The Parameters panel's sliders are egui-pop's slider family, built from
  each parameter's descriptor: Ctrl drags and steps ten times finer and
  Shift ten times coarser, Page Up and Page Down take coarse steps, Home and
  End go to the soft range's ends, Escape gives a drag up without a trace,
  and Enter types a value or an expression of the current one (`x * 2`).
  A logarithmic bar and a picker button follow the module's hints. Every
  finished change runs the `slider.change` step, so a plugin can veto or
  snap it; a drag is still one undo step and steps in a row one group.

## [0.1.1] - 2026-10-13

### Fixed

- The example plugins (exiftool, gphoto2) load again in 0.1.0: they still
  declared that they work only with Helios 0.0.x.

## [0.1.0] - 2026-10-13

### Added

- An agent sets up local AI models through MCP: `helios_ai_*` tools list and
  add providers, route capabilities, try prompts on an image, probe the
  machine, recommend models that fit, pull them as cancellable jobs, bench
  them and install Ollama for the user, step by step and only when each step
  is confirmed. `helios doctor ai` says what is available and why not, and a
  network can ask its decisions through the routing map (`"resolver": "routing"`).
- AI model providers with declared capabilities (Ollama, any OpenAI-compatible
  server, Anthropic, a local command), a routing map from capability or prompt
  to provider and model, and prompts as versioned files that a workflow can
  pin. Local-first: only Ollama on loopback is known until a provider is added;
  keys stay in the system keyring or the environment, images are downscaled
  before they leave, and every call is logged.
- A mask can hold an AI object member: the subject, the sky, a person or
  what a prompt names, found by a model and recorded with the edit, so the
  edit renders the same mask later without asking again.
- Decision nodes can be answered by a model: any program reading and
  answering JSON, or an OpenAI-compatible or Anthropic endpoint whose key
  comes from the environment, applied at once (full-AI) or kept as a
  proposal to accept (AI-assisted), never asked twice about the same pixels
  and capped by `system.ai.calls`. `helios control decisions` and the
  `decision-*` commands and MCP tools let you or an agent ask, review and
  answer; `decide_exposure` is a first decision module.
- `helios-node --batch-control PATH` serves, in every build, the few control
  commands a batch export needs (give a source a file, export, cancel), on a
  socket only its user can open; the other control commands stay in debug
  builds.
- `helios batch` applies a network to many images and exports each one to a JPEG, PNG or TIFF file, optionally on top of the image's darktable sidecar, with one JSON report line per image. A failed image does not stop the others, existing files are never overwritten, and Ctrl-C leaves no half-written file; it works with release builds.
- Path fields in dialogs have a Browse button that opens the system's file
  chooser, or Helios's own folder picker when there is none. Opening a
  workspace uses it and lists the recent workspaces.
- The render cache stays within a memory budget (a machine setting, 2 GiB by
  default): what was used least recently is evicted and computed again when
  asked for, and content still being computed is never evicted.
- An example plugin drives cameras through gphoto2: list the connected
  cameras, take a picture and download it into a chosen folder, with
  progress.
- Nothing is computed twice: a network shares any content it has already
  computed, or is computing, between nodes, branches and simultaneous
  renders, and a parameter change only recomputes what it affects.
- Compute units: Helios lists the CPU and every GPU of this machine
  (software ones off), with per-device settings kept for this machine only
  (enabled, role, priority, thread, memory and cache budgets), a short
  benchmark, and routing of each render to the device that fits, falling
  back to the CPU and saying where it ran. Remote helios-node units can be
  declared and probed; `compute.*` commands drive it all.
- A running node can take another image for its source and export a node to a JPEG, PNG or TIFF file on request (`helios control load-source` and `helios control export`, also as MCP tools). An export renders the network as it was when asked, and an export cancelled while rendering writes nothing.
- darktable's duplicates of a photo (`IMG_0001_01.CR2.xmp` and so on) now
  import as versions of that photo, each kept apart, next to the base edit,
  which stays the one a batch exports. The new `helios import-darktable`
  keeps a whole folder's edits in a vault, listing sidecars whose image is
  missing and importing photos that have no sidecar. A camera file name that
  merely ends in digits is not taken for a duplicate.
- Helios's exposure is now checked against darktable's own render: the same
  image goes through darktable-cli and through Helios, and the results must
  agree within darktable's colour difference thresholds (they agree to
  within a ten-thousandth of a Delta E). The check runs nightly.
- In debug builds, a running node can be driven from the command line with
  `helios control`: render a node, change a parameter, cancel a job, pause
  and resume work, and make a computation or a source read fail once to test
  what happens on errors. A failure injected this way is never cached.
- A network can hold decision nodes: points where a judgment is needed, made
  by an AI, proposed by an AI and confirmed by a human, or made by a human.
  Until a decision is answered, what depends on it waits, without computing
  anything. Every answer is recorded with who gave it, which model and which
  inputs it saw. A saved edit renders again from its answers without asking
  anyone, and asking again keeps the earlier answers.
- Raw files from Fujifilm X-Trans sensors are now demosaiced with
  Markesteijn's method, darktable's default for them, ported from
  darktable: Helios's render of an X-Trans file now matches darktable's to
  within a ten-thousandth of a Delta E. Blown highlights are clipped a
  touch lower, at darktable's level, so that clipped areas match too.
- Raw files from Bayer sensors are now demosaiced with RCD, darktable's
  default method, ported from darktable: fine detail and edges come out as
  darktable renders them, without the colour fringes of the previous
  bilinear method (still available as `method: bilinear`). X-Trans sensors
  keep the bilinear method until Markesteijn is ported.
- Helios's direction is written down: a roadmap with dated decisions, the
  module contract, the internal architecture, a testing strategy built for
  AI-driven development, and GUI notes backed by research on what users ask
  of darktable and its equivalents.
- The desktop speaks the language of your choice: a Language setting
  (System by default, which reads `HELIOS_LANG` then the system's
  language) switches it while Helios runs, and the menus, the command
  palette, panel titles, settings, dialogs and the shortcuts editor follow.
  Helios ships English and French; a missing translation shows English.
- A first Helios window: `helios-gui [workspace]` opens a workspace in a
  VS Code-like shell, with side bars, editors and a bottom panel docked from
  the workspace's saved layout, panels that can be moved to their own
  window, and a command palette (Ctrl+Shift+P or F1) running every action.
  The interface can picture any panel or named widget, and record a video
  of it, by itself (`gui.snapshot`, `gui.record.start`), or headless with
  `helios-gui --snapshot <target> <file.png>`. `packaging/linux/install.sh
  --dev` adds a "Helios Dev" launcher running a source checkout's build.
- `helios doctor display` says what the display offers: the session and,
  on Wayland, what the compositor's colour management supports, with the
  encoding the image is drawn in and why. The desktop's debug bridge says the
  same beside what its window resolved (`helios.display`), and shows
  egui-pop's `viewport` collector.
- Edits are kept as versions in the vault. Two edits made at the same time
  on the same image are both kept, side by side, instead of one
  overwriting the other, and a merge records where it came from. Writing
  the same edit twice changes nothing. darktable edits imported from XMP
  sidecars become versions too, marked as imported.
- Edits are saved as you make them: with a vault, each step (a slider
  released, an undo or redo, a parameter set by an agent, a decision
  answered) is kept at once as a new version of the image, and a long drag
  is saved every second while it goes. Opening the image again, even after
  a crash, continues from the last saved step, decisions included.
- An example plugin reads an image's camera, lens, exposure, GPS position
  and keywords with ExifTool, each value with the tag it came from.
- A network can write files: an export renders a node, converts it to sRGB
  and saves it as JPEG, PNG (8 or 16-bit) or TIFF (16-bit), with the format
  taken from the file name. A file is never seen half written, two exports to
  the same file wait for each other, and a node reports each export and says
  why one failed.
- darktable's exposure module, in manual mode (exposure and black level), is
  the first module ported, with darktable's own formula.
- External plugins (proof of concept): a plugin is any program speaking
  JSON-RPC over its standard input and output, described by a manifest that
  is checked before it runs. Helios starts it when first needed, restarts it
  after a crash without affecting anything else, and holds it to the
  capabilities the user grants (`plugin.list`, `plugin.grant`,
  `metadata.read`, `device.capture`).
- A network can start from files: camera raws (Bayer and X-Trans sensors,
  through rawler) and JPEG, PNG or TIFF pictures. A raw comes in as its sensor
  data, untouched, with its camera's description (maker, model, exposure,
  levels, white balance, color matrix) handed to the modules that read it; a
  picture comes in converted to the working color space. The preview a raw
  carries can be read without decoding the raw, for fast culling.
- Modules can run on the GPU (Vulkan, Metal, through wgpu): a module may
  carry a GPU version of its computation next to its CPU one, and the GPU
  result is checked against the CPU reference before it is trusted.
  Exposure is the first.
- The engine can compute on the GPU: given a GPU device, every step whose
  module has a GPU variant (exposure, blur, sigmoid so far) runs there, the
  rest stays on the CPU in the same network, and the result matches the CPU
  render. A GPU kernel that fails now reports an error instead of crashing.
- When a step cannot run on the GPU, or the GPU is lost, the desktop now says so in a toast, in the interface's language, instead of only recording it; a module that falls back is named once.
- On the GPU, images now stay in GPU memory from one step to the next: a
  chain of GPU modules uploads its source once and reads its result back
  once, and a render's result can be handed over in GPU memory, so a viewport
  on the same device shows it without a copy back to the CPU.
- A headless node renders a network described in JSON, and the `helios`
  command observes it: its state, its events, and waiting for an event, so
  scripts and agents never have to sleep or parse logs. A wait that times
  out says what happened instead.
- Raw files now come out in true colors: an input color module, ported from
  darktable, turns the camera's own colors into the working color space with
  the camera's color matrix. Exposure can take back the exposure bias the
  photo was shot with, as darktable's "compensate camera exposure" does.
- Image processing modules can be written and tested on their own: a module
  declares its parameters, ports and needs, and the framework checks every
  output against that declaration. Contract tests generated from the
  declaration catch non-finite values, renders that differ from one run to
  the next, and tiles that differ from a whole render.
- Jobs declare a priority and what they need (GPU memory, AI calls, a
  destination…): what someone is waiting for runs first, a limited resource
  holds jobs back instead of overloading it, and a job whose needs can never
  be met fails at once, saying why.
- A new "Notify when a long job ends" setting, on by default: when exports
  and batches run from the window, one that takes more than ten seconds
  and ends while you work in another application will say so with a
  desktop notification, finished or failed, in your language.
- Settings are declared once and resolved through layers (defaults, global,
  project, user, run), and every value says which layer it comes from. A
  value set where it does not belong, such as a machine setting in a project
  file, is refused with the reason.
- `helios import` brings a folder, a file or a mounted card into a vault (referenced, or copied with `--copy --into DIR` and renamed with `--rename`), with `--duplicates skip|keep|ask`; `helios stacks` lists, makes and dissolves stacks and asks for, accepts or declines stack suggestions. See docs/library.md.
- With a vault open, the desktop runs the library operations as commands: `library.import` (in the background, as a job, the library filled again when it ends) and `library.stacks.suggest`, `accept`, `decline`, `list` and `dissolve`.
- Hovering an image in the library or the filmstrip now shows its file's size and the day it was last modified, written the interface's way (`25,3 Mio · modifié le 12 oct. 2026` in French).
- Importing is now a library operation: a folder or a mounted card is referenced in place or copied into the library folder by capture date, renamed by a pattern, with its XMP sidecars, as a job with progress. Exact duplicates are found by content, within the import and against the library, and skipped, kept or listed for an answer; nothing is ever deleted. Each image gets near-duplicate signals (a perceptual hash, capture time, exposure, frame number, sharpness).
- Library: `helios-gui --vault FILE` shows the vault's images as a grid (the
  Vault panel) and a filmstrip, with their thumbnails (a raw file's embedded
  preview). Rate them 0 to 5 or reject them (keys 0–5 and R, as in
  darktable's lighttable), toggle color labels, and move with the arrows; the
  changes are written to the vault, audited like any other.
- Helios now keeps a log file and writes a crash report when it fails, both
  in your state directory (`~/.local/state/helios` on Linux). Nothing is
  sent anywhere: after a crash, the next start offers the report, and
  Help > About Helios says where both are.
- A brush stroke mask, `mask_brush`: darktable's brush, a curve painted with
  a round brush whose radius, hardness and density change from point to
  point. The drawn shape masks (circle, ellipse, gradient, path, brush) can
  now be used in a network description too.
- Drawn masks are edited on the image: the mask's shapes are outlined, the
  selected one has handles to move, size, rotate and feather it (Shift
  snaps the angle, Ctrl moves finely, Escape cancels, each drag one undo
  step), paths gain and lose points, and new circles, ellipses, gradients
  and paths are added with `C`, `E`, `G` and `P` or the `mask.*` commands.
- Mask modules build darktable's flexi mask groups as a network: `mask_combine` folds up to eight masks with one of seven operators (maximum, screen, minimum, product, sum, difference, exclusion), `mask_feather`, `mask_blur` and `mask_levels` refine a member or a group, and `mask_blend` applies a module through the finished mask.
- A parametric mask, `mask_parametric`, selects pixels by ranges of luminance, red, green, blue and perceptual lightness, chroma and hue, each with a feathered edge and its own inversion, as darktable's parametric masks do. Connect it to a module's input or to its output to mask on either.
- The drawn-mask parity job also builds darktable's flexi masks pull
  request at a pinned commit: it renders two flexi fixtures and every
  classic one again (which darktable migrates to flexi masks as it reads
  them), and keeps darktable's own decoding of the fixtures' masks, which
  a test compares with what Helios reads.
- Drawn masks imported from darktable are checked against darktable itself:
  a bench box job renders hand-made sidecars (one per shape kind, two
  groups) on raws of the corpus with darktable-cli, built from a pinned
  upstream commit, and with Helios, and compares the masks in Delta E.
- A raster mask, `mask_raster`, reuses the mask of one module in another, optionally inverted and scaled, as darktable's raster masks do. The reused mask is not computed again, and stays the same in tiles and previews.
- A model can answer an AI object mask: your own program reading JSON and
  writing a PNG, or a local server speaking the same JSON, picked by name
  per mask member. Nothing is configured by default, and a model that finds
  nothing or fails leaves the mask as it was and says why.
- Each row of the Masks panel shows its member's icon and ends with an eye
  and a lock: the eye turns the member's opacity off or back on, the lock
  keeps it from moving or leaving the mask and its shape from being
  edited on the image (a locked group keeps its members). A row's context
  menu acts on the row right-clicked, and a rename starts from the plain
  name.
- Masks can be drawn: circles, ellipses, linear gradients and paths (polygons
  or Bézier curves), each with a feather, an opacity and an inversion,
  combined with the other mask members by every group operator. Shapes are
  placed in image pixels, so they stay put at every zoom and crop, their
  edges are anti-aliased, and parts of the image away from a shape cost
  almost nothing to render.
- The Masks panel shows an AI object member with its own icon, and the
  Parameters panel what it looks for (the kind of object or a prompt, and
  which model to ask); changing it asks again.
- A Masks panel shows the selected module's mask as a tree of groups and members, with their icons, operators, inversion and opacity, kept up to date with the image and the Parameters panel. Selecting a member there selects it on the image and back; members are renamed with F2, inverted, faded, reordered or moved between groups by drag and drop, deleted, and new shapes or parametric members added.
- `helios-mcp` lets an AI agent drive a running node with the same verbs as
  the `helios` command: read its state and events, wait for it, render,
  change parameters, inject faults, and read every module's parameters and
  ports from its manifest.
- New workspace from template: pick a template by its scenario and a
  directory, and the workspace opens with the template's network, panels
  and keys; an image opened there goes through the template's network.
- Every node reports the same normalized status (idle, stale, running, done
  or failed, with its load), ready for the node headers of every surface; the
  graph also proposes principal nodes and stacks, so a large network can be
  shown as an overview.
- Normalized dialogs: confirmations, forms, pickers, menus and notices are
  drawn by the shell alone, the same way everywhere from the theme's tokens
  (a test fails if a panel draws its own). A destructive confirmation is
  named by its verb, in the danger style, with the focus on Cancel; warnings
  and errors show as toasts. `dialog.current` and `dialog.answer` let an
  agent read and answer any dialog, `dialog.assumeYes` confirms by policy
  for scripts. Detached panel windows get Helios's frame.
- A module may declare optional inputs: left unconnected, the module gets an empty image in their place and the render goes on, so one module can take a variable number of members up to a fixed maximum.
- Parameter widgets: the Parameters panel shows each node's values as
  widgets generated from their descriptors: sliders over the soft range
  (drag, wheel, arrows, double click to reset, Enter to type a value with
  its unit), toggles, lists and fields. A drag is one undo step and keeps
  agents off the value meanwhile; a value changed from its default, moved
  by someone else (and who) or held by another's gesture is marked; the
  context menu resets or copies the path or the value.
- Modules can now speak photography: raw mosaics with their Bayer or X-Trans
  pattern, what the camera recorded (levels, white balance, color matrix,
  exposure) offered as context a module declares, and the color spaces of
  the pipe, which works in linear Rec.2020 like darktable.
- A plugin's manifest now gives a title and a description, and the plugin can translate them, with its commands' titles, in its own catalogues; a catalogue that tries to change another plugin's or Helios's text is refused. The ExifTool example plugin ships English and French.
- A first workspace template, "Portrait retouch": an exposure brightened
  through a feathered mask, the Masks panel and the parameters docked, the
  mask tools at hand, in English and French.
- A profile can differ per system or per machine: a bigger font on the
  laptop, another shortcut on macOS. Its parts may hold variants for a
  system (`macos`, `linux`, `windows`), a high-density screen (`hidpi`) or
  a machine named once in `machine.toml` in the config directory; Helios
  applies those that match where it runs, the most specific last, and
  `profile.resolved` says which values came from which variant. Variants
  for other machines stay in the file, travel with an export and show in an
  import's diff; `profile.export` with `this_machine` writes only this
  machine's view.
- Profiles. Your theme, your own shortcuts and your panel layout can be
  saved as a profile (`profile.export`), read back on another machine
  (`profile.import` shows what would change, `profile.import.apply`
  applies it), and chosen by name (`profile.use`); each workspace remembers
  its profile. Profile files are readable text and never carry secrets: an
  export that would is refused. A panel you closed now stays closed when a
  layout is restored.
- A camera raw can now be developed from start to finish: two new modules,
  ported from darktable, prepare the sensor data (black level and scale) and
  demosaic it (bilinear, Bayer and X-Trans), reading the camera's levels and
  filter pattern on their own. A raw goes through to an exported picture.
- A loaded raw says where its image sits on the sensor: the full photosite
  grid and the corner of the crop kept. darktable's drawn masks are placed
  on that grid, so a mask read from a sidecar lands where it was drawn.
- Previews: any part of a network can be rendered at a reduced scale, half
  or a quarter of full resolution, and look like the full render reduced.
  Sizes in a module (a blur radius) are given in full-resolution pixels and
  follow the scale on their own; previews and exact renders are cached
  apart. A Gaussian blur is the first module to use it.
- `helios sandbox new|start|stop|clean` gives a node its own directory,
  settings and sockets in one command each, and an agent can do the same from
  MCP. A sandbox is never created over a directory holding something else, and
  only a directory marked as a sandbox is ever removed.
- Background work runs as named, cancellable jobs, announced when they are
  queued, start and end; `helios inspect wait-idle` returns as soon as nothing
  is left to do, and the number of jobs run at once is a machine setting.
- Scopes: the Scopes panel shows a histogram, a waveform or an RGB parade of
  the image, in stops (where exposure and clipping read best) or linear,
  switched from the panel or the palette ("Scopes: …").
- The desktop's foundations, ahead of its window: every action is a named
  command that a menu, a key, the palette, an agent or a test runs the same
  way, each run remembering who asked; keys are resolved by the framework in
  layers (yours over the workspace's over the defaults over what modules
  suggest), can be removed for good, and conflicts are listed; panels are
  declared and a workspace's arrangement is saved and repaired when panels
  or screens change.
- `helios batch --sidecar --vault FILE` keeps each darktable sidecar it
  applies: the image's darktable edit becomes a version marked as imported,
  and the sidecar's rating (or reject) is kept, but only when the image has
  none yet, so it never overwrites a rating chosen in Helios.
- A raw now develops into a finished picture: the sigmoid tone mapper,
  ported from darktable (its recommended one), rolls the scene's highlights
  off into the display's range instead of clipping them, keeps middle grey
  where it is, and keeps hues. Contrast, skew and the display's white and
  black targets can be set.
- Helios now runs once per user: opening an image or a workspace from the
  file manager, or a `helios://open?path=...` link, while Helios runs hands
  it to the open window, which comes to the front and shows it.
  `helios-gui --new-instance` still opens a window of its own.
- A `stacks.suggest` decision proposes stacks from the import signals: frames close in time (or of one burst) that look alike, brackets included, the sharpest proposed on top. Nothing is applied until a person accepts all the groups or some of them, and the answer is recorded with the proposal; the resolver is picked by name, rule-based by default.
- System menu: the Helios logo at the top left of the window (or Alt+Space)
  opens a menu to open a workspace (in a new window) or a recent one,
  switch profile or theme (the one in use ticked), list the keyboard
  shortcuts, act on the window, read about Helios or quit. Menus are now
  declared: panels and plugins add commands to a menu by its id, with keys
  shown from the keymap.
- Tabs move between areas: drag a panel's tab onto another side bar, the
  editors or the bottom panel (or the edge where a hidden one would be) and
  it moves there; the area is highlighted while dragging, or says why the
  panel may not go there (the image and the graph stay in the editors).
  `<panel>.moveTo` does the same from keys, the palette or an agent, under
  the same rules; a saved layout breaking them is repaired.
- A node can also be reached over loopback TCP (`tcp://127.0.0.1:PORT`), for
  systems without Unix sockets: only local connections are served, and each
  must present a session token the node writes to a file only its user can
  read.
- The GUI now takes its theme from the egui-pop library: Helios's dark, light and high-contrast themes are small overlays of egui-pop's, keeping only the viewport surround, node state colours and the danger button. Headless runs settle faster, with no cursor blink or animation.
- Themes. Helios ships Helios Dark (the default), Helios Light and Helios
  High Contrast, chosen from the palette ("Theme: …"). A theme is a Design
  Tokens file (`*.tokens.json`) of named colours and sizes; it can build on
  another and change only a few of its values, and `theme.export` writes
  the theme in use as one file to share. A theme with a mistake still
  works: the faulty values fall back to the dark theme's, and Helios says
  which.
- The Helios logo and name are back at the start of the window's title bar,
  next to the button that opens the system menu.
- Translation catalogs: Helios's commands, panels and module parameters get
  Fluent catalogs in `i18n/`, generated in English from their declarations
  and falling back from a regional locale to its language, then to English;
  `cargo xtask i18n check` reports each language's coverage and stale
  translations. A first French catalog and an accented pseudo-locale
  (`x-pseudo`) are included; the desktop shows them in a next step.
- Value store: every edited value lives at a stable path (`node/…`,
  `settings/…`, `view/…`) with a descriptor from the module's manifest and
  hints (ranges, steps, unit). `param.set` and its siblings set a value or
  a step, say whether a range held it back, refuse a stale write or one
  during someone else's drag, undo by gesture, and announce each change
  with who made it.
- Ratings, color labels, titles and descriptions are changed by commands that
  skip values already stored, keep only the last change of a batch, and record
  who changed what and when; collections are read through cursors, so opening
  one or showing a screen of thumbnails costs one query each, and refreshing
  says exactly which images came in and went out.
- The vault identifies an image by its content, not by where it is: a folder
  import records every copy of a file as a location, a file already known is
  never read again, and a repair scan finds moved or renamed files by content
  while reading as little as it can.
- A vault that was not closed properly (a crash, a kill, a power cut) is
  checked before it is used. If the check fails, the vault opens read-only
  and the error names the latest verified snapshot to restore from; the
  vault keeps its last five snapshots.
- A workflow's journal (which images went through which step, what failed
  and is due again) can be kept in the vault, so it survives a restart and
  lives in the same database as the catalog.
- The vault now records its schema version and upgrades older vaults step by
  step, after taking a verified copy of the database next to it. A vault
  written by a newer Helios is refused with a clear message instead of being
  silently changed, and an upgrade gets past leftovers from old versions
  (stale views, rows pointing to deleted images), reporting what it found.
- Your own settings and each project's can live in the vault
  (`helios-node --vault FILE`): they follow you to any machine that opens
  it. A settings file given the first time is imported once; after that
  the vault's copy is the one used.
- Image viewport: the Image panel shows a node's output on the GPU, a proxy
  first, then the exact visible part in tiles reused when panning, never
  blocking the window. Zoom and position are values moved by mouse,
  `viewport.zoom.*` or an agent, a changed parameter renders again, and
  `gui.snapshot` of `viewport.scene` saves the data before the display
  transform. `helios-gui --image FILE` shows a picture.
- vkdt's local contrast (`vkdt_contrast`): a guided filter on the
  luminance, its blurs computed at lower resolutions, then the detail
  boosted against it. It is the first module made of several kernels, each
  computed, cached and tiled on its own, those reading one image on the
  GPU; the nightly check compares it with vkdt's own render.
- vkdt modules can be described in Helios: their parameter, connector and
  interface files read into Helios manifests and write back unchanged, for
  every module of vkdt. Manifests gained what that took: array and text
  parameters, pixel formats beyond 32-bit float, named channel layouts (a raw
  mosaic, RGBA), ports shaped like another port, and storage buffers.
- The first modules ported from vkdt: its exposure and its unsharp mask
  (`vkdt_exposure`, `vkdt_usm`), each with a GPU variant translated from
  vkdt's shader. A nightly check builds vkdt and compares Helios's results
  with vkdt's own.
- A study of vkdt's module format, with an inventory of its 99 modules, maps
  what vkdt modules declare onto the Helios module contract and lists what
  the contract still lacks to host them.
- Raw files come out with their colors: a white balance module, ported from
  darktable, applies the camera's as-shot balance (or the user's), and a
  highlights module keeps blown areas neutral instead of letting them turn
  magenta.
- `helios doctor display` and the debug bridge say where the image goes with the Wide-gamut preview setting on: `tagged`, `wsi` or `srgb`, with the encoding and the reason.
- A Wide-gamut preview setting (Display, off by default): the image asks to
  be drawn in Rec.2020 with gamma 2.2, so colours outside sRGB are not
  clipped where the window can carry it; elsewhere it stays sRGB, and the
  interface always does. In English and French.
- The Wide-gamut preview setting now shows the image in a wide gamut on Wayland compositors with colour management: tagged BT.2020 with a 2.2 power on KWin 6.3 and later, sway and Weston, Display P3 on GNOME and Hyprland. Colours outside sRGB are no longer clipped there; the interface is unchanged, and elsewhere the image stays sRGB.
- Helios draws its own window frame: a title bar with the workspace's name,
  minimize, maximize and close buttons in the interface's style, a double
  click to maximize, and resizing from any edge. F11 toggles full screen,
  which also hides the title bar.
- A workflow can be applied to many items over time: each item's progress
  through each step is journaled, workers claim items without ever taking one
  twice, a choice skips the branches it did not take, failures are retried
  after a growing delay, and work held by a worker that died is given back.
- darktable's drawn masks come over with a sidecar: a module blending
  through circles, ellipses, gradients, paths, brushes and their groups
  (with each member's inversion and opacity, the mask's inversion, blur,
  contrast and brightness, and the module's opacity) gets the same mask as
  Helios nodes. A mask Helios cannot reproduce exactly (a clone or AI
  shape, a curved gradient, a parametric or raster mask, another blend
  mode...) is never approximated: the module is kept aside, and the
  import's warning says why.
- Sidecars written by darktable's flexi masks (the pull request
  darktable-org/darktable#22553, masks version 7) are read too: groups with
  their operator (maximum, screen, minimum, product, sum, difference,
  exclusion), inversion, bypass and opacity, hidden and disabled members,
  and their blur, contrast and brightness refinement, as a tree of Helios
  mask groups. A later masks version is kept aside with a warning.
- darktable edits can be read: Helios opens a darktable XMP sidecar, decodes
  each module's settings by name with darktable's own description of them,
  and carries the modules Helios has over to its own, with their values. A
  report lists everything else (modules Helios does not have yet, settings
  without a counterpart, older module versions still to migrate), so
  nothing is lost without a word.

### Changed

- Decision nodes can be answered through the AI routing map: a decision
  naming a capability (`segmentation`), or naming no resolver, goes to the
  provider and model routed for it. The OpenAI-compatible and Anthropic
  endpoints of the `http` resolver now share the AI providers' code.
- The render cache now uses at most a quarter of the machine's memory by default
  instead of a fixed 2 GiB; the share, or a fixed size, is a machine setting.
  A render never evicts what it still needs, so a small budget no longer makes
  it compute the same step twice.
- The desktop's own notices (a profile applied, a theme exported, an edit not saved), the Open a workspace dialog, and its refusals (undo while a drag is in progress, a mask member dropped where it cannot go) now follow the interface's language; French is included.
- The viewport's display transform encodes for the target the window draws
  for, instead of always for sRGB: on a target wider than sRGB (Rec.2020,
  extended sRGB) colours outside the sRGB gamut are no longer clipped.
- Helios now follows the desktop's focus mode (focus on click or on hover) from the start, and a vault whose images cannot be listed or imported when Helios opens is reported in the window instead of closing it.
- The window's title bar and edges are now egui-pop's: a menu button at the top left opens the Helios menu (a right click on the title bar and Alt+Space too), the edges are easier to grab on high-density screens, and a "Window frame" setting gives the desktop's own frame back.
- Panels are now placed by egui-pop's workbench: a tab's menu moves, detaches or closes its panel, named arrangements can be saved, switched and reset, and Helios offers an "Image" arrangement (the image and the filmstrip alone) for small screens. Layouts saved by earlier versions open unchanged; the areas are now called the centre, the start and end side bars and the bottom panel.
- Export and batch errors (a file that cannot be written, a format not known, a network with several sources, an image cancelled) now carry a translation key with their English, so an interface or an agent can show them in its user's language; French is included.
- The desktop is now built on egui-pop's application framework: a menu bar, a command palette that ranks commands by a fuzzy match with the recent ones first, a settings window (Ctrl+,) with a shortcuts editor where a key is changed by pressing it, and the window's size and place kept between runs. Dialogs, toasts and menus are egui-pop's; for now a path field browses with the in-app picker only, and a picker is a list of buttons without a search.
- The warning a darktable import gives when it cannot apply some history items now comes with a translation key, each reason translated too, beside its English line; French is included.
- A form's Browse… button opens the new in-app file picker: a click on a file highlights it and Open (or a double click) chooses it, a filter field narrows the list or takes a typed path, and Cancel goes back to the form.
- A brush stroke in the Masks panel now has its own icon (a pencil),
  instead of the generic one.
- A locked path in the Masks panel also keeps its points: none can be
  added, removed or smoothed until it is unlocked.
- A row's menu in the Masks panel now says each command in a word or two
  (Rename…, Invert, Lock or unlock…), in the interface's language, instead
  of the command palette's long titles.
- When the node refuses a request (a file it cannot load, a node it does not have, a job already ended), its answer and the batch's line for that image now carry a translation key beside the English, so they can be shown in the user's language; French is included.
- The Parameters panel shows each parameter's label, description and choices in the interface's language (`exposition`, `noir` in French), from the modules' translations.
- The Parameters panel writes values in the interface's language (`0,50` and `12,5 %` in French), shows exposures signed (`+0.70 EV`), and its tooltips and notices (a value held to its range, a typed value that is not a number) are translated.
- Pickers (move a panel, choose an area...) have a filter field again: typing narrows the list, the arrows move through it and Enter takes the highlighted entry.
- A node read by several others over different areas is now computed once over
  the area they all need, each reading its part of it: a network of 58 mask
  nodes renders about nine times faster with a sixth of the memory, and an area
  inside one already rendered is shown without computing anything.
- The image viewport runs on egui-pop's viewport. 100 % now means one image
  pixel on one screen pixel at any window scale, and the zoom value shows
  100 % there. Zoom in and zoom out walk a ladder of whole ratios (50 %,
  100 %, 200 %...), and the wheel stops at 100 % when it crosses it. Edits
  re-render in tiles, the old image staying on screen until the new tiles
  arrive. New: `viewport.compare` shows before and after side by side
  (before is the edit as it was opened; hold `\` to see it alone), and the
  working-space values of the pixel under the pointer show in a corner.
- A darktable edit that uses modules Helios does not have yet (or a version,
  a blend or a mask it cannot apply) still imports: those steps are kept
  untouched, listed as not applied with their name and version, and one
  warning per sidecar sums them up, instead of being left out. A masked or
  blended step is no longer applied to the whole image, and a damaged history
  entry no longer stops the import. The import report now lists these steps
  under `not_applied`, which replaces `unknown_modules`,
  `unsupported_versions` and `undecodable`.

### Fixed

- Raw files from a camera the decoder does not list (a DNG from a Ricoh GR, for
  one) no longer carry the padding of their metadata in the camera name, so
  the same camera reads and compares under one name.
- Connecting nodes in a network where many nodes read the same inputs no longer slows down exponentially: the check that refuses cycles now looks at each node once.
- The outlines of drawn mask shapes stay crisp on screens scaled to 125 % or 150 %, in the main window and in a detached image window alike. Picturing a part of a detached panel now says it is not supported yet instead of saving a wrong crop of the main window.
- A parameter slider no longer lets its panel scroll on after a wheel step,
  the window's own title bar is hidden in full screen, and the mask outlines
  on the viewport stay sharp at 125 % and 150 % scaling.
- A profile's key bindings now keep where they apply (their `when` clause) and the default keys they take away, and applying a profile says how many bindings changed and which keys conflict.
- A profile's high-density screen variant now follows the screen itself, also after the window moves to another screen, and no longer the interface zoom (Ctrl+Alt+= and Ctrl+Alt+-); focus rings stay sharp at fractional scales.
- GPUs are now opened with everything they allow instead of wgpu's small default limits, so images over 128 MB, such as a 24 MP photo in full precision, no longer fail on a GPU that was chosen to run them. When a driver refuses its own limits, the device opens with less, says why, and work that no longer fits goes to the CPU.
- GPU steps over about 4.2 megapixels, such as a full 24 MP photo, no longer fail: kernels now run over a two-dimensional grid of workgroups instead of a single row capped by the GPU.
- Helios now opens one GPU device per process and shares it between the window and the engine, instead of letting the window open a second one. On Linux with a Vulkan loader older than 1.4.350, two devices could crash the application when one was being opened while the other was in use.
- A failing GPU no longer fails a render. A step whose GPU code fails or runs out of GPU memory is computed on the CPU instead, with the same result, and the event log says which step and why. GPU memory now has a budget per device: when it is spent, older results kept on the GPU are dropped first. A GPU that stops answering or is lost (a driver reset) is restarted once and the render replayed; if that fails, the rest of the session renders on the CPU, and a message says so. No wait for the GPU can hang the application any more.
- Toggling a color label in the library no longer erases a label another
  program put on the image meanwhile, and taking a reject back restores the
  stars the image had. When a rating or label cannot be saved, the library
  shows the saved value again and says why, instead of showing a change that
  was lost.
- The day the library shows for a file's last change is the one of the system's time zone, no longer UTC's: a file saved late in the evening no longer reads as the next day.
- The names and locks given to mask members in the Masks panel are now
  saved with the image's edit, so they are still there after closing and
  reopening it.
- In the Parameters panel, a path's points no longer spill across the
  panel and push its feather and opacity out of view: they show as a
  summary ("12 points") that opens to list them, a point a line.
- The wheel over the Parameters panel scrolls it instead of changing the slider under the pointer; a slider takes the wheel once clicked, or while Alt is held. A held arrow (or a turned wheel) on a slider is now one undo step, and a value being typed lets go of the keyboard when you click elsewhere, so the image's keys work again.
- Rendering a network where several modules read the same inputs, as chained masked modules do, no longer slows down exponentially with the chain's length: each shared step is planned once per render. Six chained masked modules render about three times faster and with a seventh of the memory.
- Raw files whose sensor has masked photosites (many Canon cameras) now take
  their black level from the median of those photosites, as darktable does,
  instead of their mean. Shadows were slightly lifted and tinted before; the
  raw chain now matches darktable's within a Delta E 2000 of 0.14 on average.
- Raw photos previewed at reduced size keep their colours: the sensor data is
  no longer averaged before demosaicing, which mixed red, green and blue
  photosites into grey. Demosaicing now runs at full resolution and the result
  is reduced after it, as darktable does.
- A node started in a sandbox no longer stops when Ctrl-C is pressed in the terminal that started it: it runs until `helios sandbox stop`.
- Selecting a node is no longer an undo step: Ctrl+Z takes back the last
  edit, not the last selection.
- The system menu no longer repeats the window's own buttons: its Window
  submenu is gone.
- A long notice no longer runs under its close button: its text wraps before it.
- Edit > Undo (`Ctrl+Z`) and Redo undo parameter changes again, each one saved in the image's history, and the menu names what they take back ("Undo drag exposure"); they wait while a drag is in progress. The interface settings keep their own undo, in the settings window.
- A batch of rating or label changes is now saved whole or not at all: a
  crash or a failed write no longer leaves a change without its audit entry
  or half a batch applied, and several Helios processes can share one vault
  without failing as busy or recording a wrong previous value.
- Panning or zooming the image is no longer an undo step: undo goes back
  to the last edit, and moving the view no longer saves a new version of
  the edit.
- Raw edits saved by older darktable releases that never touched highlight
  reconstruction now import with the clipping darktable itself gives them
  when it opens them, instead of without it.
- Edits imported from darktable sidecars now run their modules in darktable's pipe order, custom orders and multiple instances included, instead of the order they were last edited in, so they render as in darktable. Modules the sidecar's order does not place are named in the import report.
