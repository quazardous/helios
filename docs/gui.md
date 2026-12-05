# GUI design notes

Status: **draft** (2026-10-11), from the review of the mockups. The toolkit
is egui on wgpu (decided 2026-10-11, ROADMAP section 2.1; the comparison
with iced is in [gui-prototype.md](gui-prototype.md)). Research behind
these notes: [ux-research.md](ux-research.md).

## Panels

Every panel can be moved, detached into its own window and docked anywhere,
as in VS Code: each user builds the view they want. Layouts are saved per
project workspace and follow the user (configuration, user scope). A
minimal image-first layout stays available for small screens.

**One window is one workspace (decided 2026-10-11).** A window holds one
project; another project opens another window. A detached panel opens an
auxiliary window of the same workspace: closing it docks the panel back,
closing the workspace closes them all. Each window follows the scale of
the screen it is on (a detached image on a 2x screen beside a main
window at 1x: both crisp, `tests/scale.rs`). Tabs live inside editor groups
(several graphs or images side by side), never at the project level.

The shell is a framework from the start:

- **areas**: editor groups (tabbed, splittable) in the centre, side and
  bottom panels, an activity bar, a status bar;
- **panels are declared** (id, title, default area, commands), so the shell
  places, saves and restores them and exposes them to shortcuts and the
  palette;
- **every action is a named command** (`view.graph.focus`,
  `panel.queue.toggle`), the same for menus, shortcuts, the command
  palette, agents (control API) and tests;
- **navigation by keyboard**: editor groups, tabs, the palette, quick open
  (an image, a node), a key per panel, cycling between areas; the map
  follows darktable's keys where they fit a clear credo (see "Keyboard
  shortcuts");
- the layout, auxiliary windows and their screens included, is saved per
  workspace in the user scope.

Built on egui-pop's workbench (2026-10-12, `helios-gui/src/workbench.rs`):
Helios declares its panels with their rules (the areas each may be in,
the size it opens at, whether it detaches), and egui-pop docks them in
the centre, the start and end side bars and the bottom panel over
`egui_stack` (egui_dock's continuation), as tabs and splits, with auxiliary windows and tabs
dragged between areas; a drop the rules refuse is said where it
happens and in the status bar. The layout changes only through
egui-pop's steps (`workbench.move`, `workbench.focus`, `workbench.show`,
`workbench.hide`, `workbench.detach`, `workbench.attach`), which a
plugin may veto. Each panel has `<panel>.focus` and `<panel>.toggle`
(egui-pop's), and Helios's `<panel>.moveTo` (`area`: `center`,
`start_side`, `end_side`, `bottom`; the older `editors`,
`primary_side_bar`, `secondary_side_bar`, `bottom_panel` still read),
`<panel>.detach` and `<panel>.dock`.

The workspace's layout is egui-pop's layout document, one per workspace:
Helios's host names it (`Host::layout_document`:
`workspaces/<workspace>/layout` under `~/.config/helios/ui/`), egui-pop
loads it as the window opens and saves it as it closes, and
`Shell::switch_workspace` saves the layout left and loads the next
workspace's (`App::load_layout`). One saved by Helios before (no
version, the older area names, beside the workspace's profile) is
migrated when read.
**Arrangements** (egui-pop's) are named layouts saved, switched and
reset (`workbench.arrangement.*`), kept with the interface's settings;
Helios offers its own as templates: `Image`, the image-first layout
for small screens and culling (the image, the filmstrip under it,
every other panel closed); `Library` (the vault's grid in the centre,
the stacks beside it) and `Network` (the workspace's network in the
centre, the modules and parameters beside it). The current arrangement
is the place's or the mode's the user is in (see "Places and modes").

### Places and modes (2026-10-14)

Where the user is and how the window behaves are egui-pop's context
stack (its ADR 0012, `docs/contexts.md` there), with Helios's frames
declared once in `helios_template::contexts` for the desktop and the
MCP server alike (`helios_gui::contexts` on the desktop).

| Frame | Kind | What | Projection |
|---|---|---|---|
| `helios.library` | place | the vault's images to browse, rate and cull (`view.library`) | the `Library` arrangement |
| `helios.darkroom` | place, payload `{"image": id}` or `{"file": path}` | an image edited: entered when one opens, under the place the user was in (the library, the root) | the `Darkroom` arrangement: the workspace's default layout (each panel open by default in its area), the image in the centre, wherever the image was opened from (the library's grid included); then what the user picks there |
| `helios.workspace` | place, payload the workspace's key | the workspace's network, edited (`view.network`) | the `Network` arrangement |
| `helios.sub-workspace` | place, payload `{"id": id}` | a sub-workspace of the network (`subworkspace.enter`), under its parent's place: its nodes only, shown and edited | the `Sub-workspace` arrangement (the network's), its own once changed |
| `helios.comparison` | place, payload `{"images": [id, …]}` | two to four photos side by side (`library.compare`, `C` in the library, the Library's Compare button; a workspace whose template says `"compare": true` opens there), each drawn from its edit; none named: the selection's | the `Compare` arrangement: the Compare panel in the centre, the filmstrip under it |
| `helios.culling` | mode of `orientation`, set | culling (`view.culling`): the vault's keys (0 to 5, P, X, U, R, 6 to 9, S, Left, Right) wherever the focus is, the mask keys off | the `Image` arrangement |
| `helios.mask-editing` | mode of `tool`, pushed, transient | drawing a mask's path | the Masks panel shown |
| `helios.compare` | mode of `compare`, pushed | before and after side by side | the image shown |

The root is the workspace the window shows, its crumb named Helios.
egui-pop's status bar starts with the breadcrumb (a crumb goes back to
its place; the darkroom on a file says the file's name, the network
never its workspace's key) and a chip per mode on, culling in the
accent tone, mask editing in the warning tone, compare in the info tone
(2026-10-21). Helios's own items follow, each shown only where it means
something (`helios-gui/src/status_items.rs`, a `when` clause over the
stack's keys): the number of images in the library, the zoom and the
history's length in the darkroom, the picks and rejects while culling;
a right click on an item hides it or moves it, kept per place. On a
narrow window the counts stay longest, then the zoom, then the history,
the others going into the bar's `…` menu. Hovering the zoom shows a card
with Fit, Fill and 100 %; hovering the history, one with Undo and Redo. egui-pop's `nav.back` (Alt+Left, and Escape while a mode is
pushed) and `nav.up` go back, a chip turns its mode off. Compare and
mask editing are short pushed modes: they show the panel they need
rather than switch arrangement, so toggling them never moves the
user's panels. Their state also lives in the value store (the
viewport's `view/viewport/compare`, the mask tool): each frame,
`contexts::Follow` keeps the two together, the side that changed
leading (the viewport's command pushes the mode; Escape, a chip or an
agent leaving the mode turns the flag or the tool off).

**Sub-workspaces as places (2026-10-28).** A sub-workspace (a named
scope over nodes of the network, see [templates.md](templates.md),
"`subworkspaces`") is entered as the `helios.sub-workspace` place, its
payload `{"id": id}`:

- **Entering.** A double click on its group in the graph, `I` with the
  graph focused (the sub-workspace right under the place shown holding
  the selected node, as Houdini dives into a network), quick open's
  `subworkspace:<id>` entries, or `subworkspace.enter` (`id`). The
  places above the sub-workspaces shown are kept (the network, the
  darkroom, the root) and its parents come before it, so a nested one
  is always under its parent. egui-pop's `nav.enter` enters one under
  the place shown as it is. An id the workspace does not have (deleted
  ones are never given again) is refused with a reason.
- **Inside.** The crumb is its name. The value store's scope is its
  nodes (`helios_values::Store::set_scope`, kept each frame by
  `contexts::follow_place`): the Modules and Parameters panels and the
  graph show them only, and a write to another node's value, from a
  panel, a command or an agent, is refused saying the sub-workspace's
  name. Undo and redo still reach any step, saying where it was made.
  The viewport keeps rendering the whole network.
- **Leaving.** `U` with the graph focused (its own keymap layer), `nav.up`
  (Alt+Shift+Up), `nav.back` or a crumb. A sub-workspace deleted while
  shown is left at once, back where it was entered from, with a toast.
- **Its layout.** The `Sub-workspace` arrangement, the network's, the
  first time; what the user changes there is kept per sub-workspace.

**Coming back.** The stack is egui-pop's `context` document beside the
workspace's layout (`workspaces/<key>/context`, its view state in
`.../view`), written inside each transition, so a quit or a `kill -9`
keeps the last one (a survival scenario covers it). When the
workspace opens again, the places and modes come back as they were,
the darkroom's image is opened again, compare is on again; mask
editing, transient, is not. What no longer exists is cut, with a
toast: a darkroom whose file is gone or whose image the vault no
longer has (the places above it go with it), another workspace's
network, a sub-workspace the workspace no longer has (checked once the
workspace's state is read: back to where it was entered from); the
modes stay. An image named on the command line wins over
the darkroom restored.

**Agents.** On the desktop, egui-pop's `context.*` commands
(`context.read`, `context.request` with `if_rev` and `dry_run`,
`context.go`, `context.set_mode`, `context.hold`, `context.release`)
and the debug bridge's `contexts` collector. Through MCP,
`helios_context_read` (with the sub-workspaces a place may name),
`helios_context_request`, `helios_context_go` and
`helios_context_set_mode` read and move a workspace's stack (each with
`if_rev` and a dry run). Like the workspace tools, they go to the
desktop holding the workspace open, whose window moves at once
(through the same `context.request` step as the user's moves, as an
agent); without one they work on the stored stack, what a desktop
opening the workspace comes back to. `helios_context_hold` (`groups`,
`reason`) and `helios_context_release` (`token`) hold that desktop's
stack while an agent works (2026-10-28): a transition touching a held
group is refused with the reason, whoever asks. A hold lives in the
window, so these two need a desktop holding the workspace; it lasts
until released or the window closes, since one-call tools have no
connection whose end would release it, and `helios_context_read` lists
the holds on, so a forgotten one can be found and released.

**Palettes (2026-10-13; floating by default 2026-10-28).** The Masks
panel, the Scopes and the Navigator are egui-pop's palettes
(`PanelSpec::palette`, `helios_gui::floatable`): a new layout opens the
open ones floating, stacked in one group against the image's end edge,
at the top, beside the end side bar (`helios_gui::gather_palettes`,
then `beside_the_end_side` once the areas are drawn): out of the
image's centre and off the Parameters panel, anchored so that they
keep to that edge as the window is resized. egui-pop alone would
cascade each from the workbench's top left, over the image; a saved
layout keeps where they are. A palette opened later (the Navigator)
still opens cascaded from the top left, as egui-pop places it. They
float again from their tab's menu (Float) or `<panel>.float` (`pos`,
else cascaded), never modal.
A palette is dragged by its header band (Pin, Roll up, Close), snaps to
the workbench's edges and to the other palettes, and docks back when
dropped on an area or by `<panel>.dock`. Tab (egui-pop's
`palettes.toggle`) hides and shows them while no field has the
keyboard. The Portrait retouch template opens with the Scopes floating
over the image, beside the Masks panel. Where they float is kept with
the workspace's layout.

### Icons (2026-10-28)

Icons come from egui-pop's icon registry, by name: egui-pop's built-in
names (`undo`, `folder`, `copy`...) and, with egui-pop's `phosphor`
feature that Helios turns on, every glyph of the
[Phosphor](https://phosphoricons.com) set (MIT) as `phosphor:<name>`
(`phosphor:star`). The built-in names are kept where one says what the
command does; a Phosphor glyph covers the rest. Each name is declared
once, where the thing is declared, and every surface showing it reads it
from there.

- **Commands** (`COMMAND_ICONS`, `helios-gui/src/plugins.rs`): an icon
  only where it says what the command does, shown in menus, the palette
  and wherever the command appears. Ratings show a star (clearing one,
  an eraser), the reject a prohibition sign, pastes a clipboard, imports
  a tray with a down arrow, exports Phosphor's export arrow, the views a
  grid (library), an image (culling) and a graph (network), the module
  bypass a power sign. egui-pop's own Edit commands (cut, copy, paste,
  paste special) are declared by egui-pop, which gives them no icon yet.
- **Panels** (`panel_registry::PANELS`, `helios-gui/src/panel_registry.rs`, given to egui-pop
  as `PanelSpec::icon`): what the activity bar and the folded side bars
  show instead of the title's first letter.

  | Panel | Icon |
  |---|---|
  | Image | `phosphor:image` |
  | Graph | `phosphor:graph` |
  | Library | `phosphor:images-square` |
  | Modules | `phosphor:puzzle-piece` |
  | Masks | `phosphor:selection` |
  | Navigator | `phosphor:compass` |
  | Parameters | `phosphor:sliders-horizontal` |
  | Scopes | `phosphor:chart-bar` |
  | Filmstrip | `phosphor:film-strip` |
  | Queue | `phosphor:queue` |
  | Log | `phosphor:scroll` |
  | Compare | `phosphor:square-split-horizontal` |
  | Stacks | `phosphor:stack` |
  | Duplicates | `copy` |
  | Decisions | `phosphor:seal-question` |

- Unit tests check every name resolves, Phosphor ones included, and that
  every panel has one.
### Symbols with tooltips, not redundant text (2026-11-29)

A rule for every screen (decided by the owner, 2026-11-29): a state or a
condition is a talking symbol, not a line of text.

- **A state shows as a registry icon** (see Icons above), its reason in
  plain words in the icon's **tooltip**. A node offline, a disk
  unplugged, a photo offline, a backup short of its level, a fetch in
  progress: each is a symbol on the row, the tile or the status bar.
- **Each kind of state has its own symbol**, never shared with another:
  a plug for an unplugged disk, a struck-through server or network
  glyph for an offline node.
- **Progress** is the state's icon with a compact progress ring or bar;
  the details (what, how far, how long left) are in the tooltip.
- **On-screen text is for actions and details**: a Reconnect button, a
  path, a count the user acts on. It does not repeat what the symbol
  already says.
- **Accessibility**: the symbol's AccessKit name is the tooltip's
  reason, so a screen reader and an agent read the same words a pointer
  hover shows. Colour is never the only carrier (the shape differs).
