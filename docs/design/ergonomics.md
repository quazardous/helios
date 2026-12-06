# Ergonomics: panels, topologies and windows

Words (decided 2026-12-05): a **Studio** is the only word the user sees.
In the code, a Studio is a `StudioGeometry`, the "where" (its windows,
and each panel's window, dock, tab, size and floating state), and one or
more `StudioTopology`s, each a set of panels that work together. A
topology shows only as a link mark on its panels; menus and settings
speak of panels, links and Studios, never of topologies. This page
called topologies "networks" before; "node network" (Helios's nodes)
is another thing.

Status: **decided** (2026-12-03), except the two open decisions listed
at the end. This is the reference for how Helios presents its panels and
windows: where a panel opens, how panels link to each other, what a focus
is and what a window is. It revises the focus model of
[windows.md](windows.md) (a focus is a topology of panels, windows are
containers) and is the yardstick for every presentation change that
follows.

## Why

The owner's rule: **everything is configurable by the user.** No part of
the interface sits in a place the user cannot change, and no shipped
layout is more than a starting point. This is the "no-brainer desk": drag
and drop in every direction, the same panel many times, anywhere, so each
user builds the desk that fits their work.

The trigger was a small bug with a structural cause: Window › Panels ›
Notices opened the Notices panel in the main window's bottom dock even
when the main window was closed. The request to open a panel carried no
origin, and only the main window could host docked panels. The rules
below say where that panel should have gone, and why.

## Prior art

- **Visual Studio:** a tool window reopens at its last known place, docked
  or floating; the layout persists across restarts and named layouts can
  be saved. Floating windows belong to the main window by default.
  ([window layouts](https://learn.microsoft.com/en-us/visualstudio/ide/customizing-window-layouts-in-visual-studio),
  [floating windows](https://devblogs.microsoft.com/visualstudio/take-full-control-of-your-floating-windows-in-visual-studio))
- **JetBrains IDEs:** each tool window has a view mode (docked, undocked,
  floating, or a separate window) and opens in the project frame it
  belongs to.
  ([view modes](https://www.jetbrains.com/help/idea/viewing-modes.html))
- **VS Code:** a command acts on the window it was issued from; editors
  and views can move to an auxiliary window tied to its parent. A tree
  view's drag-and-drop controller resolves the drop by the element under
  the pointer, with the view as the fallback.
  ([custom layout](https://code.visualstudio.com/docs/configure/custom-layout))
- **Unity:** a window opened from the menu appears as a tab; named layouts
  can be saved, loaded and reset.
  ([workspace](https://docs.unity3d.com/Manual/CustomizingYourWorkspace.html))
- **GIMP:** in single-window mode a dialog opens as a tab in a default
  dock; in multi-window mode, in a new floating window.
  ([docks](https://docs.gimp.org/en/gimp-concepts-docks.html))
- **Blender:** workspaces, where any area can show any editor, each
  workspace with its own layout.
  ([workspaces](https://docs.blender.org/manual/en/latest/interface/window_system/workspaces.html))
- **Photoshop:** named workspaces, with a reset to the saved state.
  ([workspace basics](https://helpx.adobe.com/photoshop/using/workspace-basics.html))
- **Apple HIG:** a panel relates to the active window or the current
  selection, and an inspector updates with the selection.
  ([panels](https://developer.apple.com/design/human-interface-guidelines/panels))
- **Trading terminals:** panels carry a colour **link group**, and every
  panel of the same colour follows the same instrument, wherever it sits:
  Bloomberg Launchpad's groups
  ([guide](https://guides.library.upenn.edu/bloomberg/launchpad)),
  Refinitiv Eikon's colour link channels
  ([Side by Side API](https://developers.lseg.com/en/article-catalog/article/side-by-side-api-in-python-an-fx-example-with-interactive-widgets)),
  TradingView's colour-tagged tabs
  ([symbol syncing](https://www.tradingview.com/support/solutions/43000673893-symbol-syncing-between-tabs/)).
  This is the closest model to Helios's topologies (principle 10).

## The principles

1. **Everything is a panel.** Any part (Filters, Explore, Metadata,
   Results, Notices, Activity, Decisions…) can go anywhere: docked,
   tabbed, floating, or in its own OS window, as many times as its kind
   allows. A hand-drawn fixed split is a bug.
2. **A panel remembers its place**, per workspace: its window, dock, tab
   group and size.
3. **Commands act where they come from.** Menus, keys and the bus carry
   their origin window and topology; nothing lands in a hidden or closed
   window.
4. **Context follows focus.** Inspector panels (Metadata, a photo's
   details) show the selection of the last focused provider, wherever they
   are docked.
5. **Named workspaces.** Save, switch and reset them; every window's
   layout is kept, and Reset Layout is always available.
6. **Defaults are a starting point, never a constraint.** Shipped layouts
   (Library, Darkroom, Commander) are templates the user duplicates,
   renames and overrides.
7. **Multiplicity is declared per panel role.**
   - *Multiple:* each instance has its own state and can be renamed
     (Gallery, Compare, Zoom, Explore, a Filters set…). Window › Panels
     offers "New <panel>".
   - *Single:* one instance per app (Notices, Activity, Decisions). The
     menu shows it, or brings it forward at its place; it never makes a
     copy.
8. **Panels link through declared contracts, never by name.** A panel
   declares what it *provides* and what it *consumes* on the bus: a
   Gallery, a Compare or a Zoom provides `photo-in-view` (the current photo
   and the selection), and Metadata consumes it.
   - *Default link:* a consumer follows the last focused provider of the
     contract (principle 4).
   - *Pinned link:* the user pins a consumer to one provider, for example a
     second Metadata always showing Compare's right-hand photo. The panel's
     header names the provider it follows and can change it.
   - If a pinned provider closes, the consumer falls back to following the
     focus, and says so.
   - Contracts are versioned bus points, prefixed by crate (`helios.*`),
     declared in the panel's manifest, so plugins provide and consume them
     the same way.
9. **Drag and drop is declared.** A panel declares the payloads it accepts
   (photos, a folder, a keyword, an album, a version, files from the OS)
   with the command each one runs, and the payloads it offers as a drag
   source. See "Drag and drop" below.
10. **Panels form topologies, independent of where they sit.** A topology is
    a set of panels linked by contracts, with an id, a name and a colour.
    Its members can be in any dock, tab or window, and moving a panel never
    changes its topology. Several topologies coexist. A new panel joins the
    topology its command came from. Each panel's header shows its topology's
    colour chip, whose menu offers *Link to ›*, *New link* and
    *Unlink (follow focus)*. Topologies are named objects on the bus
    (`helios.panels.topologies`), and a panel's topology is part of its saved
    state.
11. **A focus is a topology.** A focus is a named topology of panels serving
    one work intention (Library, Darkroom, Import, Activity, Commander). It
    holds its panels, their contracts and links, its selection and
    context, and its saved layout. **Windows are containers only:** a
    focus's panels can spread over several windows, and one window can
    show panels of several focuses. Commands, undo scopes and the panels
    following the focus resolve through the active focus's topology, not
    through the window. Two Darkroom focuses are two topologies of the same
    template.
12. **A topology has main panels, and one of them is the core.** The main
    panels make the topology what it is, declared by its template (Library:
    navigator and display; Darkroom: viewport and film strip; Import:
    connectors and photos to import; a process activity: its diagram). The
    **aggregation core** is the main panel new panels attach to (Library:
    the display; Darkroom: the viewport; process activity: the diagram).
    Closing the last main panel closes the topology and keeps its layout;
    closing the core alone moves the role to the next main panel the
    template lists. The user can change the core from the topology chip
    ("Make this the core").
13. **Each topology has a home window.** The home window holds the
    topology's core and has the main window's presentation: a centre plus
    left, right and bottom areas. The app's first window is just the home
    window of the topology it holds, with no special status (see "Closing
    windows"). When
    a window shows several topologies, a command belongs to the topology of
    the focused panel.

### Rule A: where a panel opens

A panel opened from a menu, a key, a drop or a command goes:

1. **to its remembered place in that topology**, if there is one and its
   window is open;
2. otherwise **to the topology's home window, beside the core**, on the
   side its role declares: a navigator on the left, an inspector on the
   right, a timeline or a log at the bottom;
3. a panel that belongs to no topology (the app-wide singletons Notices,
   Activity and Decisions) goes to the **home window of the topology the
   command came from**, in its bottom area by default.

It never lands in a window holding nothing of that topology, nor in a
hidden or closed window. A panel opened from a secondary window of a
topology (a floating Zoom on a second screen) goes to that topology's home
window. This matches VS Code, Visual Studio and GIMP's single-window mode;
the alternatives (always a new floating window, or reopening the closed
window that last held the panel) were set aside.

### Sending to a Studio

Decided on 2026-12-05. "Show in Library", "Show in Activity" and the
photo menu's "Send to ›" are one bus command, `send.to {template,
item}` (`crate::send_to`):

- **The core declares how it receives.** The module owning a topology's
  core declares a receive contract in its panel declaration
  (`panel_registry::ReceiveDecl`): its verb ("Show in { $template }",
  "Add to { $template }"; with none, "Open in { $template }"), its symbol,
  the item kinds it takes (photos, an import, a job) and the bus command
  it runs on one (the Library's display `library.show`, the Activity's Job
  detail `activity.show`, the Image `photo.show`, Compare `compare.add`).
  Buttons and menus say the target's verb, so an editing target never
  says "Show".
- **The nearest Studio of that template takes it:** the origin's own
  (the command's origin topology), else the one the user worked in last.
  Its window comes to the front, its core takes the focus and runs its
  effect on the item.
- **With none open,** one opens beside the origin (the Library its own
  window), and the item follows once it shows.
- **No place switches.** A window's place changes only when the user
  picks one; sending an item to a Studio never rebuilds another window's
  docks (the Activity's panels stay as the user left them).
- **"Send to ›"** lists only the Studios whose core takes the item, each
  in its core's words. "Show in file manager" stays an OS reveal.

## The reference case: the Library

The Library is a topology of navigators, displays and inspectors. Each
role can hold several panels, and each panel can be multiple.

| Role | Panels | Provides | Consumes |
|---|---|---|---|
| **Navigator** | Explore (Folders, Physical, Albums, Keywords, Dates…), Search/Filters | `photo-set` (the query: a place, filters) | — |
| **Display** | Gallery grid, List, Compare, Zoom | `photo-in-view` (current photo and selection) | `photo-set` |
| **Inspector** | Metadata, the photo's details, the versions strip | — | `photo-in-view` |

- **Two Libraries side by side** (the Commander) are two topologies of this
  template, each with its own navigator and display. F5 and F6 copy and
  move between the two topologies' displays, from the topology the user
  works in (the focused panel's) to the other. Done in S6 (2026-12-05):
  the Compare panes template's second grid, a commander's pane, has its
  own Filters instance, and the two share the main window, told apart
  by their cores.
- **Two displays in one topology** (a grid and a Zoom) show the same
  `photo-set`; the one the user acts in feeds the inspectors.
- **The other focuses read the same way.**
  - *Darkroom:* a navigator (the film strip, a `photo-set`), a display
    (the viewport, `photo-in-view`), and inspectors and tools (modules,
    history, scopes) consuming the edit.
  - *Import:* a navigator (the connectors), a display (the photos to
    import), an inspector (the connector's detail).

## Drag and drop

Decided on 2026-12-03: **both levels, nested; the most specific target
wins.**

- A panel declares an optional **background target**; its tools and
  elements (an album row, a keyword row, a gallery cell, a module's
  toolbox, a HUD handle) declare finer ones. The most specific target
  under the pointer wins, as in VS Code's tree views.
  - Photos dropped on the album row "Japan" in Explore add them to that
    album; on the keyword row "Dog" they tag them; on Explore's empty
    background, nothing.
  - Photos dropped on a Gallery's background show their folder; on a
    cell, they stack with it.
- **While dragging,** every target that accepts the payload highlights, at
  both levels, and shows what the drop will do: the command's title, and
  copy or move by modifier, following the keymap profile.
- **A drop runs a declared, undoable bus command.** No panel reaches into
  another.
- **A refused drop** shows its reason under the cursor; there is no silent
  no-op.
- **Discovery stays per panel:** a panel's manifest lists the union of its
  own and its tools' declarations, which plugins and the agents' test
  framework can read.
- Payloads are typed. Moving panels by their tabs stays egui_stack's job,
  separate from these content drops.
- The declarations live in the controls layer, in Helios; egui-pop
  supplies only the drag mechanics (payload, hover, highlight).

## A code name: `PanelRole`

egui-pop already has a `PanelKind` (view, control or mixed; see
[panel-kinds.md](panel-kinds.md)). The declaration this document calls a
panel's role (multiplicity, role in its topology, contracts, drag and
drop, default side) takes another code name, such as `PanelRole`, so the
two never collide.

## The current state

An audit of the whole presentation against principles 1 to 13 (Helios
and egui-pop `next`, 2026-12-03) counted these findings:

| Category | Findings |
|---|---|
| Hand-drawn splits, columns and rects | 7 |
| Parts drawn inside another panel | 5 |
| Panels opened at a hard-coded dock or window | 8 |
| A focus tied to an OS window; window-specific branches | 11 |
| Panels that know other panels directly | 9 |
| Layouts written as code, not user templates | 6 |
| Drag and drop handled ad hoc | 7 |
| Multiplicity (one inventory) | 1 (14 panel kinds to change) |
| **Total** | **54**, plus 9 constraints from egui-pop |

What each category means, with the main places in the code:

- **Hand-drawn splits.** The Library's Filters column beside the Results
  (`FILTERS_WIDTH`, `Parts::Both` in `library.rs`, gone in S6: each view's
  Filters are a panel instance paired with it); the Import window's
  three columns and its folder strip (`shell/import_window.rs`); the
  Activity focus's jobs and detail (`shell/activity_focus.rs`); the
  Calibration focus's three columns (`shell/calibrate_focus.rs`); the
  Import wizard and profile editor taking over the window body; fixed
  split ratios in `workbench.rs`.
- **Parts inside another panel.** Metadata and the Explore sources drawn
  inside Filters when their own panels are closed; the Library window as
  one composite call (`shell/library_focus.rs`); each Library view
  carrying its own Filters (`library_views.rs`).
- **Hard-coded placement.** Window › Panels opens with no origin
  (`plugins.rs`, `panel_entries`), the trigger bug; panels declare an
  absolute area of the main window (`lib.rs`, `helios_panels_with`);
  egui-pop's own panels have fixed areas; Activity's result links, the
  Settings page and orphaned menus fall back to the main window; the
  double-click destination is "the same window" rather than "the same
  topology" (`display_surfaces.rs`).
- **Focus tied to a window.** `shell/focus.rs` defines a focus as what
  belongs to one window and mixes render state with intention; one shell
  field and one code path per focus kind (`shell.rs`,
  `shell/focus_window.rs`); focus windows are closures with no side
  areas; the main window's content migrates when it closes; keys scoped
  by window name (`keys.rs`, `window:main`, `window:library`); places as
  a second focus model (`contexts.rs`); the Darkroom state one per app.
- **Panels that know each other.** One closure builds six Library panels
  over one shared library object (`shell.rs`); Filters and Explore change
  what they draw depending on whether other panels are open; Scopes,
  Navigator, Stacks, Compare and the Filmstrip read the library or the
  viewport directly.
- **Layouts as code.** The shipped arrangements are Rust functions
  (`workbench.rs`); the code rewrites a freshly built layout
  (`split_filters`, `gather_palettes`); panel properties are spread over
  six parallel tables in `lib.rs` (`FLOATABLE`, `FOLLOWS_PHOTO`,
  `MULTIPLE`…), a proto-registry; window sizes and `GalleryOptions`
  presets encode compositions; the Commander's second pane is a fixed
  instance id.
- **Ad hoc drag and drop.** Drop targets and drag sources are coded in
  row widgets (`library.rs`, `library/sources.rs`), the Queue, keyword
  cells and quick collections; OS file drops are global; only the
  hovered target is outlined.
- **egui-pop constraints.** One workbench per app, rooted at the main
  window, so secondary windows cannot dock; application windows are
  closures; a panel-open request carries no origin; a panel spec has no
  role, contracts or drop declarations; the main window's content moves
  when it closes; keymap scopes know windows, not topologies; arrangements
  are whole-window layouts; the drag session has no target registry.

**What already points the right way** and keeps its behaviour: the
Library's "pane in use" (follow the last focused provider), the views'
link toggle (a pinned link in all but name), and the drag session (typed
payloads, drops that run bus commands, refusal reasons).

## The slices

Each slice keeps every current window working and ships with headless
tests. The critical path is S1, S2, S3, S4, S5, S6.

- **S0.** This document and the ROADMAP decision.
- **S1.** The panel registry (role, multiplicity, contracts, drag and
  drop, side) replacing the scattered tables; topologies on the bus; the
  Library as focus-as-topology (the main window's Library and the Library
  window as two topologies); a read-only header chip. Needs nothing.
- **S2.** The `photo-set` and `photo-in-view` contracts on the Library;
  Filters and Explore stop reading other panels' visibility; the views'
  link toggle becomes a pinned link. After S1.
- **S3.** Origin-aware placement under rule A and principle 13, which
  fixes the Notices bug: an origin on the panel-open request and a
  placement hook in egui-pop. After S1.
- **S4.** egui-pop: every application window can host a workbench, with
  left, right and bottom areas. Independent of Helios; needed by S5, S9,
  S10 and S11.
- **S5.** The Library window becomes a real home window; keys scoped by
  topology, not by window name. After S2 and S4.
- **S6.** The end of `Parts::Both` and `FILTERS_WIDTH`: Library views
  become a display plus a Filters panel; the Commander becomes two
  topologies. After S2 and S5. Clippy bans the calls that split a layout by
  hand (`UiBuilder::max_rect`, `Rect::split_*`) in the UI crates; the
  sites left carry a reasoned `#[expect]` (owner, 2026-12-03).
- **S7.** Commands carry their origin window and topology: "same window"
  becomes "same network" (since 2026-12-05 "linked"), and the branches on the main window go. After
  S1 and S3.
- **S8.** Declared drag and drop, as decided above: nested targets, the
  most specific wins, every accepting target highlights. After S1.
- **S9.** Import becomes a topology: connectors as navigator, photos as
  display, the connector's detail as inspector. After S1 and S4, and the
  open decision on the wizard.
- **S10.** Activity and Calibration become topologies. After S4, and the
  open decision on the jobs list. The Activity is done (2026-12-05): a
  topology from its template (`ACTIVITY_TEMPLATE`, data: the Job detail
  its core in the window's centre, the jobs list its navigator on the
  start side), laid out once per opening in its home window. The
  Calibration is done too (2026-12-05): a topology from its template
  (`CALIBRATION_TEMPLATE`: the chart shot its core in the centre, the
  measurements and the colour profiles inspectors on the end and start
  sides), the hand-drawn three-column window gone. It has no navigator
  yet: chart shots are files named by their path until the one item
  browser lists them.
- **S11.** The Darkroom becomes a topology template, with the focus split
  into window state and topology; this unblocks editing in a new window.
  After S1, S2, S4 and S7. The first part is done (2026-12-05): the Darkroom is a
  topology from its template (`DARKROOM_TEMPLATE`, data: the image its
  core in the centre, the film strip its navigator at the bottom, the
  Modules and egui-pop's History on the start side and the Parameters on
  the end side its inspectors), living while the main window shows the
  Darkroom place. Entering the place keeps the arrangement the user made
  there, and lays the template out only when it shows none of its panels.
  A command from a window holding only Darkroom panels (a detached
  Modules) is the Darkroom's, and its undo walks the edit. The main
  window's render state (viewport id, named rectangles, scale, pictures,
  title, zen mode's choice, the image's surface) left the focus for a
  `WindowState`; the focus keeps the topologies' work. The second part
  (2026-12-05): each Darkroom topology carries its work (`DarkroomWork`),
  and `darkroom.open_in_new_window {photo}` opens a second one in a
  window of its own, its Image, Modules and Parameters instances of those
  panels (the Masks, Scopes and Navigator too, when opened there). The
  process keeps one value store holding one photo's values, so the
  Darkroom topologies take turns at the edit (`crate::darkrooms`): the
  active one's viewport follows the store, the others keep their image
  as they left it; a click gives one the turn, which is a photo switch
  (`image.open`) keeping each photo's undo; an undo asked from an
  inactive one gives it the turn instead. Left: the Metadata panel
  following its topology's photo.
- **S12.** Places become topology templates, and the shipped layouts
  become data templates. After S11.
- **S13.** One generic focus loop in the shell; Settings and the other
  focus screens built from topologies. After S5, S9, S10 and S11.
- **S14.** Closing windows and topologies, as decided below: the main
  window's content no longer migrates, and closing the last topology
  quits. After S4.

## Closing windows

Decided on 2026-12-03; slice S14 builds it.

- **Closing a topology's home window closes the topology**, together with
  the windows that hold only that topology's panels. Its layout is saved,
  so reopening the topology restores it.
- **Closing a secondary window closes only that window;** its panels are
  remembered in the topology's layout.
- **A window holding several topologies closes only when all of them are
  closing.**
- **Closing the last topology quits Helios.**
- **File › Quit always quits.**
- The first window has no special status left.
- **Opening and closing have their own window: the splash.** It is a
  dedicated, simple window, not a topology window: no panels, no docking,
  no layout. It shows while Helios starts (until the first topology's
  home window is up) and while it quits (after the last topology's
  windows are gone, while the vault closes and jobs finish under their
  deadlines). Today the quit has no window at all once the last one
  closes (`helios-gui` `quit.rs`); the splash gives that time a face.

## One jobs list

Decided on 2026-12-03; slice S10 builds it. Activity's job list and
egui-pop's Jobs panel duplicated each other. There is one list: **egui-pop's
Jobs panel**, extended with what Activity shows (promises, nodes, notices).
egui-pop stays agnostic: the panel shows rows the app supplies through a
declared source (kind, state, progress, actions), and Helios declares its
promises, node links and notices as sources. Activity's own list goes; the
Activity topology uses the Jobs panel as one of its panels.

Built on 2026-12-05: the node's promises are one row source
(`helios.promises`), a connected node's jobs grouped under that node,
each row saying its state, bar, source and why it is held or failed, with
Details, Cancel and Retry or Resume as Helios commands. The notice a
failure raised shows in the Job detail, where it was. The Activity's own
list, its filters and its "Clear finished" are gone: egui-pop's filter
bar and history take their place.

## Wizards

Decided on 2026-12-03; slice S9 builds it. There are exactly two kinds of
wizard, and no more.

- **Activity wizard** (the Import; later Calibration's setup): a window of
  its own, non-modal, that can stay open beside the topologies while it works.
  It has declared steps (the Import: source and selection, then destination
  and rules, then run). Its fixed regions host registry panels in a
  **protected mode**: a fixed place (no dragging out, closing, docking or
  remembered layout), and membership of the wizard's own **private
  topology**, so their contracts never reach the open topologies (browsing a
  NAS in the Import does not move the Library's selection). Inside it the
  panels keep their full interactions; for example the Import hosts the
  Library grid, the metadata detail inspector and the connector detail.
  Undo is scoped to the wizard and nothing is written before Finish; the
  run then continues as a job in the jobs list, and the result goes to the
  topology the wizard was opened from. A panel declares in the registry
  whether an activity wizard may host it.
- **Small wizard** (add an import source, pair a node, a profile, a rename
  pattern): window-modal, a sheet over its parent window that blocks only
  that window. One to three steps of declared form fields (the admin forms
  framework), no panels. It gives its result back to what opened it, for
  example the new source appearing in the Import's connector list.

The first-run wizard stays a full-window focus screen built from the small
wizard's form steps; the profile editor is a small wizard.

## Open decisions

None as of 2026-12-03: the closing rule, the jobs list and the wizards are
decided above.

