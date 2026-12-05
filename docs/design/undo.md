# Undo and history on the Helios side: kernel, vault, networks, agents, node

Status: **decided** (2026-10-14): the owner accepted the plan and answered
its open questions (see "Decisions" at the end). Built so far: the first
migration step (the fixes below); egui-pop's `History` contract over the
value store as one scope, `edit` (`HeliosHistory`, part of step 4); each
step's place on the context stack, so an undo made elsewhere says where
(2026-10-28); the History panel and the agents' `history.*` commands
over that scope (part of steps 5 and 7, 2026-10-28; see "Built: the
History panel" below); agents' requests as attributed groups, undoable
alone (step 5, 2026-10-28; see "Built: agents' groups and attribution"). The generic part (the contract between
kernel and interface, the focus rule, grouping, the history panel, a
survey of darktable, Lightroom, Photoshop, Blender, VS Code, Krita and
GIMP) is egui-pop's ADR 0014, "Undo: histories owned by the kernel,
routed by focus, projected by the interface" (accepted), and its
analysis. This note covers what Helios
does: which histories it keeps, where, how network edits become steps,
how they are saved with the image's edit, and how agents and nodes
take part.

## What exists today

Read from the code on `main` (2026-10-14), and on the workspace-edit
branch where said.

| History | Holds | Scope | Persisted | Limit | Ctrl+Z | Gaps |
|---|---|---|---|---|---|---|
| Value store (`helios-values::Store`) | `Step { label, origin, changes: [(path, old, new)], place }`; gestures (a drag: one step, Escape cancels and leaves none); groups (held arrows and wheel, masks panel edits) | one store per window, every image and the workspace mixed | no | none | `edit.undo` → `HeliosHistory` (egui-pop's `History` contract, scope `edit`) → `Store::undo`; vetoed while a gesture is open (`plugins::History`); also `param.undo` | unbounded; not cleared when another image opens, so an undo may write the previous image's values into paths of the same name; one step per agent write |
| The image's edit (`helios-vault` versions, `EditSession`) | a content-addressed version per committed step (a write, a gesture's end, an undo, a redo, an agent's parameter, a decision answered), a drag every second as "in progress"; parameters by node, marks (labels and locks), the decision book | per image (a line of first parents from a head; two writers make two heads) | SQLite, one transaction per step; survives `kill -9` (survival scenarios gate a release) | none | an undo or redo of the store is saved as a new version; history only grows | the network's shape is not saved (only parameters of the nodes known when the image opened); undo stacks not rebuilt on reopen; the desktop saves every version as `user`, the node as `control`, whoever made the step; nothing lists or checks out versions |
| Network edits (masks panel, `mask.*` commands) | adding a shape, moving, taking out, rewiring: graph calls, no record | per image, in memory | no | n/a | not reachable | not undo steps, not saved; an undo across them can give a group's opacities and inversions to the members now on those ports; taking out a group with members asks for confirmation because it cannot be undone |
| Masks panel values | rename, invert, opacity, lock: store groups | per image | as versions (marks and parameters) | as the store | as the store | fine |
| Library fields (`Vault::apply`) | field commands (rating, reject, pick, labels, tags), one audit row per change (old, new, who, job) | the library | SQLite, audit kept | none | not reachable | no undo; the audit could give one but has no batch id |
| Stacks (`stacks.suggest` decisions) | accepted (whole or corrected) or declined, by whom | the library | vault documents | none | not reachable | no undo; dissolving is the only way back |
| Import and duplicates | a job: files referenced or copied, duplicates skipped, kept or asked | the library | files and catalogue rows | n/a | not reachable (2026-11-07: one `library` step per import, see below) | nothing to undo but the catalogue rows; files are never deleted |
| Workspace (workspace-edit branch) | the whole state as one store value `workspace/state`; each edit, reset or parts import one group | the window's workspace | files written at once | as the store | as the store, mixed with image steps | save as template is not a step (it writes a file); panel moves are saved but not steps |
| Workspace, agents (workspace-edit branch, `Files::save_step`) | the state before each agent step, as files | one workspace | files, survives restarts | last 20, no redo | MCP `helios_workspace_undo` only | a second history the desktop neither writes nor reads |
| Decision book | every answer, who, model, inputs | per decision node | inside the version | none | not an undo | fine: a record |
| Bus journal, workflow journal, logs | events, claims | process, vault | ring of 1024; vault documents | | | logs, not histories |

One gap found while reading: a drag held longer than a second and then
given up with Escape has already saved an "in progress" version; the
cancel moves no commit, so nothing is saved after it, and a quit or a
kill at that moment leaves the given-up values at the head. The next
committed step repairs it. Saving a version on cancel when an "in
progress" one was written closes it.

Fixed (2026-10-14), with the two gaps of the table above: the value
store's undo and redo steps are forgotten when another image opens; a
drag saved in progress and then cancelled saves the values it put back
(a version labelled "<gesture> (cancelled)"); each version names who
made its step (`user`, `agent:<id>`, `script:<id>` on the desktop; on a
node, the request's `who` for a decision, else `control`).

On a node, each `set-param` and decision answer is saved as a version
before it is answered; there is no undo verb on control or MCP for an
image's edit, and `batch_start` / `batch_end` make no history.

## Recommendation in one paragraph

Helios's kernel owns three kinds of history behind egui-pop's `History`
contract: **the image's edit** (one scope per image, durable, built on
the version line it already writes), **the library** (one scope, marks
and decisions, from the audit trail), and **the workspace** (one scope
per workspace, durable, the files' undo records shared by the desktop
and agents). A network edit is a step of the image's scope carrying
the structure it changed and the values it moved; a version carries
the whole network, so saving and undoing are the same operation. Agent
requests are groups, attributed in the version. A node's steps are in
the vault; the desktop shows them, never undoes them by Ctrl+Z.

## Where each piece lives

| Crate | What |
|---|---|
| `helios-core` | `history`: the owner (`HistoryService`), the scopes, groups (one per request), the refusal rules; the graph's verbs needed for structural steps (remove a node, a patch type with its inverse) |
| `helios-values` | `Step` gains its scope, place (frame path), group and an optional network patch; a cap per scope; steps cleared per scope when an image closes |
| `helios-vault` | version metadata `step: {kind: do | undo | redo | jump, of}` beside `label` and `origin` (not part of the id); the network in the edit; an audit batch id; snapshots as named refs |
| `helios-template` | the workspace's undo records, written by the desktop too, with redo |
| `helios-gui` | `HeliosHost::history()`; the scopes' focus targets (viewport, parameters, masks → image; grid, filmstrip, stacks, duplicates → library; workspace commands → workspace); the history panel |
| `helios-node` | the same service, headless: undo, redo, jump and groups over control and MCP |

## The image's scope

**A step is a version.** Today each committed step already writes a
version; the step's kind and what it undoes become version metadata
(not hashed, like the label and origin): `do`, `undo of <v>`, `redo of
<v>`, `jump to <v>`. From the line of versions and these markers the
service rebuilds exactly the undo and redo lists on reopen, so Ctrl+Z
after a restart (or after `kill -9`) walks back the same steps. Without
the markers a rebuilt Ctrl+Z would undo an undo.

**Labels and origins kept.** The version's label is the step's label
(message id and arguments, rendered when shown); its origin the step's
(`user`, `agent:<session>`, `control:<client>`, `import:xmp`), no longer
the surface's.

**"In progress" versions** stay in the line (they are what `kill -9`
keeps) and are folded into the gesture's final step in the panel.

**Limits.** In memory, 500 steps per image; older ones are paged from
the vault when the panel scrolls, and Ctrl+Z past them reads them too.
Versions are small text; nothing is pruned automatically.

**Compress.** Versions are content-addressed and each id covers its
parents, so removing a middle version rewrites every later id. A
"compress history" therefore writes one new version with the current
edit, marked `compressed from <v>`, and retires the old line (its
versions kept, hidden, still reachable by id); snapshots are kept
pointing where they were. It is explicit, never automatic, and can be
undone like any jump. Not built for now (decided 2026-10-14).

**Jump and snapshots.** A jump to an older state writes a new version
with that state (`jump to <v>`), so it is a step like any other; a
snapshot is a named ref to a version, listed at the top of the panel,
and gives the viewport's comparison its "before" (the open question
"the unedited image, or a snapshot taken by hand" gets both).

Built (2026-11-25, #5258 R5): every version an edit session saves
carries `{"step": {"kind": "do" | "undo" | "redo" | "progress" |
"cancel"}}` in its metadata, beside the workshop session
(`helios_vault::edit_steps`). The undone version is not named (`of`):
`edit_steps::rebuild` finds it from the line. It keeps the states the
steps reached and a cursor. An undo or a redo moves the cursor to the
nearest state with the version's edit (several steps undone between two
saves are one move). An undo of the first step reaches the unedited
image. A replay that reaches no known state (a jump to a replaced line)
reads as a new step. Versions saved in progress and cancels are no step.
A version with no marker reads as `do` (or `progress` when its label
says so), so older lines need no migration.

Built (2026-11-25, #5522): when a photo opens with no parked line (after
a restart or a crash), `history.resume` reads `library.edit.history` (the
head's line rebuilt on the node) and installs it into the value store
(`Store::install_image_line`, capped at 500 steps, only onto the values
the line reached). Each step is the difference of its two edits as value
paths (`node/…`, `bypass/…`, the marks' `label/…` and `lock/…` the store
holds); a path one edit does not name holds its default. Rebuilt and
loaded, a line of 300 versions has a test with a deadline: 20 ms in a
release build, 2 s in a debug one (about 0.5 s measured there).
Since 2026-12-05 the read is made off the frame (it took over 10 ms of
`image.opened`'s 4 ms budget): the line is installed at a coming frame,
when the node answers, only if the photo is still the one open and has
no step of its own yet.

## Network edits

**The step.** A structural edit (create or delete a shape, add, move or
take out a member, rewire) is one step of the image's scope, carrying a
`NetworkPatch`: nodes added (with their module and parameters), nodes
removed (with their whole content, so they can come back), edges
removed and added, and the values it moved (opacities and inversions
the rewiring shifted between ports, labels and locks). The patch has an
exact inverse. The service applies it under the graph's lock and the
store's together, so the viewport, the Masks panel and the store never
see one without the other, then saves one version.

**Consequences.**

- Taking out a group that holds members needs no confirmation: a toast
  says what went, with Undo. Agents and the confirmed command keep
  working as they do.
- The graph needs a remove verb (a deleted member today stays in the
  network, unconnected).
- An undo across a rewiring no longer moves values onto the wrong
  members: the patch moves them back.
- egui-pop's graph widget emits edits without an inverse (`Delete`
  lists ids only); Helios builds the patch from its own graph, not from
  the widget's event.

## Saving a network edited this way with the image's edit

Decided (2026-10-14): A, the whole network in each version, an image
keeping its own once edited. The analysis follows. Today a version carries the
parameters of the nodes known when the image opened, and the network's
shape belongs to the surface (the workspace's network, or the one given
with `--image` or `--graph`). Three ways:

| | A. The whole network in each version | B. A patch on the workspace's network | C. The network as an object referenced by hash |
|---|---|---|---|
| What a version holds | modules, parameters, edges, marks, decisions | parameters plus the structural edits since the workspace's network | parameters plus `network: <hash>`; the network stored once per distinct shape |
| Opening an image | self-sufficient | needs the workspace's network as it was | self-sufficient, one more read |
| The workspace's network changes later | the image keeps its own | the patch may no longer apply | the image keeps its own |
| Size | a few kilobytes per version | smallest | smallest after the first |
| Undo | restore the parent's edit | invert the patch | restore the parent's edit |
| darktable | close: each history item copies the forms list | | |

**Recommended: A now, C later if size calls for it.** A version
becomes a full description of the image's edit, as a version's id
already promises; saving, undo and jump are all "write that edit".
C is an optimisation of A with the same meaning, adoptable without
breaking a version (`network` inline or by hash). B makes every image
depend on the workspace staying as it was, which a parts import or a
reset breaks.

What follows from A (decided with it): an image
first opened takes the workspace's network; once saved, it keeps its
own, and a later change of the workspace's network does not reach
edited images unless the user asks ("Use the workspace's network",
itself one step).

Versions written before the change hold parameters only: they open as
today (the workspace's network, the parameters by node name), and the
next step saves the whole network.

## The library's scope

- Field commands become undoable: each `Vault::apply` batch gets a
  batch id in its audit rows; an undo applies the inverse commands with
  a compare-and-set (each field must still hold the batch's new value),
  otherwise it is refused with "changed since by <who>".
- A stack accepted is undone by dissolving it and reopening the
  proposal; a declined one by reopening the proposal; each one step.
- An import is a job; the library step it leaves (when it finishes) is
  "Import 120 images", undone by removing the catalogue entries it
  added; copied files stay on disk, and the dialog says so. A Keep in
  the Duplicates panel is the same for one file.
- Session or durable: for the session only (decided 2026-10-14), as
  Lightroom; rebuilding it from the audit trail after a restart comes
  later.

### Built: an import as a library step (2026-11-07)

- **The scope.** `library` (`crate::library_history` in helios-gui) sits
  beside `edit` behind `HeliosHistory`, for the session only, with no
  snapshots, preview or undo of one step. It is active while the
  Library, the Filmstrip or the Duplicates panel is drawn; the edit
  scope stays always active. Ctrl+Z picks the newest head among the
  active scopes by time, so each edit step is stamped when the owner
  first sees it (its revision is read every pass); library step ids
  start at 2^48, apart from the value store's.
- **The step.** Each import that changed the library, finished or
  cancelled, records one step, "Import 124 photos", holding what it
  changed as a value: for each image it touched, its rows before
  (`None`: new) and after, as `helios_vault::Changes` (locations,
  fields, signals, versions; the import's report carries them, with the
  list of files it copied). Undo is `Vault::revert`, redo
  `Vault::replay`, each one transaction.
- **The vault.** `Store` learnt `remove_location`, `remove_version`
  (refused while a child names it) and `remove_image` (with its fields;
  refused while a location or version names it), on every store and the
  test wrappers, checked by the contract. Audit rows stay. A revert
  keeps what changed since: an image to forget that gained a version or
  a location is left whole, a field or the signals are set back only
  where they still hold the step's value.
- **Files.** Nothing on disk moves: copies stay in the library folder,
  and a later import finds them there by their hash. Agents walk only
  their own steps, so an import's step is the user's.
- Not built: field batches, stack decisions and a Keep in the
  Duplicates panel as library steps.

### Built: a command batch as one library step (2026-11-14)

- **The group.** `command.batch` opens a group around its steps
  (`rpc::Service::group`, closed when the batch returns, after a failed
  step or a cancel alike). On the desktop's endpoint it is the window
  commands' (`WindowCommands::group`): the endpoint thread's while the
  batch runs, a batch within a batch staying in the outer one. Each
  window command run in it carries the group to the window's thread,
  and what it asks of the library (a rotation, a removal, an album
  change) is stamped with it when asked, the shell's queued actions
  keeping the batch their command ran in, so a user's click meanwhile is
  never taken in. A window command whose work waits for the frame now
  answers once it is done, so a batch sees a queued step's failure and
  stops there.
- **The step.** The writes are recorded when the node answers them, as
  before; a stamped one goes into its batch's step while that step is
  the newest, else starts one. The step holds each command's changes in
  order, undone last first and redone in order, all or nothing (a set
  refused puts back those already walked). It is labelled "Agent: 3
  commands" and made by the batch's origin (`agent:mcp`, the CLI's
  `cli`); a batch by the user is "3 commands". An agent walks only its
  own batches; the user walks every step.
- A batch whose steps change nothing undoable (an export, a theme)
  leaves no step. Node commands run in a batch (not the window's) are
  not the desktop's history, as when run alone.

### Built: the library's walks off the frame (2026-11-14)

- **The user's walk.** Ctrl+Z, Redo and a jump in the library's scope
  never wait on the node from the frame: the steps move in the line at
  once (an undone step marked in progress), and a thread of the
  history's asks the node to walk them. Walks asked meanwhile queue
  behind it and are applied in the order asked; the status bar says
  "Undoing “…”…" while one is in flight. The history's shell joins that
  thread when it drops.
- **A refusal.** A walk the node refuses (all or nothing, a batch's sets
  included) is put back where it was, with every walk queued behind it,
  since they were asked of a line that is no more; a toast says why. A
  redo refused after a new step cleared the redo list is dropped, as
  the list was.
- **Others' walks.** An agent's or a script's walk waits for the walks in
  flight, then for its own answer, so what it reads is what was done.

## The workspace's scope

One history per workspace, written to its undo records (the files the
agents' tools already use), by the desktop and by agents alike, with a
redo list; the cap stays 20 states or grows (they are small). The
`workspace/state` value leaves the image's mixed stack. Save as
template is not a step (it writes a file elsewhere). Panel moves stay
view state, restored by the context stack, not undone.

Status (2026-11-20, #5258 R2): the split is done in memory. The value
store keeps two lines, the image's and the workspace's
(`helios_values::HistoryScope`, `Store::in_history`), and the desktop
shows them as the `edit` and `workspace` scopes. A photo switch drops
the image's line only. Since R3 (2026-11-21) Ctrl+Z follows the focused
view, see below. Writing the workspace's line to the undo records is
still to do.

## Ctrl+Z follows the focused view (T3 + B)

Decided (2026-11-20): the owner settled the model of the per-photo
history in two choices, T3 (who routes and who owns) and B (how big a
step is).

- **The view routes.** The tools hang around a view (the darkroom, the
  graph, the Library), and Ctrl+Z goes to the view that has the focus,
  never to whichever step is newest.
- **The variant owns its history.** The focused view passes Ctrl+Z to
  the photo variant it shows; two views of the same variant share its
  one history, and an undo shows in both.
- **Changes to the same module amend the open step until it is
  sealed** (darktable's model). Another module, an undo or a jump, the
  focus leaving the photo, a photo switch, the end of an agent's group or
  an explicit Commit seals it.
- **A gesture that touches several modules at once** (a preset, a
  macro, a pasted edit, the camera's default look) is one step, sealed
  at once: one Ctrl+Z undoes it whole.

### The lines

| Line (egui-pop scope) | Holds | Views that route to it | Kept |
|---|---|---|---|
| `edit` | the open photo's edit: module values, masks, a workshop applied to the photo | the viewport, the modules, masks, parameters, scopes and navigator panels (`helios_gui::history::EDIT_FOCUS`) | per photo: parked on a switch (`helios.history.scope`), back when the photo opens again (`helios.history.resume`), for the session, 20 photos of 500 steps at most; dropped when the photo's values moved meanwhile |
| `workspace` | the workspace's real edits: the network, macros, sub-workspaces, workshop design, name, icon, keys, tools, a reset | the graph and the Workshops (`WORKSPACE_FOCUS`) | across photos, for the session |
| `library` | imports, albums, removals, rotations, keywords, metadata, stacks, command batches | the Library's grid, filters, filmstrip and duplicates (`library_history::FOCUS`) | for the session |

View state (zoom, sort, panels, auto-advance, the layout) is on no line
(R1): it is saved straight to the workspace's files and never undone.

### The routing

Helios sets egui-pop's `Routing::Focus` (the shell, at start). Each of
Helios's scopes lists the panels that route to it (`ScopeInfo::focus`),
and Ctrl+Z, Ctrl+Shift+Z, Edit › Undo and an agent's undo without a
scope go, in order, to:

1. a focused text field: its own undo;
2. the innermost focused surface with a local scope (the theme editor,
   the settings window, a diagram workshop's own history);
3. nothing while a modal is open;
4. the scope of the innermost focused panel that names one;
5. with the focus where none is named (the menu bar, nothing clicked),
   the scope focused last, while one of its panels is still shown;
6. then the newest step among the scopes shown.

Redo goes to the same scope as undo. A scope is active, and reachable,
only while one of its panels is shown. The pick goes through egui-pop's
`pop.history.target` step before it is used, so a before-hook can name
another scope, or none; Helios adds none today. A raw `Store::undo`
walks the image's line only: code that means the workspace's walks it
through `Store::in_history(HistoryScope::Workspace, …)`, and
`Store::undo_newest` stays for a host with no view to route by (a test
that does not focus a view).

### Amend and seal

A gesture (a drag) or a group (held arrows, the wheel, a preset, the
masks panel's edits) is one step whatever it touches. Since R7
(2026-11-26), on the photo's line, a step that changes one module (its
values or its bypass) stays open: the next step of the same module and
the same origin amends it instead of making one, so dragging the
exposure three times is one Ctrl+Z (`Store::set_amend`, on in the
desktop). A gesture's or a group's step (a drag, an aim) amends only a
step of the same gesture (same label), a plain write only a plain
write, and either only a step given the same aim (its reason), so each
keeps its label and its why: a drag after a write is its own
"drag exposure" step. The open step is sealed by a step of another module, a step
of several modules (sealed at once), a step on another line (the
workspace's), an undo, a redo or a jump, the photo leaving, a snapshot
taken (it names the state at that step), and the Commit command
(`photo.commit`, `Store::seal`). A value typed into a
parameter's field (a number or an expression) is a deliberate entry:
the rack seals before and after writing it, so it is a step of its own
that neither an earlier nor a later drag amends. An agent's steps are
its request's group and never amend a step. Each amend is committed and
saved; a version saved for one is marked `amend` (`StepKind::Amend`),
and the history rebuilt after a restart folds it into the step before.
Sealing when the focus leaves the photo's views is still to do.

### Out of scope

- The diagram workshops (node graph, workflow, macros) keep their own
  history: the `workspace` line, or a workshop's local scope where it
  has one. A photo's history never holds a diagram edit.
- The library's history stays its own line, never a photo's.
- Compare any step with the live edit (R8, credited to darktable PR
  #23136).

### Reading a photo's history (R6)

`photo.history` (read-only, so any agent client may run it) answers a
photo's steps by its id, never its path, open or not: those its saved
versions say (`library.edit.history`), one line oldest first, each with
its index, version, label, origin and time, and `undone` for those a
redo makes again. A page holds `limit` steps (50, at most 500), the
newest unless `from` names the first index; `total`, `undone` and
`more` say the rest. The edit each step reached comes only with
`edits: true`. The open photo's step still going (a drag) is not in it
until it ends and is saved.

### Slices

| # | Slice | Status |
|---|---|---|
| R1 | View state off the undo path | done (2026-11-20) |
| R2 | The `workspace` line split from `edit` | done (2026-11-20), persistence to the undo records to do |
| R3 | Ctrl+Z follows the focused view (egui-pop's `Routing::Focus` and `pop.history.target`, Helios's focus sets) | done (2026-11-21) |
| R4 | Per-photo stacks kept across switches | done (2026-11-25), session only; the RAM budget in `helios-cache` to do |
| R5 | Step markers in the versions; undo rebuilt after a restart | done (2026-11-25): markers and the rebuild (`helios_vault::edit_steps`), the rebuilt line loaded into the store on open (#5522) |
| R6 | `helios.photo.history`, read-only | done (2026-11-26): the read-only command `photo.history` (`helios_gui::shell::photo_history`), any photo's steps from its versions, paged |
| R7 | Amend and seal (B), Commit | done (2026-11-26): same-module steps amend the open step on the photo's line, `photo.commit` seals it, `amend` versions folded in the rebuild; sealing on the focus leaving to do |
| R8 | Compare any step with the live edit | to do |

## The plugins' scope

A plugin's own values (`plugin/<id>/<key>`, declared by its `[ui] rack`,
`docs/extensions.md`) are not the image's: a camera's ISO stays when
another photo opens. Their steps are a third line of the value store
(`HistoryScope::Plugin`, the desktop's `plugins` scope), undone and
redone apart, kept across photos (2026-11-21, #5111 P2). Each committed
step, undo and redo of a plugin's values is told to it (`ui/changed`). The scope names no panel (its cards are in Settings): it is
walked from the History panel, by agents naming it, or as the newest step
where the focus names no scope.

## Agents

- **Groups.** Each control or MCP request is one group; an agent may
  open a longer one (`history_group` with a label, closed by
  `history_close` or when its session ends). The group is one step and
  one version, labelled "Agent ‘<session>’: <label> (n changes)".
- **Attribution.** The step's origin is the agent's session, saved in
  the version and shown in the panel and on the parameter (the
  Parameters panel already names who moved a value).
- **Undo only the agent's batch.** From the panel or `history_undo
  {group}`: allowed when no later step touched the group's targets;
  otherwise refused with what touched them, and the panel offers to
  undo both. This is VS Code's rule for a workspace edit.
- **Tools.** `helios_history {scope, from, limit}`,
  `helios_history_undo {scope, group?, if_rev, dry_run}`,
  `helios_history_redo`, `helios_history_jump {scope, version, if_rev,
  dry_run}`, `helios_history_snapshot {scope, name}`; the workspace's
  `helios_workspace_undo` becomes the workspace scope's undo. On the
  desktop they arrive with its inspect and control endpoint (decided
  with the context stack); until then through egui-pop's commands.

### Built: the History panel (2026-10-28)

egui-pop's `HistoryPlugin` is on in Helios, over `HeliosHistory`:

- **The panel** (`egui_pop.history`, end side bar, closed until asked
  for) lists the `edit` scope's steps under Start; a click jumps there
  through `edit.jump`, vetoed like an undo while a drag is going.
- **The commands** `history.list`, `history.read`, `history.undo`,
  `history.redo`, `history.jump` (`scope`, `if_rev`, `dry_run`; `to`
  for a jump) run in the interface (egui-pop's `IN_INTERFACE`), never
  through Helios's dispatch, which would hold the host and with it the
  owner.
- **MCP**: `helios_history_list`, `helios_history_read`,
  `helios_history_undo`, `helios_history_redo`, `helios_history_jump`
  go to the desktop holding the workspace open (as the workspace and
  context tools do) and run these commands there as the agent; without
  such a desktop they are refused. Not built yet from the plan above:
  the image, library and workspace scopes, and the node's own history
  service (snapshots: see below).

### Built: agents' groups and attribution (2026-10-28)

- **One request, one step.** Each request the desktop answers for an
  agent opens a request on the value store (`Store::begin_request`):
  every step the agent makes meanwhile joins its group, and the group's
  steps that follow each other are one step, the agent's (`Step.group`,
  `StepInfo::group`). The user's steps meanwhile stay their own. The
  answer names the group's number.
- **A longer group** is not opened and closed by separate calls
  (`history_group` and `history_close` above): an agent passes the same
  `group` name to the edit tools instead, and the calls make one step
  labelled with that name while no other step comes between; a step in
  between starts a new step of the same group, and undoing the group
  takes both. Nothing is left open when an agent goes away.
- **Attribution.** The step's origin is the agent; egui-pop's History
  panel names it after the label ("Retouch skin (3 values)
  (agent:mcp)"). Agents reaching the desktop through MCP are all
  `agent:mcp` until the server forwards which client it serves.
- **Undo only the agent's batch.** `Store::undo_group`, VS Code's rule:
  allowed when no later step outside the group changed one of its
  values, otherwise refused with those steps' labels; each step undone
  goes on the redo list. The user reaches it by "Undo an agent's last
  changes alone" (`param.undoAgent`); an agent by `helios_history_undo
  {group}`.
- **Undo this step** (2026-11-03). The panel's context menu on a row
  (egui-pop's `edit.undo_step`) undoes that step alone by the same rule
  (`Store::undo_step`); an agent by `helios_history_undo_step {step}`,
  in its lane. The step goes on the redo list, as a group does.
- **Replaced steps** (2026-11-03). The redo list a new step drops is
  kept in the value store as a line leaving from the head
  (`Store::replaced_steps`), shown by the panel's "replaced" toggle
  (decision 5 below); a jump reaches one (`Store::jump_replaced`: back
  to where its line left, then along it, the redo list there replaced
  in turn), in the agent's lane. Session only, cleared with the rest
  when another image opens.
- **The agents' lane.** An agent's `history.undo`, `history.redo` and
  `history.jump` walk only its own steps; one of the user's or of
  another origin refuses them (`HeliosHistory`), as the workspace's undo
  for agents already did.
- **Snapshots** (2026-11-04, the owner's option A): a snapshot is the
  vault document pinned at the next save, not a ref on a version
  written at once. Taking one (egui-pop's `history.snapshot`, the
  panel's "Take a snapshot") saves nothing: `HeliosHistory` records its
  name, the value store's head step and the values there in a book it
  shares with `Persist` (`crate::edit_snapshots`). Each frame, once
  everything committed is saved and no gesture goes on, `Persist` pins
  the pending snapshots taken at the step the saved edit holds to the
  session's head version (to no version for an image never edited: the
  image with no edit), and writes the image's pinned snapshots as one
  vault document (namespace `snapshots`, keyed by the image;
  `Vault::set_snapshots`, a document of the existing store, so no
  schema change). The book remembers the state that frame found saved
  (head step, committed count, version): a snapshot taken there, before
  any new step, is pinned at once and written at the next frame, even
  if the history moves on in between. Pending ones are shown "(not saved yet)" and are not
  in the vault: a quit, a kill or another image opening loses them; one
  whose step the history left before a save stays pending for the
  session. On open, the image's snapshots are read back with the values
  of their versions. A restore (`history.restore`, `edit.restore`)
  writes the values that differ (parameters, bypasses, labels and
  locks) as one group step, "Restore “<name>”", which the next frame
  saves as a version and an undo takes back; it waits for a drag like
  an undo, refuses before writing when a node it changes is outside the
  sub-workspace entered, and the shell shows a toast with Undo. An
  agent takes and restores with `helios_history_snapshot` and
  `helios_history_restore` (its restore is its own step), and reads
  them with `helios_history_read`. Not yet: the comparison's "before"
  from a snapshot, and a
  `pending` flag of egui-pop's own (the name carries the mark until
  Helios moves to an egui-pop that has it).
- **The hover preview** (2026-11-04). `HeliosHistory` answers egui-pop's
  `History::preview`: the pointer on a row of the History panel (a step,
  a replaced step, a snapshot) shows the image as it was there, and the
  panel lists what differs ("exposure: +1.00 EV (now +0.30 EV)"; a
  parameter of a node not named after its module says the node:
  "exposure (exposure_1)"). The values there (`Store::values_at`, what a
  jump would write, nothing walked; a snapshot's differing values) are
  an overlay of the value store that only the graph renders from
  (`Store::set_preview`, read by `sync` through `Store::shown`). It is
  never a write: no step, no commit, no sequence number, no event, so
  the edit is not saved, the vault is not written, and widgets, agents
  and the save keep reading the live values; ending it marks its paths
  dirty and the graph comes back to the live values, bit for bit.
  egui-pop asks once per row entered (none while the pointer rests), and
  the owner wakes the window only when what is shown changed: one render
  per row crossed, as a slider's step costs. A drag going on gets no
  preview (its values stay on screen), a write to a previewed value
  shows through, and another image opening ends it. A replaced step
  whose line left from a replaced step gets no preview (no jump reaches
  it either); values of nodes the network no longer has are listed but
  not rendered (the graph has no node to show them on); a snapshot's
  labels and locks the store does not hold are left out. No MCP tool:
  egui-pop has no preview verb, and an agent compares states with
  `helios_history_read`.
- **Not yet:** the group in the saved version (versions name the agent,
  not the request), and a paste into the graph or the masks, applied at
  the next frame, is a step of its own outside the request.

## The node and other processes

- A node's steps are versions in the vault with the node's origin; its
  own service undoes them over control and MCP, as above.
- The desktop's Ctrl+Z covers the desktop's steps only. When a version
  from another writer appears on the image shown (another head), the
  history panel shows it as another process's ("Edited by node ‘box’,
  12 changes"), with "Open that edit" and "Keep mine"; the status line
  says "Edits by node ‘box’ are not in this window's undo".
- A batch run on a node is a group per image on the node; reverting it
  from the desktop is an explicit "Revert to before the batch" (a jump,
  one step on the desktop), not Ctrl+Z.
- The desktop does not see another process's events today (the catalog
  version counter is per process); following versions written by a node
  needs the relay to carry `helios.edit.saved`, or a poll of the image's
  heads: part of building this, not a new decision.

## Flows

**K** is `HistoryService`, **S** the value store, **V** the vault,
**UI** egui-pop's projection.

### A slider drag

```
user : presses on Exposure      → S: gesture "Exposure" opens, paths held
user : drags                    → V: "Exposure (in progress)" each second
user : Escape                   → S: old value back, no step; V: a version
                                  restoring the values before the drag
                                  (fixed 2026-10-14, see above)
user : drags, releases          → S: step; K: image scope step, place root
K    : V: version {label "Exposure +0.30 EV", origin user, step do}
UI   : "Undo Exposure +0.30 EV"; the panel folds the in-progress rows
```

### Taking a member out of a mask group

```
user : selects group "Face", Delete
K    : NetworkPatch {remove edges Face→group port 2; members' ports
       shifted: opacity and inversion of port 3 moved to port 2}
K    : graph and store changed under one lock; V: version with the
       whole network, label "Take out ‘Face’"
UI   : toast "‘Face’ taken out" with Undo; no dialog
user : Ctrl+Z → inverse patch; V: version {step undo of <v>}
```

### An agent's batch undone as one

```
agent: helios_history_group {label "Retouch skin"}  → g7
agent: six helios_set_param under g7, then close    → K: one step
V    : version {label "Agent ‘retouch’: Retouch skin (6 changes)",
       origin agent:retouch, group g7}
user : moves Exposure meanwhile (not in g7)
user : panel, g7's row, "Undo this"  → K: g7's targets untouched since
       → undone, one version {step undo of g7's version}
       (had Exposure been in g7: refused, "Exposure changed after it",
        the panel offering to undo both)
```

### A workspace import

```
user : Add from ‘Wedding’…, parts and sides chosen, confirmed
K    : workspace scope step "Add parts from ‘Wedding’"; undo record
       written with the state before; the image reopens through the
       new network
user : Ctrl+Z in the viewport → the newest step among the image's,
       the library's and the workspace's is the import → undone; the
       record's state written back; the image reopens
agent: helios_workspace_undo would have done the same, on the same records
```

### Undo after reopening the app

```
user : three steps on an image, then kill -9 in the middle of a drag
start: V: the head is the drag's last "in progress" version
K    : rebuilds undo [step1, step2, step3, drag (partial)], redo []
       from the versions' step markers
user : Ctrl+Z → the partial drag is undone (one version), then step3…
```

### Ctrl+Z in a text field versus the viewport

```
user : F2 on a member, types "Fac", Ctrl+Z → the field's own undo
user : Enter → step "Rename to ‘Fa’" (a label, in the version's marks)
user : focus on the viewport, Ctrl+Z → the rename is undone
user : in the theme editor, Ctrl+Z → the theme draft (egui-pop's local scope)
```

### Undo while in another place of the context stack

```
user : in sub-workspace s1, sets a parameter → step, place root›s1
user : leaves to root; Ctrl+Z
K    : the image's scope is active in root too → undone, a version
UI   : toast "Undone in s1" with "Go there" (read from the step)
```

Built (2026-10-28) for the value store's steps: each `helios_values::Step`
keeps the place it was made in (`Store::set_place`; a gesture or a group
the place it began in), which `contexts::follow_place` keeps on the
stack's place shown, each frame once the interface's logic ran.
`HeliosHistory` gives it to egui-pop as `StepInfo::place`, and egui-pop's
context stack says "Undone in <place>" (or "Redone in") with Go there
after an undo, a redo or a jump that walks a step made out of sight.

## Migration

1. Two fixes on their own, before anything else: clear the value
   store's stacks when another image opens; save a version when a
   gesture that wrote "in progress" is cancelled. Done (2026-10-14),
   with each version's real origin.
2. The step markers, labels and origins on versions; rebuild on
   reopen; survival scenario "undo after `kill -9`".
3. Network edits as steps: the graph's remove verb, `NetworkPatch`, the
   whole network in the version (option A), the confirmation dialog
   replaced by a toast.
4. egui-pop's contract (ADR 0014): `HeliosHost::history()` with the
   image, library and workspace scopes; focus targets.
5. Agent groups and attribution; the `helios_history*` tools.
6. The library's undo (audit batch id); stacks; import.
7. The history panel, jump and snapshots, compare.

Undoable edits added after this note was written are covered by step 3:
the workspace network's `network.*` commands, `node.bypass`, the
workspace's imports (one store step each today), and the clipboard's
pastes (decided in docs/design/clipboard.md, one undo step each). Their
library side (an import's catalogue entries, pasted library images)
belongs to step 6.

## Risks

- **Two truths for the image.** The store's stack and the version line
  must not diverge: the service writes the version inside the step,
  and the rebuild on reopen is checked against the live stack in
  tests.
- **Patches that no longer apply.** A network changed by another writer
  (a second head) is never patched: the session continues its own
  head, as versions already do.
- **Groups left open.** A group dies with its origin (the agent's
  session, the request); `describe history` lists open ones.

## Decisions

The owner's answers to the open questions (2026-10-14), the same as in
egui-pop's ADR 0014:

1. Saving the network: each version keeps the whole network (A); an
   image keeps its own once edited.
2. Library undo: for the session only; restoring it from the audit
   trail after a restart comes later.
3. Ctrl+Z takes the newest step among the active scopes (the image
   shown, the library, the workspace), after a focused text input and a
   focused local scope. Replaced (2026-11-20, T3): Ctrl+Z goes to
   the focused view's scope, see "Ctrl+Z follows the focused view".
4. Compress history: not for now.
5. The dropped redo states: hidden in the history panel, with a toggle
   that shows them as "replaced" rows.
6. A copy-import undone removes the catalogue entries only, never the
   files.
7. The cap: 500 steps per scope in memory, and a host can change it.
8. The code editor keeps its own local scope.