- **Background work never pops up** (as before): what needs the user
  waits in the Decisions panel, the status bar carries an indicator,
  and a run ends with one recap toast.

Three examples:

| State | Symbol | Tooltip (and AccessKit name) |
|---|---|---|
| A node offline | a struck-through network glyph on the node's row | "NAS offline: last seen today at 08:12; its copies still count" |
| A disk unplugged | a plug on the disk's row and on its photos' tiles | "Photos-2023 unplugged: plug it in to open these photos" |
| A fetch in progress | the source's icon with a small progress ring | "Fetching from Google Photos: 120 of 312, about 2 min left" |

egui-pop carries the same guideline for its widgets (its indicators
guide), with the icon by name and the tooltip API.

### Undo and the History panel (2026-10-28)

Helios's kernel owns the undo (egui-pop's ADR 0014, `docs/design/undo.md`):
`HeliosHistory` (`helios-gui/src/history.rs`) gives egui-pop the value
store's steps as one history, `edit`. egui-pop routes Ctrl+Z and
Ctrl+Shift+Z to it (after a focused text field and a component's own
history, the theme editor's or the settings window's), labels Edit >
Undo and Redo from it, and refuses undo, redo and a jump while a drag
is going (`plugins::History` vetoes the `edit.undo`, `edit.redo` and
`edit.jump` steps with the reason).

**The History panel.** egui-pop's `HistoryPlugin` brings the History
panel (`egui_pop.history`). The darkroom's layout docks it as a tab
beside the Modules, on the start side, where darktable and Lightroom
keep their history (2026-11-17); elsewhere, and in a darkroom layout
the user saved before, it is closed until asked for: Window > Panels >
History, Ctrl+Shift+H or the palette (`egui_pop.history.toggle`). It lists the
history's steps under a Start row, oldest first: the head selected, the
steps a redo would make again muted under it, a step made by an agent
or a script named with its origin ("Exposure (agent:mcp)"). A step that
changed one value reads as the edit it made, the value's label and
where it left it, in the interface's language ("Exposure +0.30 EV",
"Exposure bypassed"), in the panel and in Edit > Undo and Redo; a step
changing several values keeps its own label. A click on
a row brings the edit there, by undos or redos, all or nothing, through
`edit.jump`.

**Undone out of sight.** Each step keeps the place of the context stack
it was made in (the library, the darkroom on an image, a workspace's
network). An undo, a redo or a jump that walks a step made in another
place than the one shown says so in a toast, "Undone in <place>", with
Go there.

**Agents.** On the desktop, egui-pop's `history.list`, `history.read`,
`history.undo`, `history.redo` and `history.jump` (each with `scope`,
else where the keys go, `if_rev` and `dry_run`; kept out of the
palette). They run in the interface, not through Helios's dispatch
(egui-pop's `IN_INTERFACE`): the owner they reach is held by no command
meanwhile, and they go through the same steps as the keys, so a drag in
progress refuses an agent's undo too. Through MCP,
`helios_history_list`, `helios_history_read`, `helios_history_undo`,
`helios_history_redo` and `helios_history_jump` reach them on the
desktop holding the workspace open, run there as the agent; without
such a desktop they are refused, the histories living in its window.

**An agent's requests are its steps.** Each MCP request the desktop
answers for an agent (a `helios_workspace_*`, network, sub-workspace or
paste tool) is one group of the value store
(`helios_values::Store::begin_request`): what it changes is one undo
step, the agent's, so the History panel names it ("… (agent:mcp)") and
gives it its group (`group` in `history.read`). An agent that passes the
same `group` name to several calls makes them one step, labelled with
that name, while no other step comes between; a step that changed
several values says how many ("Retouch skin (3 values)"). The answer of
a request that changed something carries its `group` number.

**Undoing an agent's batch alone.** "Undo an agent's last changes alone"
(`param.undoAgent`, in the command palette; `agent` and `group` to pick
one) takes back the newest agent's batch even when the user worked
after it, as long as nothing since changed the same values; otherwise it
is refused with what changed them, and Edit > Undo takes both back in
turn. The batch goes on the redo list. Agents stay in their own lane: an
agent's `history.undo`, `history.redo` and `history.jump` walk only its
own steps (the user's or another's refuses them), and
`helios_history_undo` with a `group` undoes one of its batches alone,
by the same rule.

**Undo this step.** A step's context menu in the History panel undoes
that step alone, even under later steps, as long as none of them
changed the same values (otherwise it is refused with what changed
them); the step goes on the redo list, so Redo makes it again. An agent
reaches it with `history.undo_step` (`helios_history_undo_step`), for
its own steps only.

**Replaced steps.** A new step made after an undo drops what Redo would
have made again, but the panel keeps it: its "replaced" toggle shows
those steps under the step their line left from, and a click on one
brings the edit there (back to where the line left, then along it),
all or nothing; the line left behind is replaced in turn. They live for
the session, as the undo list does, and go when another image opens.

**Snapshots.** "Take a snapshot" in the History panel names the edit as
it is (a context menu deletes one). Taking one saves nothing: the next
save of the edit, at the next frame, pins it to the version it holds,
and from then on it is kept with the image's edit in the vault,
surviving a quit and a `kill -9`. Until then the panel shows it "(not
saved yet)"; if the desktop quits or another image opens first, it is
lost, and one whose state the history left before a save stays pending
for the session. A snapshot of an image never edited is the image with
no edit. A click on a snapshot restores it as one new step, which a
toast says, with Undo: Ctrl+Z takes it back. A drag in progress vetoes
it like an undo, and a restore that would change a node outside the
sub-workspace entered is refused. Agents have `helios_history_snapshot`
and `helios_history_restore`, and read the snapshots with
`helios_history_read`.

**Hover preview.** Resting the pointer on a row of the History panel (a
step, a replaced step, a snapshot) shows the image as it was there, and
the row's tooltip lists what differs, with the value now. Nothing is
changed: no step, no save, the sliders keep the live values; moving the
pointer off the panel shows the live image again, exactly. A drag going
on gets no preview, and a value changed while previewing shows through.
A replaced step that no click could reach shows no preview either, and
a value of a node the network no longer has is listed but not drawn.

## Settings pages

Settings pages are generated, never laid out by hand: a setting named
`page.group.name` appears on that page, in that group (see
[architecture.md](architecture.md), "Configuration"). Its widget comes from
its normalized input, the same description a module parameter has, so one
widget library draws both, and each widget shows where the effective value
comes from (default, global, project, user, run).

**Experimental features** (2026-11-05) sit under the `interface` page's
`experimental` group, off by default, and are read once when the desktop
starts: switching one takes effect at the next start. The desktop's
`--set KEY=VALUE` gives a setting for one run (the run layer).
`interface.experimental.workshops` declares the Workshops panel
(`helios.workshops`, end side, closed until opened; its header says it
is experimental) and, as they land, the `workshop.*` commands in the
palette's "Experimental" category; off, neither exists (an agent's
`helios_workshop_*` call is refused with the setting's key). Built:
`workshop.apply` (`workshop`: `id@version`, `after`, `aim`, `dry_run`)
inserts a workshop after the node the image is shown from (or `after`),
its targets aimed on a 256 px proxy of the open image (the aims cached
for the session), as one undo step with the aimed values.
`workshop.aim` (`node`, the selected one by default; `dry_run`) solves an
applied workshop's targets again on what feeds its node, its other values
as they are, as one value step on the image (the workspace unchanged).
`workshop.suggest` (`intent`) ranks the catalogue's workshops by the
user's words: the name first, then the keywords, then the intent. The
panel has a Find field (empty, the workshops grouped as shipped, the
user's library and the workspace's own; typed, ranked as
`workshop.suggest` ranks them; Enter applies the first), Apply on each
row (an applied one selects its node instead), and, for the selected
node when it is a workshop, its sliders as the Parameters panel draws
them, each targeted one marked with its target, with Aim again and Open
in graph. `workshop.save` (`node`, `intent`, `keywords`, `targets`,
`dry_run`) saves a macro as a workshop: its next version carries the
block, the node pinned to it, as one undo step; without `intent` a form
asks (the Modules panel's "Save as workshop…" on a macro without a
block), each target's value prefilled from what the open image measures
at the macro's output. Publishing stays `macro.publish`, asked first.
See [design/workshops.md](design/workshops.md).

## Node header

Every node of a network shows the same header, whatever surface draws it.
The data comes from the framework (the module manifest and the engine's
node status), never from the GUI:

- **family** (a colour mark) and **type**: source, process, macro,
  decision, sink;
- **state**: idle, queued, running, waiting, done, stale, failed;
- **load**: queue depth, running, oldest waiting, retries due;
- **where it runs**: CPU, GPU, a remote node, an AI model.

`helios inspect describe node` already returns these headers for the
renders a node was asked for.

## Display surfaces

A photo is shown on a display surface: the **Image** (the darkroom's
viewport) or **Compare** (the loupe, a comparison of one, and the survey).
One bus request shows it, `photo.show {photo, photos?, surface?, from?}`
(`crates/helios-gui/src/display_surfaces.rs`). A double click or Enter in
a gallery, the photo menu's **Show in ▸** and an agent all send it, so
they do the same. `photos` is a set: Compare compares them all, the Image
shows `photo` (else the first). **Show in ▸** opened on a selected photo
sends the whole selection, as a drag of it does; on another photo, that
photo alone. When no window on screen holds the Image (the main window
holding it was closed), it opens again where the studio topologies put it:
the topology of the window the request came from.

Without a `surface`, the setting **Double click shows the photo in**
(`library.double_click`) chooses: the primary surface (the Image, as
before), the surface focused last, the surface in the same studio topology
as the gallery (in one of the windows its topology is in, the topology's
home window first), a new Compare each time, or ask (a list of the
surfaces). With two surfaces open, the one a double click reaches wears
a target mark.

A command asked from a window (a menu's item, a context menu, a panel's
button) runs in the main window's pass but acts where it was asked: in
that window, the panel focused there and their topology
(`helios_gui::command_origin`). Rated from the Library window, the photo
selected there is rated; its Edit › Undo walks the Library's history,
whatever the main window focused last.

Compare opens as many times as asked: each instance (`helios.compare#<n>`,
its tab "Compare 2") holds a comparison of its own, kept in its instance's
payload with the layout. **Show in ▸** lists every Compare open, then
**New surface** (`surface: "new"`, docked) and **New window**
(`surface: "new_window"`, a window of its own). The `compare.*` commands
take `surface` to edit another Compare; without it they edit the first.
Opening or closing a Compare is layout, never an undo step.

## Queue panel

When a node has a queue (workflow level, see
[architecture.md](architecture.md), "Two levels of execution"), a queue
panel shows it. The panel stays in the same place and follows the selected
node:

- a summary: mode, waiting and done counts, oldest wait, concurrency limit,
  retries due;
- one row per item (an image or anything else): state, since when,
  attempts, who or where (the user, a remote model, a GPU node, the job
  holding a lease).

For a node without a queue the panel stays in place with an empty state by
default; hiding it is a user setting.

