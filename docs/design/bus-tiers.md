# Panels display; services decide; bus points have a tier

Status: **decided** (2026-12-05), slice T1 built: this document, the
`TIERS` table and its test, and the panel ratchet in `cargo xtask check`.
T2 to T6 (below) follow one at a time.

Related: [hooks.md](hooks.md) (fact events, hook points and contracts),
[federated-bus.md](federated-bus.md) (what crosses between nodes),
[ui-responsibilities.md](ui-responsibilities.md),
[photo-access.md](photo-access.md) (one service, every consumer), and
ROADMAP.md, "If it is not on the bus, it does not exist" (2026-11-15) and
"Helios runs one bus" (2026-11-16).

## The rule

**A panel displays. Its data come from services, modules and tools.**

A panel or a window holds its view state, its uncommitted edits and its
declarations of interest; it reads read models (egui-pop's read kernel,
a service's published model, the store), asks intents on the bus
(`AppHandle::ask`, `Host::dispatch`) and draws. Anything else belongs to
a service that outlives the panel, serves every view of it and warms up
in idle time.

Code in a panel is business logic, to move to a service, when it:
- reads anything outside its read model;
- loops over the library, or over all the folders or photos, during a
  frame;
- decides a domain outcome (which copy, which render size, what "keep
  best" means);
- talks to a node, a device or a connector;
- owns a thread, a channel, a relay or a subscription.

Prior art agrees: MVVM and the passive view (the view binds to a model
of state and commands, and holds no logic), Elm and TEA (a pure `view`,
effects in `update`), VS Code's tree data providers (the provider owns
data, caching and change events), Android's UI, domain and data layers,
the Lightroom SDK (panels bound to observable tables, work in tasks),
darktable's `process()` kept apart from its `gui_*` functions, and
egui's own advice: keep app state out of UI code, do no expensive work
in a frame, run slow work off the UI thread.

Helios already has every piece a panel needs: egui-pop's `Host::dispatch`
for commands, its `ReadKernel` for keyed, stale-while-revalidate reads
invalidated by facts, `AppHandle::ask` for requests asked while drawing
and heard after, and the journal for facts. The Settings, Storage and
Health pages already follow the rule; the Library does not yet.

### The six exceptions: what a panel keeps

1. **Pure view state:** scroll offset, hover, focus inside the panel,
   the expanded tree nodes, column widths, the chosen sort and size, a
   splitter's position. *Why:* nobody else reads it, and it dies with
   the view as it should.
2. **Uncommitted local edits:** a text field's buffer, a slider dragged
   before the gesture commits (the controls layer's preview and commit),
   a form not yet validated. *Why:* it is not a change until it is
   committed, and the commit is a request.
3. **Declarations of interest:** the visible range, the section open,
   the node expanded, the photo under the cursor
   (`helios.photo.shown`, `.near`, `.hidden`, `.visible`). *Why:* only
   the view knows what it shows; it says so as a view signal, and the
   service turns it into priority and prefetch. A declaration, not a
   read.
4. **Cheap presentation derivations:** formatting, translation, layout,
   icon choice, filtering or sorting rows already loaded, bounded by
   what is shown. *Why:* the cost is O(visible), never O(library).
5. **Per-frame painting and hot paths:** the viewport image, mask
   overlays on the engine's own types, texture upload. *Why:* the
   bus's own exceptions (ROADMAP, 2026-11-15): pixel data and per-frame
   work do not travel as signals.
6. **Optimistic display** of a change the user just made, until the
   service's fact confirms it, provided the change itself went out as a
   request. *Why:* the user sees the result at once, and the truth stays
   with the owner.

## The four tiers

Every point on the bus has a tier: how deep the signal goes.

| Tier | Meaning | Examples |
|---|---|---|
| **view** | windows, panels, layout, focus, a view's own queries and their answers, declarations of interest | `pop.window.*`, `pop.panel.*`, `pop.drag.*`, every `stack.*`; `helios.library.grid`, `.fill`, `.filled`, `.scope`, `.filters`, `.select`; `helios.panels.*`, `helios.display.*`, `helios.caption.*`, `helios.health.badge`; `helios.photo.shown`, `.near`, `.hidden`, `.visible` |
| **intent** | a request a user, an agent or a menu asks, answered by its owner | `pop.command.run`, `pop.command.args`, `pop.settings.changed`; `helios.image.open`, `.close`, `helios.export.start`, `helios.library.write`, `.switch`, `.choose`, `helios.edit.save`, `helios.decisions.answer`, `helios.app.*`, `helios.quit.*`, `helios.values.*`, `helios.param.*` |
| **domain** | the facts and requests of the owners of state: vault, library, jobs, scheduler, engine, photo access, storage, decisions, health | `helios.vault.*`, `helios.edit.saved`, `helios.library.imported`, `.scanned`, `.changed`; `helios.job.*`, `helios.scheduler.*`, `helios.engine.*`, `helios.image.state.*`, `helios.photo.rendition.*`, `helios.decision.*`, `helios.backup.ended`, `helios.health.report`, `helios.volume.*`, `helios.import.ended` |
| **node** | communication between nodes: peers, links, relays, cross requests | `helios.node.*`, `helios.nodes.*`, `helios.control.*`; the cross requests `helios.job.cancel` and `helios.decision.answer` |

The intent tier is apart from the domain tier because a panel **may**
ask an intent but must not listen to raw domain facts. Translators such
as `helios.library.changed`, `helios.import.ended` and
`helios.image.opened` are services' facts on the domain-to-view
boundary: domain points that panels' services turn into what the view
shows.

The tier is not in the point's name: `helios.<subject>.<moment>` names an
area, and one subject can span several tiers (`helios.library.*` has
view, intent and domain points). The table that says it is
`helios_gui::bus_tiers::TIERS`: a point id or a prefix, and its tier,
the longest match winning. The libraries' points are classified there
by prefix too (`pop.*` and `stack.*` are view points, a few `pop.*`
intents excepted) until each library declares its own. The test
`every_point_on_the_desktop_bus_has_a_tier` (helios-gui, `bus_names`)
reads every point the desktop's bus registers (`Bus::points`) and fails
on one with no tier, and on a crossable point that is a view or an
intent point.

## Who may publish or listen at which tier

| Role | May emit | May listen to | May read |
|---|---|---|---|
| **Panel or window** (a panel declaration, a focus screen) | view, intent | view, and the changes of a service's read model (view by definition) | read models (the read kernel, a service's published model), the store |
| **Service** (trees, library reads, decisions, photo access, jobs) | intent, domain, and its read model's view facts | intent, domain, node | anything its owner exposes |
| **Node link, relay** | node, and domain relayed in with its origin | node, domain | none |
| **Crossing** | only points with a `crossable` facet, domain or node tier; **never view or intent** | none | none |

A service bridges the tiers on the one bus: it listens to domain and
node facts and publishes a view fact, or refreshes a read, when its
model changes. The journal keeps the cause chain across the hop. A
remote node's decision, job or folder reaches a panel as **data with an
origin** in a service's read model; a panel never holds a node
subscription.

## Where Helios is off the rule: the gaps

Ranked by value. The panel ratchet's allow list names each offender's
gap.

- **G1. The Library's trees and counts are built or asked while
  drawing.** The folder, date, album, import, keyword and virtual
  folder trees are rebuilt every frame in the Library's sources, and the
  folder counts are asked from the draw and served by the main window's
  pass. Each Library view repeats it. Moves to a tree service that
  builds once, keeps itself from facts and warms in idle time.
- **G2. The Library's `take_*` asks are a side channel outside the
  bus.** About twenty `fn take_*` methods are drained by the main
  window's pass only: no order, no trace, no budget, one window served.
  Each becomes an intent asked with `AppHandle::ask`, heard by a library
  reads service; the `helios.library.fill` and `.filled` pair is the
  template. Other panels' `take_*` drains are the same pattern.
- **G3. The Decisions panel owns node sources and relays:** a node
  runner, relays and a node listener on `helios.decision.*`, a conflict
  read on its own thread, answers to remote decisions. Moves to a
  decisions service, which also shows remote decisions.
- **G4. Compare decides render policy and a domain rule in its draw:**
  the photo kind by extension, the render size, generation bookkeeping,
  and "keep best". The render decisions go to photo access (the view
  declares the keys and pane size it shows); "keep best" becomes a
  command.
- **G5. The import window owns a whole service:** connectors, cameras,
  albums, its scan, glance cache and prefilter, on threads it owns. It
  dies with the window, cannot warm, and a headless node cannot run it.
- **G6. The Queue and Activity panels hold node listeners and relays.**
  The job feed moves to the jobs service.
- **G7. Workshop runs live in the desktop crate:** node calls from a job
  thread, book, record and version writes. Moves to a node job.

## Enforcement

1. **Static ratchet, now (T1).** `cargo xtask check` (the box `lint`
   job) runs the panel scan, `xtask/src/panels.rs`: in the panel and
   window files it finds node talk (`NodeEvents`, `NodeRunner`,
   `Relays`, `helios_inspect::`, `helios_node::`, `.call(`), the vault
   and the persistence layer, SQL, threads and channels the panel owns,
   `pub fn take_*` asks, and trees or counts built while drawing
   (`path_tree::`, `node_tree(`, `date_nodes(`, `dates_passing(`,
   `vfolders_passing(`), and a render decision (`helios_load::Kind`).
   Today's offenders are in `xtask/allow/panels.toml`, one line each:
   gap, file, match, lines. A new match fails; so does a listed one
   that shrank or went, until its line is lowered or removed. The list
   only shrinks. `cargo xtask panels` prints today's matches.
2. **Runtime check, later (T5).** A tier facet on each point, from a
   small contract crate in the bus-contract family; the kernel checks a
   listener's role against the point's tier when it registers, and,
   inside egui-pop's "panel drawing" scope, an emit of a domain or node
   point. Debug builds and tests fail on a violation; release builds
   log it once. The crossing refuses view and intent points.
3. **The dependency rule, last.** Panels move to crates that do not
   depend on the node, the vault or the node's client, so the compiler
   holds the rule (`helios-storage-ui` is the model).
4. **Review rule.** A panel reads read models and asks intents;
   anything else goes to a service; the six exceptions above are the
   only ones.

## Slices

| Slice | Content |
|---|---|
| **T1. Vocabulary and ratchet** | this document; the `TIERS` table and its test; the panel ratchet and its allow list; the ROADMAP entry. No behaviour change. |
| **T2. Tree service, the Physical tree** | a node-local tree service owns the folder tree, keeps it from domain and node facts, warms in idle time and publishes through a read; the sources panel only reads. G1's folder counts and asks go. |
| **T3. The other trees and filter counts** | virtual folders, dates, keywords, albums and imports as kinds of the same service; counts per filter computed off the interface thread, shared by every Library view. |
| **T4. Library asks onto the bus** | each remaining `take_*` becomes an intent asked with `AppHandle::ask`, heard by a library reads service; any window's pass serves it. |
| **T5. Tier facet and runtime check** | the tier contract crate, the capability in the kernel, egui-pop's drawing scope, the libraries' points tagged, the crossing refusing view and intent, the tier in the bus inspector. |
| **T6. Decisions, Queue, Compare** | a decisions service (G3), the job feed in the jobs service (G6), Compare's render asks as interest signals and "keep best" as a command (G4). |

Later, outside this plan: the import window's service as a node service
(G5), workshop runs on the node (G7), and the panel crate split for the
dependency rule.