Built (2026-11-20, on the workflow level): the Queue panel
(`helios.queue`, `helios_gui::queue`) follows the selected node
(`view/graph/selection`, the value the graph editor, the Masks panel and
the Parameters panel share) and lists what is queued at it. Its source,
`WorkflowQueue` (`helios_gui::workflow_queue`), reads the workflow level
of each connected node (`helios_node::workflow::runs`): a queue is a run's
rows at a queueing graph node. Each node's runs are read once
(`workflow.runs`, then `workflow.items` per queueing node, off the
interface's thread), then followed on the bus: the rows changed
(`helios.workflow.rows`) and the runs' lives (`helios.workflow.run`); a node
whose events had a hole is read again. A long job that is not a run (an
export started here, the trash, a backup) shows as its promise
(`helios_node_core::job_promises`) at the graph node its job named (`node`
in `helios.job.started`, see [jobs.md](jobs.md)). Per item: its state
(waiting, running, paused, cancelling, done, failed, cancelled), since
when, its attempts, its error, and where it runs (this desktop, or the
node's name). The summary counts them and gives the oldest wait.

- The actions are bus commands, so an agent has the same verbs: Retry
  (failed or cancelled) runs `helios.workflow.retry`, Move to top and Move
  to bottom (waiting) `helios.workflow.prioritize`, Cancel
  `helios.workflow.cancel`; `helios.workflow.pause` and
  `helios.workflow.resume` stand beside them. Each takes the connected
  node (`node`) and the run, and sends the node's `workflow.*` request; the
  rows change when the node's facts say so. A promise item's Cancel is
  `job.cancel`, as in the jobs centre.
- What the panel shows is read by `helios.workflow.list` (2026-11-26):
  a node's queue (`node`, the selected one when left out), its summary
  and a page of its items in queue order (`from`, `limit`: 100, at most
  1000; `next` says where the next page starts). It is read-only, so an
  agent allowed only to read follows the queue, while the verbs above
  need write access (egui-pop's grants refuse them with the reason). An
  item's id, title and error name files: they are given only to an agent
  allowed private data, `<private>` otherwise.
- With `interface.panels.queue_when_empty` off (the user's settings layer
  in the vault), the panel closes while the selected node has nothing
  queued, and opens again once it has work. On, the default, it shows
  "Nothing queued" in place.

## Decision prompts

A decision node waiting for an answer stops the render that goes through
it (see [module-contract.md](module-contract.md), "Decision nodes"). The
desktop says so and lets a person answer (2026-10-21,
`helios-gui/src/decisions.rs`):

- **The Decisions panel** (`helios.decisions`, closed by default) has a
  card per decision of the open image that waits: what it asks (its
  module's description and its question), and in AI-assisted mode what
  the model proposes, how sure it is (a bar) and why. **Accept** takes
  the model's best option; **Correct…** opens the answer's form, generated
  from the parameters the decision module declares (a slider for a
  number, a box for a choice, a check box, a text field), filled with the
  proposal; **Record** answers with it. A decision with no proposal (human
  mode, or a model that has not answered yet) has **Answer…**, the same
  form. With two proposals or more waiting, **Accept the N above X %**
  takes every best option the model is at least that sure of (80 % by
  default, set with the slider beside it).
- **The pending badge**: a count in the status bar while decisions wait,
  in the warning tone when one waits for a person (the accent when they
  all wait for a model); nothing when none waits. A click opens the
  Decisions panel. egui-pop has no badge on a panel's tab yet: the panel
  says the count at its top instead.
- **Answers go through the edit's book** (`helios-decision`'s `Book`), on
  the graph the viewport shows, as `who` the user (or the agent or script
  that ran the command): accepted, corrected or decided by a human,
  versioned, kept with the edit. The viewport renders again at once. An
  answer is not an undo step: asking again withdraws it and the next
  answer is a new version, as in the core.
- **Agents** use the same verbs: `decision.list` (what waits, with the
  proposals, confidence and why), `decision.accept` (`node`, `option`),
  `decision.decide` (`node`, `values` as plain values: `{"gain": 1.5}`)
  and `decision.acceptAbove` (`confidence`). The cards are made again from
  the book each frame, so an agent's answer removes its card.
- The image's decision nodes that its edit does not know wait for a
  person (human mode): no model is configured in the desktop yet.
- **In the graph view** (once it exists) the same card shows next to its
  node (`Decisions::card_ui`).

## Graph view

- Layout is automatic and layered: nodes never overlap and edges do not
  cross; a node moved by hand pushes its neighbours instead of covering
  them.
- The graph and the darktable-like stack are two views of the same network
  and stay in sync.
- Edits use explicit actions (insert before, insert after, group as macro)
  rather than precise gestures.

**The Graph panel (2026-10-21).** `helios.graph` shows the workspace's
network with egui-pop's node graph editor (`docs/node-graph.md` there),
through an adapter over the workspace's state (`helios-gui/src/graph.rs`),
which stays the one source of truth: the editor never holds the
network.

- **What it shows.** The network's sources, modules and composites,
  each with its manifest's ports (typed `image`, `mask`, `<n> channels`;
  a source's image and an input decided when connected take any), and
  its connections. A node stands where the workspace's `positions` put
  it (see [templates.md](templates.md), `positions`), else at its rank:
  a layered layout until the user moves it.
- **Headers.** Each node's title bar carries the engine's status for
  the image shown (`Engine::status_at`), for the part of the image and
  the scale the viewport's tiles last asked for (the whole image at full
  size before any): its state (idle, stale, running, done, failed,
  waiting) in the state's colour token and where it runs
  (`done · CPU`); `cached` when the engine served it without computing
  anything for that render (a cache hit, or a wider render cropped); its
  content key and load (requests, computed, served from the cache), or
  why it failed, on hover.
- **Levels and stacks.** The zoom picks egui-pop's levels: the
  overview, the ports, the detail (each node's number parameters as
  sliders, from the value store while an image is open). Every node
  that is not principal (the rule above) is grouped under the principal
  node it leads to (`stack:<principal>`), so the overview folds it into
  that node's stack and a click unfolds it. A top sub-workspace is a
  group of its own (`subworkspace:<id>`), named by its name.
- **Edits are steps.** Each edit runs egui-pop's `graph.*` step (a
  plugin may veto or redirect it), then becomes one of Helios's
  `network.*` commands, one undoable workspace step written to the
  workspace's files at once: `network.connect` (`from`, `port`, `to`,
  `input`, `replaces`), `network.disconnect` (`connections`),
  `network.move` (`moves`), `network.add` (`nodes`: a `module`, a
  `composite` as `id@version`, or a `copy_of`, `at`; the editor's add
  menu offers every module, then every composite at its newest version,
  the user's library included) and `network.remove` (`nodes`; a source and the node
  the viewport shows stay). They are checked as any edit of the
  workspace (types, loops, the template's validation: a node added may
  wait for its wires, a node the view reads from has every input
  wired), and agents run
  them too: the desktop's commands, and the node's MCP tools
  (`helios_network_connect`, `_disconnect`, `_move`, `_add`, `_remove`,
  `_paste`, each with `dry_run`), through the desktop holding the
  workspace or on its files when none does
  (`helios_template::network`, the same edits). A
  parameter's slider writes the value store as one gesture, as the
  Parameters panel does.
- **Copy and paste (2026-10-27).** While a part of the graph has the
  focus, Edit › Copy (Ctrl+C) copies the selected nodes
  (`application/x-helios.nodes+json`): each with its parameters as they
  are now, the wires between them, the wires coming in (by the names of
  the nodes they come from) and their places; other applications get
  their names. Edit › Paste (Ctrl+V) adds them to the workspace's
  network as `network.paste` (`clip`, `parts`), one undoable workspace
  step: a name the network holds already is made unique (`exposure` →
  `exposure_2`), the wires rewritten with the new names, a wire coming
  in wired again when the node it came from is there, the places
  shifted. Paste special (Ctrl+Shift+V) takes some nodes only, with or
  without the wires coming in, and previews the names given.
- **Selection.** The editor's selection is `view/graph/selection`, the
  value the Parameters, Masks and Modules panels follow: selecting a
  node makes it the selected module, and a node selected elsewhere is
  selected in the graph. Selecting a node in the graph also brings up
  the Parameters panel (put back when it was closed, brought to the
  front of its tabs), the keyboard staying with the graph; not when it
  shares the graph's tabs, which would hide the graph.
- **Wires.** Curves by default, as egui-pop draws them; Orthogonal
  (routed around the nodes) and Straight are picked above the graph,
  kept in `view/graph/wires` (`param.set` for agents), and between
  sessions with the interface's settings
  (`settings/helios.graph_wires`, not shown in the settings window).
- **Macros (2026-11-03).** Ctrl+G makes a macro of the selected nodes
  (`macro.make`; their names in `view/graph/selected`, the name asked
  in a form), Ctrl+Alt+G dissolves the selected macro
  (`macro.dissolve`), Ctrl+Enter opens it or folds the one the selected
  node is in (`macro.toggle`, `macro.open`, `macro.fold`); each is one
  undo step that moves the open image's values with the network (see
  [design/macros.md](design/macros.md)). An opened macro's nodes
  (`<macro>.<inner>`) are drawn in a group `macro:<macro>` titled with
  its name and version, wired as inside; a double click on its title
  folds it.
- **A macro changed while open** (2026-11-04): an inner parameter it
  does not expose set on the image, or an inner node bypassed, is a
  change to the macro itself. Folding it asks what to do with it: **Save
  as version 2** (the default: the change written into the file's next
  version, the node pinned to it), **Expose them** (the changed
  parameters become the macro's own in that next version, their values
  kept on the image), **Discard** (back to the file's inside) or **Keep
  it opened**. A file is never rewritten, so the macro's other nodes
  keep their version and are offered the new one (see "Modules panel").
  Each answer is one undo step carrying the image's values; agents pass
  it as `changes` (`version`, `expose`, `discard`, `keep`) or answer the
  dialog.
- **A macro's interface** (`macro.interface`, from the Modules panel's
  Interface… or the palette, and next after a macro made through the
  name's form): a dialog lists the macro's inner parameters by inner
  node, each with a check box (shown or not) and a filter, and beside
  them the parameters shown, in their order (arrows move one, a cross
  takes it out; the same name on two rows links them). Below, the row
  selected: its name, label, description, unit and group; for a number
  the range it keeps within the inner one, a soft range and its own
  default; for a choice the options kept and its default. The problem
  with the list as it stands shows as one edits; saving writes the next
  version of the macro's file and pins the node to it, as one undo step
  that carries the image's values (see
  [design/macros.md](design/macros.md)). Agents answer the dialog as a
  form with `exposed`, or run the command with it.
- **Publishing a macro** (2026-11-04, `macro.publish`, from the Modules
  panel's Publish… or the palette): the macro's file at the version its
  node pins is copied into the user's library, `<config>/composites/`,
  with the macros it nests. A confirmation dialog asks first: it names
  the file and the folder, and says that publishing is not undone
  (Ctrl+Z leaves the file; removing it from the folder takes it back)
  and that a later change is published as a new version. Once written,
  a toast says where. A version the library holds already is refused,
  since a library file is never rewritten. An agent's call
  (`helios_macro_publish`) opens the same dialog for the user and
  answers `asked`: the file is written only on the user's own answer,
  never on an agent's or on the yes policy's.
- **The Add menu** (the canvas's context menu) offers every module,
  then the macros, each titled `Macros › <name>` at its newest version:
  the composites Helios ships and the user's library. A macro added
  from the library is copied into the workspace's files, so the
  workspace builds without that library.
- **Sub-workspaces.** A double click on a sub-workspace's title (its
  stack in the overview) enters it (see "Sub-workspaces as places");
  inside, the graph shows its nodes only, the wires between them, and
  the sub-workspaces nested right under it as groups.
- **Agents** read and drive the editor through egui-pop's commands on
  the graph named `helios.graph` (`graph.read`, `graph.edit`,
  `graph.select`, `graph.view`), the same steps as the user's.
- **Live.** The panel reads the workspace's state again whenever it
  changes, whoever changed it: an agent's `helios_network_*` tool run
  through the desktop, a script, the files changed outside and taken
  in, an undo. The network shown is never a copy that could lag.

### Principal nodes, stacks and semantic zoom

A network quickly grows past what a screen shows. Some nodes are principal
because the network turns around them; the others are stacked under them.

- **Overview** (zoomed out): only principal nodes and the links between
  their groups. Each principal node carries a stack badge (`+3`) and a header
  that aggregates its stack: the worst state (failed > waiting > stale >
  running > queued > done) and the total queue.
- **Detail** (zoomed in): stacks unfold into the full network. Zooming moves
  smoothly from one to the other; a single stack can also be unfolded in
  place.
- **Principal nodes are proposed automatically**: sources, merges (two
  inputs or more), decision nodes, sinks and the outputs of the network.
  Every other node is stacked under the principal node it leads to (its
  first consumer's group). The framework computes this (`Graph::layout`,
  shown by `helios inspect describe graph` as `layout`), with each node's
  rank for a layered layout, so every surface draws the same grouping.
- **Always overridable by hand**: pin a node as principal, fold one into a
  stack. These choices are a view: saved in the project workspace (user
  scope of the configuration), never in the network itself.
- A stack can be **promoted to a macro**, a real module made of a network
  (AVS style, see [module-contract.md](module-contract.md)), when it is
  worth reusing.

## Themes and profiles

Status: **decided** (2026-10-11). Research:
[profiles-research.md](profiles-research.md). Built: themes
(Helios's overlays of egui-pop's themes, in `helios-gui`, and their
commands) and profiles
(`helios-profile`, export, import with a diff, a workspace's profile).
Not yet: applying a theme's font families, the keyring API for plugins,
sync through the vault.

### Themes

- **The format.** A theme is a token file in the Design Tokens format
  (DTCG JSON), `*.helios-theme.json`, resolved by egui-pop (`egui_pop::theme`), the UI library
  Helios is built on; its token guide is the reference for the format,
  the tiers and the contract. The tokens are semantic:
  - surfaces: `surface.panel`, `surface.canvas`, `surface.overlay`;
  - text: `text.default`, `text.muted`;
  - `accent.default`, `danger`, `warning`, `success`, `info`;
  - sizes: `radius.widget`, `space.m`, `size.dialog.width`;
  - type: `font.size.body`, `font.family.ui`, `font.family.mono`;
  - component tokens: `button.*`, `dialog.*`, `toast.*`.
- **Helios's own tokens.** What egui-pop's contract does not have is a
  Helios component token, in each Helios theme: node states
  (`state.done`, `state.running`, `state.stale`, `state.failed`,
  `state.pending`), the destructive button (`button.danger.background`,
  `button.danger.text`) and the neutral surround behind a photo
  (`viewport.surround`). A theme without them falls back to the nearest
  egui-pop token. Still to come: module families (`family.tone`), graph
  wires.
- **Tokens only.** egui-pop maps tokens onto `egui::Visuals` and `Style`.
  A widget reads tokens (`Tokens::of(ctx)`), never a literal colour.
  egui's own fields are never saved, so an egui upgrade cannot break a
  theme. Unknown data goes under `$extensions` with the key
  `io.github.quazardous.helios`.
- **Inheritance.** A theme `$extends` a base. Helios Dark, Helios Light
  and Helios High Contrast extend egui-pop's `pop-dark`, `pop-light` and
  `pop-high-contrast`. A plugin's theme may extend any installed theme.
  When a theme is missing, Helios falls back to Helios Dark and says so.
  Aliases (`{accent.default}`) let a theme change one colour and keep the
  rest consistent.
- **The default look is Rerun's** (decided 2026-11-06). Helios Dark, the
  default, and Helios Light carry the values of egui-pop's Rerun-like kit,
  taken from the Rerun viewer's re_ui crate (MIT OR Apache-2.0, Copyright
  (c) Rerun Technologies AB; each file's `$description` and
  `org.egui-pop.source` say so): its greys, blue accent, borders, radii,
  sizes and type, the tab bar, list rows, table headers, the plot and its
  time cursor, and the log levels (the plot, the cursor and the log
  levels apply once Helios moves to an egui-pop that reads them). Helios keeps its own tokens on top: the
  photo's surround stays neutral (Rerun's near black in the dark theme, a
  mid grey rather than Rerun's white in the light one), the mask overlay
  is the accent, and the destructive button's red is a step darker than
  Rerun's so its white label reads at 4.5:1. The two are a pair
  (`org.egui-pop.variant-of`): which one shows follows the light/dark
  preference, the system's by default. The look Helios had up to 0.56
  (egui-pop's warm greys, the sun gold accent) stays as the Helios
  Classic Dark and Helios Classic Light pair.
- **Overrides.** User overrides are a token file per theme, or for every
  theme, in the user's settings: the counterpart of VS Code's `[Theme]`
  keys and darktable's `user.css`. They are applied last and validated;
  unknown tokens are reported, not fatal.
- **Settings outside the theme.** The text size (85 % to 200 %; until
  the user picks one, the desktop's "larger text" scaling read at start,
  on GNOME and KDE Plasma under Wayland and on Windows) and the
  interface and monospace fonts (Inter and JetBrains Mono NL by default,
  bundled) (egui-pop's Settings › Appearance ›
  Fonts, 2026-10-21), the interface zoom (egui-pop's, in fixed steps:
  `Ctrl+Alt+=`, `Ctrl+Alt+-`, `Ctrl+Alt+0`), the accent colour and the
  dark/light/system preference are ordinary settings, so changing the
  theme does not undo them (`tests/fonts.rs`).
- **Live preview** in the theme picker. `theme.exportMerged` writes the
  current theme with its overrides merged into one file (`theme.export`
  belongs to egui-pop's theme editor, which gives a theme's changes only).
- **The theme editor.** egui-pop's theme editor (`ThemeEditorPlugin`) is
  a page of the settings window, Settings › Appearance › Theme editor
  (`app.settings.page` with `{"page": "helios.theme-editor"}`). It edits
  the theme in use token by token, Helios's own tokens included, with
  each token's contrast, undo and redo; every change is installed at
  once (or kept in its preview with "Preview only"). Helios Dark and
  Helios Light are a pair, edited as a pair: the "Variant edited" switch
  edits the other one, each with its own changes. The edits become the
  theme's overrides, which a profile saves (the light variant's own
  changes are not saved yet). Token files are opened and saved through
  egui-pop's file chooser (the files plugin); the `theme.*` agent
  commands (`theme.read`, `theme.set`, `theme.export`, ...) are the
  editor's. Icon tokens are not edited there.

### Profiles

- **A profile is a named set of parts, each optional:**
  - settings of the `user` concern;
  - keymap layers (User);
  - theme and overrides;
  - panel layouts;
  - plugins;
  - export targets;
  - AI and workshop preferences.

  A part a profile leaves out comes from the **Default** profile. Several
  profiles per user (work, client, teaching).
- **Workspaces choose.** A workspace names its profile, as a VS Code
  folder does; the window title and status bar show it.
- **What stays out of profiles:**
  - presets and styles: a library of looks shared by every profile, so
    switching profiles never hides one;
  - the vault and its images;
  - settings of the `machine` concern;
  - secrets, which live in the OS keyring (Secret Service, Keychain,
    Windows credentials) behind a keyring API for plugins, and never in a
    file.
- **Export.** One readable file, `*.helios-profile` (TOML with a part per
  section), or only the chosen parts. Plugins are listed by id, pinned
  version, registry and enabled state, with their settings minus those
  their manifest marks `secret` or `machine`. A secret scanner runs before
  writing and refuses tokens that look like keys.
- **Import.** It shows what changes, part by part, as a diff, and lists
  the plugins to install with their capabilities, reviewed once for the
  set. It installs them in bulk from their registries; an optional signed
  bundle carries them for offline use. Any part can be left out.
- **Keymaps across systems.** Bindings use `Mod` (Ctrl on Linux and
  Windows, Cmd on macOS); a binding may still name a system. MIDI and
  controller bindings are a separate part, since devices differ between
  machines. The keymap part is the user's layer of egui-pop's keymap as
  a whole document (`export_keymap`, `load_keymap`, 2026-10-12): each
  binding keeps its `when` clause, a default key taken away is a
  `-<command>` entry without keys, and applying a profile says how many
  bindings changed and which keys conflict (egui-pop's `keys.load`
  step). Not yet: keys unbound from every command.
- **Variants per system or machine.** Any part may hold variants under
  `[on.<selector>]` (`[on.macos.theme]`, `[[on.machine.laptop.keymap]]`),
  overriding its common values. A selector is a system (`macos`, `linux`,
  `windows`), a screen class (`hidpi`: the screen's own scale is 1.5 or
  more, the interface zoom left out; followed when the window moves to
  another screen) or a named machine
  (`machine.<name>`); a machine is named once, in `machine.toml` in the
  config directory (`name = "laptop"`), never in a profile, never synced.
  A profile is resolved for this machine when applied: common values,
  then the system's, the screen class's, the machine's, the most specific
  winning. `profile.resolved` says which values came from which variant.
  Variants for other machines, or selectors Helios does not know, stay in
  the file unapplied. They travel with an export and show per selector in
  an import's diff; `profile.export` with `this_machine` writes only this
  machine's view, flattened. Machine settings never enter a profile,
  variants included.
- **Sync.** Later, through the vault (the user's own server), never a
  third-party service. Conflicts show as a diff per part, and the last 20
  versions are kept.

## Windows, dialogs and menus

**On egui-pop's application framework (2026-10-12).** The desktop is an
egui-pop application (`egui_pop::api::App`, with its `DefaultPlugins`):
egui-pop draws, from declarations, what every application shares, and
Helios declares into it:

- **the menu bar** (File, Edit, View, Help) and every menu, the
  **command palette** (`Ctrl+Shift+P`, `F1`: a fuzzy match, the recent
  commands first, a command's arguments asked for), the **dialogs**, the
  **toasts**, the **settings window** (`Ctrl+,`) with its **shortcuts
  editor** (a command's keys changed by pressing them, conflicts said,
  each change taken back by its reset; changed for every workspace, the
  user's keys, or for this workspace alone, its own keys, kept in its
  files as one undo step; each key followed by where it comes from:
  `template`, `workspace` or `user`, nothing for a default) and the
  **window's place** (size,
  position, maximized, full screen with `F11` and a way out at the top
  edge), kept between runs with the interface's other settings (focus
  mode, the user's keys) under `~/.config/helios/ui/`. egui-pop opens
  the window (`run_native_with`: its place from the last run, repaired;
  the desktop's focus mode read) and closes it: Helios's `on_exit` saves
  the workspace's profile, then egui-pop's `app.exit` step saves the
  interface's settings, keys and the workspace's layout;
- **the window's frame** (egui-pop's `FramePlugin`, 2026-10-12): the
  title bar (the menu button, Helios's logo and name in the frame's
  `CAPTION_START` zone, the window's title, the minimize, maximize
  and close buttons) and resize edges never thinner than 6 physical
  pixels, drawn by Helios on the desktop; the `window.frame` setting
  gives the system's frame back. Its buttons are egui-pop's
  `frame.*` steps, which Helios's `window.minimize`, `window.maximize`
  and `window.close` commands run too. Before the window's buttons it
  holds VS Code's layout controls (egui-pop's, 2026-10-28): Customize
  layout, opening the layout menu (the area toggles, the arrangements,
  the side bar's side, the bottom panel's alignment), and a toggle per
  area, filled while the area shows. The bar's `CAPTION` zone holds
  Helios's global items (2026-10-20): the background tasks going on, as
  the node's promises (a ring with the main one's progress, a cross when
  one failed unseen, opening the Activity focus on it, 2026-11-20), the decisions waiting for an
  answer (a count on a bell, opening the Stacks panel) and the profile
  in use (opening the Profiles menu). In full screen the bar stays with
  them, a button leaving full screen in place of maximize;
- **keys**: egui-pop's keymap resolves them (layers, `when` clauses, a
  text field keeping plain keys), with the traces its debug bridge shows.

Helios keeps what is its own: its status line (a block of egui-pop's
status bar, beside the jobs item), its panels and their content
(egui-pop's workbench places them, see "Panels"), and its system menu.

**Commands run on Helios's kernel.** egui-pop wraps the kernel through a
host contract (`helios_gui::host`): every command of Helios's registry is
declared to egui-pop (its menus, palette, keymap and traces see it) and
runs on the registry, the control surface agents and scripts reach too.
A command whose work waits for the next frame shows as running until its
result arrives, and its failure is shown; egui-pop's events (a command
dispatched, done or failed, a dialog answered, a toast shown) go on
Helios's bus under `helios.gui.*` kinds, with their sequence number, source and
cause, beside the engine's; events from elsewhere wake the window.

**Normalized (decided 2026-10-11).** Panels, widgets, modules and plugins
never draw a window, a popup, a menu or a dialog: they ask the shell
(`helios_gui::dialogs`), which hands them to egui-pop's components, the
same everywhere, drawn from the theme's tokens. A test fails if anything
else creates one (`crates/helios-gui/tests/it/normalized.rs`). Every open
dialog is also data: `dialog.current` describes it and `dialog.answer`
answers it, so an agent sees and answers what a human would, its origin
recorded.

- **Confirm**: a question, its consequences in one line, Cancel then the
  action on the right. The action is named by its verb ("Delete 3
  images", never "OK"). A destructive one uses the danger style and the
  focus starts on Cancel, so Enter does nothing harmful; otherwise Enter
  is the action and Escape cancels. `dialog.assumeYes` answers yes by
  policy, for scripts, and says so each time.

  ![A destructive confirmation](gui/confirm-helios-dark.png)

- **Form**: fields built from value descriptors (the value store's: type,
  range, steps, unit, choices), the same footer; never a free layout.
  Answered, it runs its command with the values.

  ![A form](gui/form-helios-light.png)

  A **path field** (a descriptor made with `Descriptor::path`: a
  directory, or a file with its accepted extensions) is a text field and
  a Browse… button opening egui-pop's in-app picker inside the form: the
  folder, Up, home and the recent places, a filter field (or a typed
  path, Tab completing it), its subfolders (and the accepted files). A
  click on a folder opens it, on a file highlights it; Choose this folder,
  or Open (a double click), fills the field; Cancel goes back to the
  form. "Open a workspace" is such a form. Not yet: the system's chooser
  (egui-pop's now runs off the interface thread; Helios builds egui-pop
  without it), the recent workspaces offered first.

- **Picker**: a list to choose from, egui-pop's choice; its command runs
  with the value chosen. A filter field above the list narrows it as one
  types, the arrows move through it and Enter takes the highlighted
  entry.
- **Menu and context menu**: entries are commands, nothing else. Titles
  come from the commands, keys from the keymap, so a menu never shows a
  key that does not work; an entry whose `when` does not hold is greyed
  with the reason.

  ![A menu](gui/menu-helios-dark.png)

- **Notice**: shown in the status bar; warnings and errors also as a
  toast at the bottom right, with an optional action (a command). A
  notice never takes the focus; errors stay until dismissed. A failure
  (an error, a command that failed) offers "Details" (`notice.details`):
  an error dialog with the message and a collapsed "Details" section.

  ![A toast](gui/toast-helios-dark.png)

- **Copy for a bug report**: every message, error and confirmation has a
  Copy button that copies its title and text, then its details: Helios's
  version and commit, the system and display server, the command or
  action, the error and its causes, the plugin and the job when there is
  one (`helios_gui::report::details`). An error shows them collapsed; a
  question keeps them hidden, only in what is copied. No environment
  variable is copied, a value that looks like a secret (a client id, a
  token) is blanked wherever it appears, and the home folder is `~`.

- **Window**: auxiliary windows share the window's frame (title bar
  and buttons) when Helios draws it, titled "`<panel>` — `<window>`"
  (the main window's title: "Parameters — photos — Helios").

**Menus are declared** (egui-pop's menus): a menu is an id to which the
shell, a panel or a plugin contributes items, each a command (with
arguments and a label of its own), or a submenu. Items sit in ordered
groups, separated when shown; a `when` clause hides or greys an item, a
`checked` clause ticks it. `Shell::menu_items(id)` gives a menu as data,
as it would open now. The frame's menu button at the top left opens the
`helios.system` menu, as a right click on the title bar and Alt+Space
do: Helios replaces the frame's `frame.system_menu` step with a popup
of its own menu. It holds: open a workspace, recent workspaces,
profiles, themes (the one in use ticked), keyboard shortcuts, about,
quit (the window has its buttons). The profiles and recent workspaces
are lists filled when the menu opens (egui-pop's list providers).

![The system menu](gui/system-helios-dark.png)

**The palette and quick open (2026-10-13).** egui-pop's command palette
(`Ctrl+Shift+P`, `F1`) holds every command of Helios's registry with its
title, its category and its keys, as each is declared; only commands
that need an argument the palette cannot ask for well are left out
(`workbench.quickOpen.go`). Quick open (`workbench.quickOpen`, `Ctrl+P`)
is its companion for what is gone to by name, in the shell's picker
(egui-pop's choice dialog, filtered as one types):

- **modules**: the nodes of the network shown; choosing one selects it
  (`view/graph/selection`) and brings the Parameters panel forward;
- **images**: the library's, by file name; choosing one opens it in the
  viewport, as a launch or a `helios:` link would;
- **workspaces**: the recent ones; choosing one opens it in a window of
  its own.

Each entry runs `workbench.quickOpen.go` with its item
(`module:<node>`, `image:<id>`, `workspace:<path>`), which agents run
too.

**Tips (2026-10-28).** egui-pop's tips (`TipsPlugin`, see its
`docs/tips.md`) with Helios's own: one idea per file,
`crates/helios-gui/tips/<id>.md`, built in and declared by the `helios`
plugin (`helios_gui::tips`). A tip names the command it teaches, and
`{key}` in its text shows that command's key as the keymap binds it now;
a `surface` (a `when` clause, `focusedPanel == 'helios.viewport'`) keeps
it to where it makes sense. On the desktop they come by themselves, as a
card that never takes the focus: once five seconds after the start, then
the first time a surface holds, never a tip whose command the person
already used, never twice a day; "Got it" dismisses one for good, "No
more tips" all of them. Help > Tips… lists them all, with a switch per
plugin. Only the desktop's window lets them come by themselves
(`Shell::tips_by_themselves`); a shell in tests, pictures or tools shows
them only when asked (`tips.show`). Their English is generated in
`i18n/en/tips.ftl` (`tip-<id>.title`, `.text`, `{key}` written
`{ $key }`), their French in `i18n/fr/tips.ftl`; a test checks every
tip against the commands the desktop declares.

The pictures are written by `HELIOS_DOC_PICTURES=$PWD/docs/gui cargo test
-p helios-gui --test it dialogs::pictures` (and `params::pictures`), from
the repository's root: headless, never on the desktop.

## Keyboard shortcuts

The credo (decided 2026-10-21, from
[shortcuts-research.md](shortcuts-research.md), which also holds the
darktable and Lightroom columns behind each key):

1. **Everything is a command** with a stable id (`vault.rate.3`,
   `viewport.zoom.fit`); keys bind to commands, never to widgets, and
   every command runs from the palette.
2. **Components suggest, the framework decides.** Modules and plugins
   suggest `{command, key, when}`; egui-pop's keymap orders user >
   workspace > defaults > suggestions, the most specific `when` winning
   within a layer. A widget never reads a key a command could take.
3. **Contexts are explicit**: every binding declares where it listens,
   egui-pop's key scope (2026-11-18: a window, `window:main`, or a panel,
   each window keeping its own focused panel), and has a `when` over
   named keys (`focusedPanel`, `place`, `mode.orientation`) for the rest;
   since 2026-12-04 the Library's keys are bound once for every Library
   topology, wherever it has the keys (one of its displays focused, or the
   Library window), not once per window;
   a key pressed in one window never acts on another's, a plain key never
   fires while typing, and no single global letter switches the view.
4. **Conflicts are visible**: the shortcuts editor shows where a key
   comes from and the other bindings of the same keys; losing
   suggestions are listed. The default map has none (a test says so).
5. **Removing a default is first-class** (`"-command"`, or keys bound to
   nothing) and survives restarts.
6. **Keys are logical characters**: top-row and keypad digits alike.
7. **Shared conventions first**: platform and editor keys (`Ctrl+S`,
   `Ctrl+W`, `Ctrl+F`, `Ctrl+Shift+P`) and photographers' habits (digits,
   arrows, `P`/`X`/`U`) before darktable's; darktable's keys stay where
   they collide with neither.
8. **Keymaps are packages**: a set of keys a user adds over the defaults
   in one step (a "darktable classic" one, a Lightroom one later), and
   takes away the same way.
9. **Rich triggers stay, opt-in**: a key with scroll or drag, holds and
   double presses are part of the grammar (egui-pop's pointer gestures,
   chosen in their own profiles); the default map uses plain keys.
10. **Discoverable**: the palette, the menus and tooltips show each
    command's keys, `Ctrl+K Ctrl+S` opens the shortcuts editor, and
    holding `H` will show the keys of the current context.

**The default map** (2026-10-21, `helios-gui/src/keys.rs`): the
keymap's default layer, every key scoped. The library's, Compare's,
culling's and the view's keys listen in the main window only (the Import
window's Delete never removes library photos); the library's also listen
in the Library window, a home window whose centre holds its Results
(their own gallery) with panels docked around them. *Library* is
the vault's grid, the filmstrip or Compare having the focus, anywhere but
the darkroom;
*culling* is the culling mode, wherever the focus is; *image* is the
image having the focus, not culling; *view* is the image having the focus
or the darkroom. The grid and the filmstrip read no culling key
themselves, so a key taken away in the shortcuts editor stays away.

| Scope | Keys | Commands |
|---|---|---|
| everywhere | `Ctrl+Shift+P`, `F1` (egui-pop) | the palette |
| everywhere | `Ctrl+P` | quick open (a module, an image, a workspace) |
| everywhere | `Ctrl+/` (`Ctrl+Slash`) | bypass the selected module, or bring it back (`node.bypass`) |
| everywhere | `Ctrl+K Ctrl+S`, `Ctrl+,` (egui-pop) | the shortcuts editor, settings |
| everywhere | `Ctrl+B`, `Ctrl+Alt+B`, `Ctrl+J` (egui-pop) | fold the start side bar, the end side bar, the bottom panel (`workbench.toggle.*`) |
| everywhere | `Ctrl+K Z`, `F11` (egui-pop), `Alt+Left` (egui-pop) | zen mode, full screen, back |
| library, culling | `0`–`5` | rate (`vault.rate.<n>`) |
| library, culling | `R`; `X` | toggle the reject (darktable); reject (Lightroom) |
| library, culling | `P`, `U` | pick, take the flag off |
| library, culling | `F2`–`F5`; `6`–`9` | yellow, green, blue, purple; red, yellow, green, blue |
| library, culling | `Right`, `Left`, `S` | next, previous image (not in Compare); open or close a stack |
| library, culling | `B` | the selected photos in or out of the target quick collection (`library.quick.toggle`, Lightroom) |
| library | `C` | compare the selected photos (`library.compare`); in Compare, leave it |
| Compare | `Escape` | leave Compare, back to the grid (`compare.leave`); not while a pushed mode, an overlay, a field, zen mode, a tip or a mask path being drawn wants Escape |
| library | `Ctrl+Shift+A`, `Ctrl+I` | select none, invert the selection (`library.select.none`, `library.select.invert`, darktable); not while a text field is typed in |
| library | `Delete` | remove the selected photos from the Library, their files untouched (`library.remove`, Lightroom, darktable); Ctrl+Z puts them back; not while a text field is typed in, nor on the Compare panel |
| library | `Ctrl+Alt+Shift+Delete` | Move to Trash…: the selected photos' files to the system trash, asked first (`library.trash`, Lightroom's "Remove and Delete from Disk"); not while a text field is typed in |
| library | `Ctrl+Backspace` | Delete Rejected…: the rejected photos shown to the system trash, asked first (`library.deleteRejected`, Lightroom's "Delete Rejected Photos"); not while a text field is typed in |
| library | `Ctrl+[`, `Ctrl+]` | Rotate Left, Rotate Right: the selected photos a quarter counter-clockwise or clockwise (`library.rotateLeft`, `library.rotateRight`, Lightroom, darktable); Ctrl+Z turns them back; not while a text field is typed in |
| library | `Ctrl+S` | Save Metadata to Files: the selected photos' marks and turn written into their XMP sidecars, darktable's history kept (`library.metadata.save`, Lightroom); a sidecar changed outside Helios is left alone; not while a text field is typed in |
| library | `Ctrl+'` | Duplicate: a new version of each selected photo from its current edit, beside the others (`library.duplicate`, Lightroom's "Create Virtual Copy"); the grid's badge counts the versions; not while a text field is typed in |
| library | `Ctrl+Shift+K` | the recent and pinned filters and the smart albums, to apply one (`library.filter.switch`; darktable's Ctrl+K, which starts chords here); not while a text field is typed in |
| Compare place | `Right`, `Left` | the next, previous photo active (`compare.next`, `compare.previous`) |
| Compare place | `Delete` | on the Compare panel, the active photo out of the comparison (`compare.remove`); nothing leaves the Library |
| culling | `Space`, `Backspace` | next, previous image (in the grid `Space` selects) |
| image | `C`, `E`, `G`, `P`, `M` | circle, ellipse, gradient, path masks; the mask display |
| image | `Enter`, `Escape`, `Delete` | close, stop the path; remove a point |
| view | `Alt+1`, `Alt+2`, `Alt+3` | zoom 100 %, fill, fit (`viewport.zoom.*`) |
| view | `Ctrl+=` (or `Ctrl++`), `Ctrl+-` | zoom in, out |

Not bound yet, for want of the command: `F1` for red stays the palette's
(egui-pop's palette holds it in the same layer; red is `6`, or `F1` with
the darktable package); `O` (overexposure) and `G` (guides, which would
meet the gradient mask's `G` in the image); the graph's keys
(`Shift+A`, `F`, `Ctrl+G`, `Del`) wait for the graph editor.

**Keymap packages** (2026-10-21, `helios-gui/src/keymaps.rs`): a keymap
document shipped with Helios (`helios-gui/keymaps/*.json`), added to the
user's layer by `keymap.package` (`name`) before the user's own keys,
which keep winning, and taken away by `keymap.package.remove`. Its
clauses name the default map's scopes (`${library}`, `${culling}`,
`${image}`, `${darkroom}`, `${viewport}`, `${library_window}`,
`${commander}`), so it follows them. Keyboard
packages and egui-pop's pointer profiles are chosen separately.

*darktable classic* (`darktable-classic`) gives darktable's exact keys
where they collide with nothing. The default map already holds `0`–`5`,
`R`, `F2`–`F5`, `Alt+1/2/3`, `Ctrl+Z`/`Ctrl+Y`, `Ctrl+Q`, `F11` and
`Ctrl+,`; the package adds `F1` for red (taken from the palette, which
keeps `Ctrl+Shift+P`), `L` for the library, and `Ctrl+Shift+L`,
`Ctrl+Shift+R`, `Ctrl+Shift+B` for the start and end side bars and the
bottom panel, `Ctrl+E` for the export (`library.export`, which
`Ctrl+Shift+E` runs too, as in Lightroom), and `Ctrl+D` and
`Ctrl+Shift+D` in the library for Duplicate and Duplicate Original
(darktable's "duplicate" and "duplicate virgin"). `F5` stays the purple
label everywhere, as in darktable, also between the Compare panes
template's two grids: there the file commander's copy and move are `F7`
and `F8` (`F5` and `F6` with the default map). What it leaves out, and why (listed in the package too):

| darktable | What | Why not |
|---|---|---|
| `x` | culling mode | `X` rejects, as in Lightroom; culling is `view.culling` |
| `d` | darkroom | no command opens it without an image; `Enter` in the grid does |
| `Space`, `Backspace` | next, previous image in the darkroom | the darkroom does not follow the library's selection yet |
| `o`, `g` | overexposure, guides | no such commands yet; `G` adds a gradient mask |
| `f`, `w`, `a`, `h` | previews, pan, the keys of the context | no such commands yet, or a drag already does it |
| `Tab` | hide all panels | `Tab` moves the focus; zen mode is `Ctrl+K Z` |
| `s`, `p`, `t`, `m` | slideshow, print, tethering, map | global letters, and views Helios does not have |
| `Ctrl+S`, `Ctrl+W`, `Ctrl+F`, `Ctrl+H` | softproof, focus detection, filmstrip, header | save, close, find, replace |
| `Ctrl+K`, `Ctrl+B`, `Ctrl+G` | collection history, colour assessment, gamut | the chord prefix, the side bar, group |
| `Ctrl+T`, `Ctrl+C`, `Ctrl+V` | tag, copy and paste edits | no such commands yet |

## Jobs

Being replaced (2026-11-20): the status bar's Activity item and the
Activity focus, over the node's promises, are the one place to look.
The import window draws no promise line of its own, and the title bar's
mark reads the promises. The jobs centre below stays until its last
readers move (the image map's pause and resume, the Queue panel's job
items without a promise).

What runs in the background shows in egui-pop's jobs centre (decided
2026-10-13): the Jobs panel (closed until asked for) and the popover of
the status bar's jobs item, the same list in both. Each job has its
title, a bar of its estimated overall percentage, "n of m", the current
step and item, the time left, why it failed, Cancel, and a chevron that
opens its log console (a terminal over the job's log lines,
`JobConsolesPlugin`). The status bar's item shows a ring with the
overall estimate and how many jobs go on or failed.

Helios's work reports through `helios_core::jobs` as `helios.job.*` events on
the shell's bus, which egui-pop reads as its journal (see
[jobs.md](jobs.md)): an export (its render, encode and write steps, the
file written in its log), the library import (`library.import`: each
file as an item, a log line per file), a batch export (`library.export`,
File > Export…, `Ctrl+Shift+E`: a parent "Export N photos" with an
export per image under it, see [export.md](export.md)). Cancel runs `job.cancel` in the
desktop, which stops the job the way it gave when it started: an export
queued never runs, an export rendering writes nothing, an import stops
before its next file and removes a copy under way. The GPU calibration
reports as a job too (each device's reference modules, its speeds in the
log), once the desktop opens a compute manager, which it does not yet. A long export or batch
that ends while no Helios window has the focus is said on the desktop
(see "Platform services").

A running node's jobs show there too: `helios-gui --node
NAME=INSPECT[,CONTROL]` follows it (see [jobs.md](jobs.md), "A node's
jobs on the desktop"), its batch as a parent with its exports as
children, ids `node:<name>/<id>`; their Cancel goes to the node.

## Health check

Help > Health check (`help.health`) and the status bar's badge open the
Settings app at Health › Health check, a page declared like the others
(`helios-health`'s findings read through `health.findings`). Its status
says how it stands; the findings follow, the worst first, toned by level,
each with its message, a detail line, its fix's words, "Fix…" when it
has a fix (`health.fix`: its command with its arguments, such as opening
a volume's folder; the checks run again once that command is done, its
own `command.done` heard on the journal, so a fix finishing later is
seen; a fix that is not easily taken back asks first) and "Ignore" (`health.ignore`). Ignored findings come
last, marked ignored, with "Show again"; the list is kept by finding id
in `health-ignored.json` beside Helios's settings. "Check now"
(`health.checkNow`) runs the checks again. "No backup is set up" opens
Backup › Strategy.

The checks run as one background job (kind `health`, in the jobs
centre): 30 seconds after start, then daily, and when a volume is
mounted or goes (the storage watch). A check is a `helios_health::Check`
(`id`, `title`, `declaration`, `run(&Context) -> Vec<Finding>`), kept in
a `Registry` by owner: the module that declares it (`storage`,
`library`, `backup`, `gpu`, `plugins`, `catalogue`), or the plugin
(its id) for the checks a plugin declares in its manifest and answers
through its process (`helios_plugin::health`, docs/extensions.md, "Health
checks"); a plugin that crashes or does not answer within 20 s gives
that check's "failed" problem.

Health checks are a contract (`helios_health::contract`): each check
declares what it watches, the levels its findings may have and the fix
commands they may offer. `Registry::add` refuses an owner or a
declaration that is unsound (an id that is not lowercase, no level, a
fix that is not a command id), with its reasons; a finding outside its
check's declaration (another level, another fix) turns that check's run
into a problem of its own, like a check that panics. Each check is a
listener of the health report's collect point (`helios.health.report`, on
egui-pop's hook kernel), owned by its module: each module writes its
checks over its own state, which it gathers itself once per run
(`helios_health::Owned`, `helios_health::Gather`), and adds them
(`helios_storage::health::register`, `helios_library::health::register`
and so on; the node composes them, `HealthInputs::checks`, the desktop
with the GPU and the plugin host, `helios_gui::shell::health_checks`).
The health module depends on no module: it only collects, ranks and
shows what they answer. A module removed takes its
checks with it (`Registry::remove_owner`). A run's end is said as
`health.checked`: the Settings app reads the findings again by that
event, and the hook point `helios.health.checked` passes them to the
status bar's badge (`helios.status.health`) then the page's groups
(`helios.health.context-keys`). Helios's own:

- **Free space** on the library's volume (the one holding the vault's
  folder) and on every volume with a library, archive, backup or
  scratch role: a warning under 10 % or 20 GB free, a problem under 3 %
  or 5 GB. Its fix opens the Storage page on that volume (see
  [library.md](library.md#the-storage-page)).
- **Catalogue integrity**: SQLite's `PRAGMA quick_check` on the vault,
  read-only; anything but `ok` is a problem.
- **The library**: the vault's file opens read-only and reads, else a
  problem whose fix opens its folder (`library.openFolder`); the volume
  holding it under 5 % or 2 GB free is a warning whose fix opens the
  Storage page on that volume.

The backup checks (`helios_storage::health::backup`) read the library's strategy,
the volumes the vault knows and every photo's backup status once per run
(`Backup::read`); without a vault they say nothing, and without a
strategy only the first speaks:

- **Backup strategy**: none is a warning; its fix opens the Storage
  page, whose strategy editor is at the top.
- **Photos backed up**: how many photos are short of the copies the
  strategy asks for. The fix is "Back up now" (`library.backupNow`) when
  a destination is plugged in, else the Storage page.
- **Backup disks seen lately**: each destination volume not plugged in
  and last seen more days ago than the `health.destinationDays` setting
  (14 by default) is a warning; its fix, "Plug in <disk> to back up",
  opens the Storage page on that disk.
- **Verified copies**: photos with backup copies that have no
  verification record; "Back up now" reads them back and records them.
- **Cards safe to format**: each card an import left short of its
  backups and still inserted is a warning, with "Back up now".

The setup checks read what the desktop gathers on the check's own
thread, never the interface's:

- **The GPU** (`gpu.adapter`): the adapter Helios renders on, with its
  backend and driver, or the CPU. A software adapter (llvmpipe, lavapipe,
  WARP) while a hardware one is present is a warning, and so is the CPU
  while a GPU is there; the fix opens this documentation (see
  [The GPU](#the-gpu)). Before the GPU was tried it says nothing: the
  check never enumerates adapters itself.
- **GPU kernels** (`gpu.kernels`): every GPU kernel of the modules Helios
  links is compiled on the device open, once per adapter and driver (the
  next runs reuse the answer); each that does not compile is a warning,
  "<module> falls back to the CPU", with the compiler's reason.
- **Plugins** (`plugins.<id>`, one finding each): each plugin installed
  is started, handed its handshake (`initialize`) and stopped again
  (`Broker::probe`; one running already answers as it is). A plugin that
  does not start or answer is a problem with its log and "Disable it"
  (`plugin.disable`); one whose manifest asks for an interface version
  this Helios does not support is a problem whose fix opens its folder,
  to update it; a disabled one is said, with its last log; one waiting
  for a capability grant is a warning.
- **Catalogue snapshots** (`catalogue.snapshots`): until Helios takes
  snapshots of the catalogue, one line, "No catalogue snapshots yet".
  Once they exist, the desktop fills `Context::snapshots` and the check
  needs nothing else: no verified snapshot or one that cannot be
  restored is a problem, the last verified one older than 7 days a
  warning, both with the snapshots' folder.

### The GPU

Helios opens one GPU device a process, on the best adapter wgpu sees: a
discrete GPU, then an integrated one, software adapters last. A machine
whose only Vulkan driver is a software one (llvmpipe, lavapipe; WARP on
Windows) renders on its CPU through it, slowly: install the GPU's
driver (Mesa's radv or anv, NVIDIA's, the vendor's on Windows). Helios
has no setting to choose the adapter yet; wgpu's `WGPU_BACKEND`
environment variable picks the API (`vulkan`, `dx12`, `metal`, `gl`).

While a warning or a problem is shown, the status bar has a badge: a
warning sign and how many findings need attention, red for a problem.
It opens the page; nothing shows while all is well, and nothing is
ever modal.

## Updates

Help > Check for updates… (`help.updates`) asks GitHub's
`releases/latest` once, then opens Settings at Health › Updates, a page
declared like the others and read through `update.state`: this version,
the latest release, how it stands ("Up to date", "Helios X.Y.Z is out",
"Could not check: …"), when it was last checked, "Check now"
(`update.checkNow`), how to update this copy and the latest release's
notes. The package this copy runs from (`helios-update`: AppImage,
Flatpak, .deb, .rpm, tarball, dev build) picks the instruction: lines to
run, each with Copy (`update.copy`), or a file to download with its
SHA-256. Helios never downloads, installs or runs anything.

The setting `updates.check` (off by default, `weekly`, `daily`) runs the
same check in the background, a minute after start and then as often as
it says; a failure waits 1, then 6, then 24 hours. The request carries
`User-Agent: Helios` and the last answer's ETag, nothing else; the
answer is kept in `update-check.json` in the user's cache folder. A debug
build reads the API's base from `HELIOS_UPDATE_URL` (a local stub).

A check's result passes through the hook point `helios.update.status`:
`helios.update.status-bar` shows the status bar's symbol
(`phosphor:arrow-circle-up`, the versions in its tooltip) only when a
newer version is available for this package, and
`helios.update.decisions` raises one Decisions entry, "Update to X.Y.Z",
whose action opens the page; it is resolved once that version is no
longer the one to update to. Offline, nothing shows: no notice, no
popup.

## Platform services

**On egui-pop's platform services (2026-10-13).** The desktop window adds
egui-pop's `platform` plugins (`helios_gui::platform::desktop`); tests,
pictures and tools build the shell without them. Helios's own part is
the `helios.platform` plugin, in every shell.

**One instance.** Helios runs once per user. `helios-gui` first asks
egui-pop's single instance (a local socket named after
`io.github.quazardous.Helios` and the user) whether Helios runs: if so it
hands over its arguments, its working directory and its activation token,
and exits. The running window comes to the front and opens what it was
given:

- a file (a path relative to the launch's directory, a `file://` URI, or
  `--image FILE`) shows in the viewport, imported into the vault when the
  window has one;
- a directory opens as a workspace, in a window of its own: one process
  per workspace, started with `--new-instance` so it does not hand itself
  back; the workspace already shown only comes to the front;
- a link: `helios://open?path=<absolute path>` (an image, or a workspace
  for a directory) and `helios://workspace?path=<absolute path>`, the
  path percent-encoded. A link with a relative path or another verb opens
  nothing (it is logged).

Without `--vault`, the window opens the default library (see
[library.md](library.md), "The default library"). `--vault` in a later
launch is ignored: the running window keeps its vault. `helios-gui --new-instance` opens a window of its own, which does
not listen; later launches still go to the first window. The desktop file
(`packaging/linux`) passes URLs (`Exec=helios-gui %U`) and registers the
scheme (`MimeType=...;x-scheme-handler/helios;`); `install.sh` refreshes
the desktop database. On Wayland the window asks for attention rather
than taking the focus (egui does not hand the activation token on).

**Notifications.** A long job (ten seconds or more) that ends, finished
or failed, while no Helios window has the focus (the main one or a
detached panel's) is said on the desktop: `Shell::job_finished`, through
egui-pop's notifications, tied to the desktop file by its id. Every job
the desktop sees in its journal counts, whoever started it: a window, the
node on its own (a backup after an import or on a disk plugged in, the
health check's schedule), an agent over MCP, or a node the desktop
follows (its jobs relayed as `node:<name>/<id>`). Each client decides for
itself, by its own setting and focus, so a job two clients see is said
once by each. Left out: a job inside another (an export of a batch) and
the node's background upkeep (the image map, the stack suggestions). Its
title (export, batch, import, backup, health check or job, finished or
failed) is translated; its body is the job's title or error. The
`notifications.jobs` setting ("Notify when a long job ends", on by
default) turns it off; egui-pop's `notifications.desktop` setting still
decides between the desktop and a toast.

**Logs and crash reports** go to the user's state directory:

| | Logs | Crash reports |
|---|---|---|
| Linux | `$XDG_STATE_HOME/helios/logs/helios.log` (`~/.local/state/...`) | `$XDG_STATE_HOME/helios/crashes` |
| macOS | `~/Library/Logs/helios` | `~/Library/Application Support/helios/crashes` |
| Windows | `%LOCALAPPDATA%\helios\logs` | `%LOCALAPPDATA%\helios\crashes` |

The log file rotates at 5 MiB (three older files kept), at the
`developer.log_level` setting (`info` by default). It is set up as the
process starts, right after the single-instance check, so what Helios
says before its window opens is in it too. Each line is a time, a level
and a target, the crate or module that wrote it:

- `helios`: every notice the window shows (status bar and toast) and
  every Log panel entry, in English;
- `helios_gui::…`, `helios_connect::…`, `helios_library::…` and Helios's
  other crates: what they do for the user (`info`: an import, a picking,
  an account connected) and what failed (`warn`, `error`: a picking
  expired or refused, a step of a connection, a mask or preview that
  could not be drawn);
- `egui_pop` and third-party crates: the interface's own lines.

A bug report attaches `helios.log`: it holds no token or password, and
names a source by its kind, not by its account. A panic writes a crash report (the
version, the system, the backtrace, the last log lines and journal
events); the next start offers it in a toast. Nothing is sent. The
debug bridge's `logs` collector gives the file, its level and its last
lines, and the `logs.reveal` command ("Show the log folder", in the
palette) opens the folder.

**Not wired yet:**

- the window's batch exports (`library.export`) end with a toast in the
  window, not through `Shell::job_finished`: nothing calls it today;
- the tray icon (egui-pop's `TrayPlugin`): off by default would need a
  setting read before the application is built, a tray menu and hiding
  to the tray on close, more than a few lines;
- global shortcuts (egui-pop's `SystemKeysPlugin`): the plugin starts a
  desktop backend (an X11 grab, the Wayland portal) as soon as it is
  added, so off by default needs the same setting read at start; no
  Helios command has a system-wide key yet;
- the window's app id (`helios-gui`) differs from the desktop file's
  name, which the Wayland global shortcuts portal and some notification
  servers match on.

## Agents

**The agent socket (2026-11-08).** An agent (a script, an MCP client)
can drive a running Helios through egui-pop's debug bridge, served out of
the process by `egui-pop-agent` (egui-pop's `docs/agent-socket.md`). It
is off by default; the desktop window turns it on when asked, from the
settings (Developer, "Agent socket", the `developer.agentSocket` setting,
2026-11-08: it starts and stops at once, no restart) or from the
environment, whatever the setting says:

```console
$ EGUI_POP_AGENT_SOCKET=1 helios-gui
```

The socket is `$XDG_RUNTIME_DIR/egui-pop-agent-helios.sock` (mode 0600;
`EGUI_POP_AGENT_SOCKET=/some/path.sock` puts it elsewhere), and its path
is in the log when it starts. Turned off, the socket file goes and a
client still connected is refused. The bridge is read-only: an agent reads the
state (`snapshot`), lists the capabilities (`describe`), runs read-only
commands and waits for events; anything that changes the image or the
library is refused. Tests, pictures and tools never open it.

An MCP client connects through egui-pop's bridge binary, built from
egui-pop's repository with the `mcp` feature:

```console
$ cargo install --git https://github.com/quazardous/egui-pop egui-pop-agent --features mcp
$ claude mcp add helios -- egui-pop-agent-mcp $XDG_RUNTIME_DIR/egui-pop-agent-helios.sock
```

Its tools are Helios's capabilities, generated from `describe` (a
command `about.read` is the tool `about_read`), plus `snapshot` and
`wait`.

**Private data (2026-11-19).** The commands whose arguments or results
carry places, people, accounts or absolute paths (folders, imports,
exports, workspaces, accounts, metadata, keywords, album names: the list
is `privacy::PRIVATE` in helios-gui) are declared private to egui-pop.
Settings › Developer › Agents (egui-pop's Agents page, shown with the
agent socket) has a "Private data" switch per paired agent and for the
defaults: switched off, the agent is refused those commands. Whoever
reads it, the journal keeps a private command's name but not its
arguments (`"args": "<private>"`). Its result still reaches the journal,
since egui-pop's MCP bridge reads it back from there; a unit test fails
when a command whose title names a `path`, `folder`, `source`,
`account` or `item` argument is not in the list.

Settings › Developer › Agents' private data holds one switch,
`agents.private_without_grant` ("Agents may read private data (people,
places, paths) without a grant"), off by default (2026-11-29). On, Helios's
own agent answers stop asking the grant: `helios.library.photos` gives the
photos' names, paths, titles and tags unmasked and runs a `query` naming
people or places, `helios.workflow.list` gives the items' file names. Both
the masking and the query refusal ask one function
(`privacy::agent_reads_private`), read at each request, so they never
disagree. The same switch is egui-pop's private-data hook
(`egui_pop_agent::grants::set_private_allowed`, set by Helios's agent state
plugin): on, egui-pop no longer refuses the commands declared private and no
longer redacts the journal an agent reads (a private command's result);
off, the grant decides again, from the next request. Helios's own
redaction of a private command's arguments, made as the journal is written
(bug reports and the log read it too), holds either way.

**Destructive commands and argument schemas (2026-11-19).** The commands
that delete or forget data (photos to the trash, albums, keywords,
versions, nodes), overwrite marks or settings, sign an account out or reset
more than one value are declared destructive to egui-pop (the list is
`destructive::DESTRUCTIVE` in helios-gui). A command destructive only
with some arguments is listed with them in `destructive::DESTRUCTIVE_IF`
and declared with egui-pop's `destructive_if`: `library.export` asks only
with `clash: overwrite`. An agent's destructive call opens a
confirmation naming the agent and its arguments, and runs only once the
user accepts; the user's own runs are never asked. The commands agents
use most, and every destructive and private one, declare their
arguments' JSON Schema (`schemas::schema`): egui-pop refuses a call whose
arguments do not match before it runs (`command.refused`, by
`pop.command.args`), and MCP publishes it as the tool's `inputSchema`.
The schemas are loose on purpose (no `additionalProperties: false`),
since the user's own runs are checked too. Unit tests fail when a
command whose words say it may destroy is in neither list, or when a
command with arguments has no schema and no reason.

**Writing agents and scenarios (2026-11-19, paired 2026-11-20).**
`HELIOS_AGENT_PRESET=scenario` makes the bridge writable and pairs the
scenario runner in advance: at start Helios issues a pairing (agent id
`scenario`) with the scenario grant, every command, value writes and
`ui` actions, private data withheld; `scenario+private` adds private
data, which importing a folder or opening a file by its path needs. The
token is the one `EGUI_POP_AGENT_TOKEN` gives (32 characters at least),
else a new one Helios writes to the file `EGUI_POP_AGENT_TOKEN_FILE`
names, readable by the user only. The runner says `hello` with it
(`scenarios --token-file PATH`, or the same variables), and the grant
reaches that client only: unpaired clients still only read, and agents
the user pairs get the scenario grant too. Without either variable the
preset logs a warning and no runner writes. Destructive calls are still
confirmed by the user. The agent may then import, open images, change
parameters and undo, as a person would. It is meant for runs on a
throwaway library, never set by Helios itself. `HELIOS_AGENT_WRITE`, the
switch before the preset, was removed: it grants nothing and logs a
warning. Quick open's
`workbench.quickOpen.go` also takes `file:<path>`, so an agent opens an
image by its path. Helios's scenarios (`crates/helios-gui/tests/scenarios`,
egui-pop's `docs/scenarios.md`) are replayed that way by the box's
`scenarios` job: each on a fresh library with known photos, in a
headless compositor, with the invariants (no error toast, no failed or
unknown command, no untranslated text, helios-gui still alive) checked
after every step, and shots and the journal kept.

**State for agents.** Three collectors say what a scenario checks with
`Expect(Value(..))`: `helios.library` (`count`, `picked`, `rejected`,
`selected`, `selection`, `current` with its `id`, `name` and `path`,
`open_size`), `helios.values` (the image's parameters by path:
`helios.values.node/exposure/exposure`) and `helios.jobs`, read from
the node's promises as the Activity focus lists them (`idle`, `total`,
`running`, `finished`, `failed`, `cancelled`, and `list`, each one's `id`
(the promise's), `job` (the job it mirrors, when it does), `kind`,
`title` and `state`; work with no end, the image map, is listed but
never counted as running). egui-pop's `jobs` collector has the whole
jobs centre while it is there.

The photos themselves are read by `helios.library.photos` (2026-11-26):
the photos the views show, in their order with the current filter
applied, a page at a time (`from`, `limit`: 100, at most 1000; `next`
says where the next page starts), each with its `id`, `rating`, `flag`,
`labels`, dates, `edited` and `presence`. It is read-only, so an agent
allowed only to read follows the library. A photo's `name`, `path`,
`title`, `description`, `creator`, `copyright` and `tags` name files,
people and places: they are given only to an agent allowed private
data, `<private>` otherwise. Its `query` (2026-11-29), a Library search
text read by the vault's grammar (`helios_vault::rules::parse_text`),
lists the photos the text selects in the vault instead, in the library's
order, leaving the user's filter alone; a text the grammar refuses is
refused with its error. A query whose terms name people or places
(words, `tag`, `keyword`, `title`, `description`, `folder`, `album`,
`import`, and any term not known public) needs private data too: an
agent withheld it is refused, the refusal naming the terms. Rating,
dates, flags, labels, the camera and its settings, presence, backups
and culling are open to an agent allowed only to read. The masked
fields and the private terms are one list (`privacy::PHOTO_FIELDS`), so
they cannot drift apart. `helios.workflow.submit` names the folder
it writes to, so it is private: an agent withheld private data is
refused it.

## Parameters

Parameter widgets are generated from value descriptors and bound to the
value store (see [widgets.md](widgets.md)); a widget never holds its
value. A node whose parameters name groups (a macro's exposed ones,
grouped in its interface) shows them by section: the ungrouped ones
first, then a heading per group in the order of its first parameter,
which a click folds and unfolds as a list's row does (2026-11-03). A number is egui-pop's slider (`egui_pop::core::slider`, see its
guide `docs/sliders.md`) built from the descriptor: soft and hard
ranges, steps, unit, precision, the default to reset to, a logarithmic
bar when the module's hint asks for one, and a picker button at the
bar's end when the module declares a picker (its click publishes
`param.picker` with the path, for a picker tool to answer). A drag is one
gesture (one undo step; an agent's write meanwhile is refused; Escape
gives it up and leaves no trace), the arrows step, a double click
resets; the finer and coarser modifiers of a drag and of the arrows are
the pointer profile's (Photoshop's: Shift coarser and Alt finer; darktable's:
Ctrl finer, Shift coarser), and the slider's tooltip says them. The wheel follows egui-pop's pointer
profile, Photoshop's by default (decided 2026-10-22 as egui-pop's Adobe
profile, in place of darktable's decided on 2026-10-21; egui-pop split
Adobe's into Photoshop's and Lightroom Classic's, Photoshop's chosen as
the default on 2026-10-27, and a saved `adobe` is still read as
`lightroom`): the wheel scrolls the panel and a slider takes
it only once it has focus (a click, the keyboard), so scrolling past
sliders never changes a value (the rule decided on 2026-10-12, and
darktable's pitfall 7). A profile the user saved is kept. The first run
offers darktable's profile ("Coming from darktable?"), and Settings ›
Input › Pointer profile picks any: on darktable's, the wheel over a
slider changes it and Ctrl+Alt and the wheel scroll the panel; its
Wheel over sliders set to `guarded` gives the panel the wheel and the
slider only the focus or Alt.
The darktable profile follows darktable's behaviour (decided
2026-10-21); it deviates only for named bugs, listed here (none so
far). The wheel and Ctrl+Alt are darktable's sidebar scroll
(`darkroom/ui/sidebar_scroll_default` off), a double click on the
image leaves the darkroom as darktable's goes back to the lighttable.
Steps in a row on one slider (a held arrow's repeats, a turned wheel)
are one undo step; a held key repeats a step, never a command.
Enter types a value or an expression (`x * 2`, `x - 0,5`, `x` being the
value; units and either decimal mark accepted; past the soft range it is
forced up to the hard one, and says so); a click elsewhere drops what was
typed and lets go of the keyboard. Every finished change first runs
egui-pop's `slider.change` step (the slider named by the parameter's
path), where a plugin can veto it, snap it or follow it; then Helios
writes it to the value store as the user. Values are written in the
interface's language by egui-pop (`0,70 EV` in French). The scenarios of
`tests/input.rs` check
these rules with raw input events (wheel notches and touchpad streams,
drags across panels, double clicks, key repeats, focus). A dot on the left marks a value changed
from its default (click: reset); a diamond on the right, a value just
moved by someone else (the tooltip says who); an amber dot, a value held
by another origin's gesture. A list of numbers folds into a summary
(`12 points` for a path's or a brush's points, else `32 values`) that a
click opens below its row, a point a line: a long list never pushes the
next rows (a path's feather) out of view. A mask group's parameters
speak as the Masks panel does (2026-10-14): its operator is a list of
effects (union, soft union, intersection, …), each after the panel's
preview of it; its per-port opacities and inversions read one line per
wired port, the member's name and its value in words ("spot: opacity
30 %", "oval: inverted"), the port in the line's hint. Each widget
is found by its path
(`param:<path>`), is a slider to assistive technology, and its context
menu resets, copies the path, copies the value or pastes.

**Copy and paste (2026-10-27).** Through egui-pop's clipboard (its
ADR 0015; Helios's side is
[design/clipboard.md](design/clipboard.md)): while a parameter's widget
has the focus, Edit › Copy and Paste (Ctrl+C, Ctrl+V) copy it and paste
onto it, as `param.copyValue`, `param.copyPath` and `param.paste` do
for a parameter they name. A copy is the parameter with its type
(`application/x-helios.param+json`); other applications get the value
as shown (`+0.30 EV`), or the path for Copy path, with local paths,
secrets and embedded data left out (the toast says so). Either pastes
back: onto a parameter of the same kind (an integer and a number onto
each other, rounded), clamped to its range; text read with the
parameter's type (a value as shown, `on`/`off`, a choice, a list in
JSON, another parameter's path for its value). Anything else is
refused with the reason and Paste is greyed. A paste is one undo step
("Paste Exposure"); `param.paste {dry_run: true}` says what it would
set. Agents copy and paste in their own slot: they never read what the
user copied. Through MCP, `helios_clipboard` (what a slot holds, how
it fits an endpoint, its data on demand), `helios_copy` (from an
endpoint's selection, or an item given whole: a format and its data)
and `helios_paste` (into an endpoint, with `format`, `transform`,
`parts`, `if_rev` and a dry run) are egui-pop's `clipboard.*` run as
the agent on the desktop holding the workspace, in the slot
`agent:mcp`; without a desktop they are refused. The library's grid and filmstrip copy their
images and import what is pasted into them (see
[library.md](library.md), "Copy and paste").

![The Parameters panel, the exposure moved by an agent](gui/params-helios-dark.png)

**Curves and colour wheels (2026-10-13).** A list of floats whose hint
names an image tool (`ParamHint::widget`, carried by the descriptor) is
drawn by egui-pop's tool rather than folded into a summary:

- `ParamWidget::Curve`: egui-pop's curve editor over the points
  (`x0, y0, x1, y1, …` in 0..1; the list's count is twice the most
  points). A press on the curve adds a point and drags it, a double
  click or a right click on a point deletes it, a double click elsewhere
  goes back to the parameter's default; Page Up and Page Down select,
  the arrows move the selected point.
- `ParamWidget::Wheel`: egui-pop's offset wheel and its luminance slider
  over three values: the hue in turns, the chroma, the luminance
  (-1..1). A drag moves the puck relatively, a double click resets.

Each finished change runs egui-pop's step (`curve.change`,
`wheel.change`, named by the parameter's path; a plugin may veto or
redirect it), then is written as the user through the parameter's
descriptor (its range and count hold it): a drag as one gesture and one
undo step, keys in a row as one, Escape giving a drag up without a
trace. No module Helios ships declares one yet: the tools wait for a
tone curve and colour grading module.

## Image viewport

The image panel is egui-pop's viewport (`egui_pop::viewport`, decided
2026-10-11, built 2026-10-12): egui-pop draws, Helios supplies the pixels
and the colour (`helios-gui/src/viewport.rs`).

- **Pixels.** The engine is the viewport's tile source
  (`engine_source.rs`): a proxy of the whole image at a power of two
  first, then the exact tiles of what is visible at the view's scale,
  rendered on a thread of their own a union of neighbouring tiles at a
  time; a tile the view no longer needs is skipped. An edit renders
  again; the old tiles stay on screen until the new ones arrive.
- **Colour.** Tiles are linear Rec.2020 floats (the working space); the
  display transform, a matrix to sRGB primaries then egui-pop's clamp and
  encoding, runs in egui-pop's shader on the GPU.
- **The view** lives in the value store (`view/viewport/zoom`,
  `center_x`, `center_y`, `fit`), so commands, keys and agents move it.
  The zoom counts physical screen pixels per image pixel: 100 % is one
  image pixel on one screen pixel at any window scale. A drag is one
  gesture (an agent's write meanwhile is refused); none of it is an undo
  step nor saves the edit.
- **Gestures** are egui-pop's, from its pointer profile (Photoshop's
  by default since 2026-10-27, darktable's offered at the first run;
  the user picks another in the settings, Lightroom Classic's among
  them). On Photoshop's, a drag (or Space and drag) pans as the Hand
  tool does, the wheel pans (Ctrl: sideways), Alt and the wheel zoom
  around the pointer, and a click or a double click leaves the view
  alone. On Lightroom Classic's, a click toggles fit and 100 % (not a
  click the mask editor takes: a path's points, a shape's edge) and a
  double click leaves the view. On darktable's, a drag
  pans and Escape puts it back, the wheel zooms around the pointer and
  stops at 100 % when it crosses it (Ctrl: without stops; Shift and the
  wheel pan), a middle click cycles 100 %, 200 % and fit, a double click
  leaves the darkroom, back where it was opened from (Settings › Input ›
  Double click on the image: fit, or nothing); with the viewport focused, `+` and `-` walk
  the zoom ladder, `0` fits, `1` is 100 %, `2` is 200 %, the arrows pan. The commands
  `viewport.zoom.fit`, `viewport.zoom.100`, `viewport.zoom.in` and
  `viewport.zoom.out` do the same from the palette and for agents.
- **Before and after.** `viewport.compare` shows them side by side
  ("before" left of a split dragged by its handle, `view/viewport/split`);
  holding `\` shows "before" alone. "Before" is the edit as it was
  opened (not decided: the unedited image, or a snapshot taken by hand).
- **Mask display** (2026-10-21, see "The mask display" below). `M`
  with the image focused shows the selected mask over the image.
- **Copy the image** (2026-10-28). Edit › Copy the image
  (`viewport.copyImage`) renders the edited image whole, at full
  resolution, on a thread of its own and puts it on the system clipboard
  as 8-bit sRGB, as an 8-bit PNG export holds it (other applications read
  it as PNG on Linux, as a bitmap on Windows, as an image on macOS),
  without the mask display; a toast says when it is there.
- **Readout.** The working-space R, G, B of the pixel under the pointer
  show in the bottom left corner, and the mask's value while the mask
  display is on.
- **Pictures.** `viewport.display` is what is on screen,
  `viewport.scene` the float data of the view before the display
  transform (`gui.snapshot`).

![The image viewport, the readout under the pointer](gui/viewport-wbox.png)

### Scopes and the histogram

The Scopes panel measures the pipeline's output, not the screen: a
preview of what the viewport shows (its node's output, the whole image,
its longest side at most 256 pixels, in the working space), rendered on
a thread of its own from the viewport's engine and cache each time the
graph changes (`helios_gui::preview`). The navigator draws the same
preview.

- **The histogram** is egui-pop's (`egui_pop::viewport::histogram`,
  2026-10-13): the red, green and blue counts on a log scale, in stops
  (`scopes.stops`, 16 stops wide) or linear (`scopes.linear`), and its
  clipping markers lit by the share of pixels at or below black and at
  or above white.
- **Dragging the histogram** moves the exposure (darktable's gesture):
  the `exposure` of the selected node when it is an exposure, else of
  the network's first. The exposure moves by as many stops as the
  histogram did, the pointer's way; the drag is one gesture (one undo
  step, other origins kept off), egui-pop's `histogram.drag` step runs
  at its release (a plugin may veto or change it), and Escape gives it
  up without a trace. Focused, the arrows step it.
- **The waveform and the RGB parade** stay Helios's own pictures
  (egui-pop has none).

### The navigator

The Navigator panel (`helios.navigator`, closed until asked for, in the
start side bar or floating as a palette) is egui-pop's zoom control and
navigator over the viewport's own state (2026-10-13,
`helios-gui/src/navigator.rs`): the whole image drawn from the preview,
a frame around the part in view and a veil over the rest; zoom out, the
zoom, zoom in, fit and 100 % above it.

- A drag of the frame pans (Ctrl finer, Shift coarser; Escape puts the
  view back), a click elsewhere centres the view there, the wheel zooms,
  a double click fits; focused, the arrows pan, `+` and `-` zoom, `0`
  fits.
- Each change goes through egui-pop's `zoom.change` step once finished
  (a plugin may veto or redirect it) and the viewport's `before_view`
  hook, then into `view/viewport/*`, where the viewport reads it: a
  drag is one gesture holding the view against other origins, and none
  of it is an undo step.

### Drawn masks

The viewport draws the shapes of the mask being edited (a `mask_combine`
node: `view/masks/mask`, the network's first by default) and edits them
(2026-10-12, `helios-gui/src/masks.rs`).

- **What shows.** Each shape's edge and the end of its feather (dashed),
  from `helios_module_masks::outline`, mapped to the screen by the
  viewport, all as egui-pop's overlays: the selected shape emphasized
  (`selected()`), the others faint (`faint()`), the feathers dashed.
  The selected shape's handles are egui-pop's handle kit (24-point
  targets): the centre (move), a radius (size), a rotation, the
  feather; a path's corners, and the Bézier handles of its selected
  point when they are off their corner (`HandleKind::Control`, their
  lines to the corner under the overlays). A gradient's rotation and feather handles sit at
  least 80 points along its line, clear of its anchor.
- **A drag** writes the parameters the handle moves through the value
  store, as one gesture: one undo step, held against agents meanwhile;
  Escape puts the values back and leaves no step. Shift constrains the
  angle (a rotation to 15° steps, a move to the axes and diagonals),
  Ctrl moves the handle a tenth of the pointer. A path's corner carries
  its handles; a Bézier handle's partner mirrors it.
- **Clicks.** A click on a shape's edge selects it (the Parameters panel
  follows), on a path's corner selects that point. A double click on the
  selected path's edge adds a point there, the curve kept; Delete removes
  the selected point (a path keeps three). A double click on a handle
  resets it (a rotation to 0, a feather to none, a corner to sharp); the
  wheel over a handle adjusts it (a size or feather, a rotation), one
  undo step while it turns. Elsewhere the viewport's grammar holds: the
  wheel, a click and a double click do what the pointer profile says.
- **Hints.** While a handle is hovered, the status line says the
  gestures it takes, in the interface's language: what Shift snaps (an
  angle to 15° steps, or a move to the axes and diagonals), Ctrl's fine
  moves, and when they apply the double click's reset and the wheel.
- **Creating.** `mask.add.circle`, `mask.add.ellipse` and
  `mask.add.gradient` (`C`, `E`, `G` with the image focused) place a shape
  at the view's centre, sized to it; `mask.add.path` (`P`) starts the
  path tool: each click adds a corner, a click on the first one or Enter
  closes it, Escape gives up. The new node takes the mask's next free
  port.
- **State.** The mask, the shape and the point selected, the tool and the
  path being drawn are transient values (`view/masks/*`), never undo
  steps; the shapes' parameters are the nodes' (`node/<shape>/*`).
- **Agents** do the same through commands: `mask.select`, `mask.add.*`
  (with `params`, and `corners` for a path), `mask.path.close`,
  `mask.cancel`, `mask.point.add`, `mask.point.remove`,
  `mask.point.smooth`, `mask.handle.move` (one undo step).
- **Copy and paste (2026-10-27).** While the image or a row of the
  Masks panel has the focus, Edit › Copy (Ctrl+C) copies the selected
  shape, or every shape of the mask edited when none is selected
  (`application/x-helios.mask+json`), with the size of the image they
  were drawn on; other applications get their names and that size.
  Edit › Paste (Ctrl+V) adds them to the mask edited as new shapes
  (`mask.paste`), named as new shapes are (`circle2`), scaled to the
  image open: positions by its width and height, radii and feathers by
  its smaller side, a path's or a brush's points the same way, angles
  kept. When the aspect ratio differs, a shape keeps its relative place
  and the paste says to check the sizes. Paste special takes some
  shapes only; pasted into the graph view, shapes become nodes
  (`helios.mask-as-nodes`). Like creating a shape, pasting one is not
  an undo step yet.

Not yet: creating a shape is not an undo step and is not saved with the
image's edit (both change the network, which the value store does not
hold), shapes are deleted and reordered from the Masks panel only, and
the `--image` network has one mask (on its exposure).

![A circle and a path edited on the viewport](gui/masks-wbox.png)

The picture is a run of `helios-gui --image` on a synthetic picture in
wbox, driven by its command palette and pointer: a circle at the view's
centre, then a path of five clicks, closed. The path, selected, shows
its edge and its handles; the circle is drawn faint, its feather dashed.
The bench box's `masks-shots doc=yes` draws it again (see
[bench.md](bench.md)).

### The mask display

What a module or a mask node affects, shown on the image (2026-10-21,
`helios-gui/src/mask_display.rs`; the design and its choices are in
[design/mask-display.md](design/mask-display.md)):

- **What shows.** The row selected in the Masks panel: a member as its
  group reads it (after its refinements, before the group's opacity and
  inversion of it), a group, a refinement. With nothing selected, the
  module's final mask: what its blend reads. The blend's own opacity is
  not applied: the display says where the module acts, not how much.
- **How.** `overlay` lays the theme's `mask.overlay.color` (the accent
  by default) over the image by the mask's value, at
  `mask.overlay.opacity` (0.6), the image under it turned grey by
  `mask.overlay.desaturate` (1, as darktable shows it); `grey` shows the
  mask alone, 0 black and 1 white on an sRGB display.
- **One value.** `view/viewport/mask_display` (`off`, `overlay`,
  `grey`) is a view value: transient, never an undo step, never saved
  with the edit. `viewport.mask.display` cycles it (or sets `mode`),
  `viewport.mask.display.off` turns it off; `M` with the image focused
  and the Masks panel's Show mask button run the same cycle. The keys'
  `when` clauses can read it as `maskDisplay`.
- **While editing.** It stays on through handle drags, parameter
  changes, an agent's edits and undo, and follows the selection; with a
  module that has no mask it shows nothing and comes back with the next
  one that has.
- **Rendered** by the viewport's engine: the mask's node at the image's
  tiles' regions and scale, usually from the cache the image's render
  filled (the blend read it), composited on the viewport's render
  thread before the display transform. The navigator, the scopes and
  exports never show it; `viewport.scene` stays the image's data.
- **Pictures and agents.** `gui.snapshot viewport.display` pictures it;
  `helios-gui --mask-display overlay` (or `grey`) starts with it on, for
  pictures and benches. Without a window, the node's MCP tool
  `helios_export` writes any mask node's `mask` port as that grey
  picture with `as_mask`.

### The Modules panel

The Modules panel (`helios.modules`, in the start side bar,
`helios-gui/src/modules.rs`) lists the modules of the network shown, in
the order they were added (2026-10-21):

- **A row selects its module** (`view/graph/selection`, which the
  Parameters and Masks panels follow); the module it runs is named
  beside it. Shift+click selects a run of rows, Ctrl+click adds or takes
  out one (`view/graph/selected`), and **Make macro…** packages the rows
  selected (`macro.make`).
- **Macros.** A folded macro is one row, `macro <version>` beside it,
  with an arrow that opens it (`macro.open`), **Interface…**, which
  opens its interface editor (`macro.interface`), and **Publish…**
  (`macro.publish`, see "Graph view"); opened, its modules
  are indented under a heading row whose arrow folds it (`macro.fold`).
  A macro pinned at an older version than the workspace or Helios has
  offers **Update to 2** (`macro.upgrade`, one undo step): its values
  carried by name, those the newer version no longer shows dropped.
- **Bypass.** Each module with an input to pass through has a Bypass
  toggle: bypassed, it keeps its parameters and the image renders as if
  it were absent (see module-contract.md, "Bypass"); its name is struck
  through. The bypass is a value of the store, `bypass/<node>`: changing
  it is one undo step ("bypass exposure", "restore exposure"), saved
  with the image's edit like a parameter.
- **The command** `node.bypass` takes `node` (the selected module by
  default) and `on` (by default, the other way round); `Ctrl+/` runs it
  on the selected module, as darktable's and Blender's keys do (a
  keymap writes it `Ctrl+Slash`: egui-pop matches egui's key names, so
  `Ctrl+/` would never fire). Agents
  run the same command; a node's control endpoint answers `node.bypass`
  too (MCP `helios_node_bypass`).

### The Masks panel

The Masks panel (`helios.masks`, in the start side bar) shows the
selected module's mask network as a tree, on egui-pop's `TreeView`
(2026-10-13, `helios-gui/src/mask_tree.rs`):

- **What shows.** The module's mask (the group its `mask_blend` reads)
  is the root; each group (`mask_combine`) is a branch with its
  operator named by its effect (union for maximum, soft union for
  screen, intersection for minimum, multiply for product, add for sum,
  subtract from the first for difference, exclude for exclusion) and
  previewed before its row's eye: two soft discs folded by the
  operator, drawn in the theme's accent; each member a row with its icon beside it (circle, ellipse,
  gradient, path, brush, parametric, luminance, raster, AI object), and
  its inversion and opacity in its group when they are not the default,
  read from the group's per-port lists and said in words on its row
  ("inverted", "opacity 30 %", "hidden"; the root's own on its row).
  The refinements (blur, feather, levels) are rows of their own under
  what they refine: a member's between it and its group, the root's
  between it and the blend, after its members. So every node the engine
  renders for the mask shows (a test compares the panel's tree with the
  network rendered). Members are listed in port order, the order they
  fold in; a member wired to two ports of a group shows once per port,
  each row acting on its own port. Each row ends with an
  eye and a lock, which act on that row without selecting it. The selected module
  is `view/graph/selection`: a masked module shows its mask, a mask's
  node the mask it is in, and an unmasked one the first masked module's;
  a line above the tree names the module masked ("Mask of exposure").
  A mask with no member applies the module everywhere, and says so above
  the tree rather than leaving a lone row that looks broken.
- **Live.** The tree is read from the graph and the value store every
  frame, and what changed reaches the view through its `TreeHandle`:
  a shape drawn on the viewport, an agent's write, an undo, a member
  moved show at once, the open branches and the selection kept.
- **Selection, both ways.** Selecting a shape in the tree selects it on
  the viewport (its handles, the Parameters panel), its group becoming
  the mask the viewport edits; selecting a group makes it that mask.
  Selecting a refinement shows its parameters in the Parameters panel;
  it is not inverted, hidden, locked or moved (no eye or lock on its
  row, and a drag of it is refused).
  A shape selected on the viewport, by a click or `mask.select`, is
  selected in the tree.
- **Edits.** F2 renames a member in place: a label in the store
  (`label/<node>`), the node keeping its name, one undo step; the field
  starts from the name, not from the row's decorations. Labels and
  locks are saved with the image's edit (its `marks`) and come back
  when it opens again. Invert and
  Opacity (the row of buttons) toggle the selected member's inversion
  and its opacity (none or full) in its group, one undo step each; for
  the root, the group's own. A row's context menu (`helios.masks.row`,
  a right click) runs the same commands on that row's member, whatever
  is selected, and adds members (Add); its entries are short verbs
  (Rename…, Invert, Opacity off or full, Lock or unlock, Take out of
  the mask), filled when it opens in the interface's language, while
  the palette keeps the commands' titles with their arguments. A row's eye turns its member's
  opacity off or back to full; its lock (`lock/<node>`, one undo step)
  keeps a member from moving, from leaving the mask and, for a shape,
  from being edited (no handles on the viewport, `mask.handle.move`
  refused, no path point added, removed or smoothed), and keeps a group's members where they are. Take out (a button)
  or Delete (with the tree focused) takes the selected member out of
  its group; a right click only opens the row's menu, never deletes.
  A group that holds members is taken out only once a person confirms
  (a danger dialog, its members going with it while taking out is not an
  undo step); agents and the confirmed command
  (`mask.member.delete` with `confirmed: true`) are not asked.
  The buttons and the line naming the mask say their keys and gestures
  when hovered (F2, Delete, drag and drop, `C`, `E`, `G`, `P` on the
  image), in the interface's language. A member dragged
  before, after or into a group is rewired there, its opacity and
  inversion with it; a drop the network cannot take (beside the root,
  into a shape, into a full group or into itself, a locked member or
  group) is refused by the
  tree (`TreeView::can_drop`): the target is marked while dragging, and
  dropped there nothing moves and the reason is shown. Add… adds a shape or a
  parametric member (which reads the masked module's input) to the
  selected group.
- **Agents** do the same through `mask.member.move`, `mask.member.delete`,
  `mask.member.invert`, `mask.member.opacity`, `mask.member.rename`,
  `mask.member.lock` and `mask.add.parametric`.

Not yet: moving, deleting and adding members change the network, which
the value store does not hold: they are not undo steps and are not saved
with the image's edit; an undo across them may give a group's opacities
and inversions to the members now on those ports. A deleted member stays
in the network, unconnected (the graph cannot remove a node yet), and
the Parameters panel still lists it. A drawn shape's own opacity and inversion (its parameters) are
not shown in the tree, only its group's for it.

![The Masks panel beside the image](gui/mask-tree-wbox.png)

The picture is a run of `helios-gui --image` in wbox, driven by its
command palette: a circle, an ellipse and a gradient added, the circle
hidden (as its row's eye does), the ellipse inverted and locked (as
Invert and its row's lock do), and the gradient selected. The bench
box's `masks-shots doc=yes` draws it again (see [bench.md](bench.md)).

The picture is a run of `helios-gui --image` in wbox (a headless nested
compositor). Beside the same run of the viewport it replaced, the image's
pixels differ by at most one code value (egui-pop's tiles are half
floats), 96 % not at all; the surround is now the theme's
`viewport.surround`, aliased to egui-pop's `viewport.background`.
