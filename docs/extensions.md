# Extensions: modules and plugins

Status: **decided** (2026-10-11). It answers: what separates a
plugin from a module, and does Helios need both? darktable paths are
relative to its source tree.

## What others do

| System | Kinds | Processing extended by third parties? | Trust |
|---|---|---|---|
| darktable | processing modules (`src/iop`), utility modules (`src/libs`), Lua scripts | no: modules build in-tree, a library whose version differs from darktable's is refused (`src/common/module_api.h`); Lua cannot touch the pipe | none for Lua (full `io`, `os`) |
| vkdt | modules only: files (`params`, `connectors`, `params.ui`), shaders, optional C | in-tree | none |
| VS Code | extensions, declared by contribution points (commands, keybindings, configuration, views), loaded on activation events, in a separate process | — | workspace trust limits the workspace, not installed extensions ([docs](https://code.visualstudio.com/docs/editing/workspaces/workspace-trust)) |
| Blender | extensions (add-ons, with a manifest and declared permissions since 4.2) and nodes; node groups are reusable data | custom nodes are not open to add-ons in the evaluators | permissions are disclosed, not enforced; review is the safeguard ([manual](https://docs.blender.org/manual/en/4.2/advanced/extensions/getting_started.html)) |
| AVS/Express | modules, macros, applications: everything is an object of the network, UI included | yes | none |
| GIMP | GEGL operations (reusable, non-destructive) and plug-ins (separate processes) | yes, as operations | crash isolation by process |
| Lightroom Classic | plug-ins for menus, export and publish services, metadata | no | — |

Lessons:

- Every system with a large third-party ecosystem separates pure
  processing from extending the application.
- darktable mixes GUI code into processing modules, which blocks their use
  without a GUI; AVS shows the same tangle at scale.
- A binary interface tied to the exact application version shuts third
  parties out of processing (darktable).
- Scripting interfaces that break on minor versions, and updaters that move
  scripts past the installed application, hurt users (darktable's script
  manager).
- Permissions that are only declared are theater (VS Code, Blender): either
  enforce them or call them disclosure.
- Hard-bound keys and untyped settings pile up (darktable's free
  `plugins/*` configuration keys).

## Proposal: two kinds, one manifest

**Module**: a pure, deterministic unit of a network, as in the module
contract ([module-contract.md](module-contract.md)): ports, a typed
parameter schema with versioned migrations, no IO, no UI code, no
commands of its own. What a surface needs to show it is declared (widget
hints, a node header, parameter actions a shortcut may target). Modules run
headless anywhere, and can be sandboxed (WebAssembly, GPU kernels) without
asking anyone to trust them.

**Plugin**: everything that extends the application: panels, views,
commands, importers and exporters, vault fields, AI resolvers, sync
backends. A plugin is the **unit of packaging**: it may ship modules.

**Saved sub-networks** (macros, node groups) are user data, not a third
kind of code.

## The manifest

One declarative format, read before any code loads (as VS Code's
contribution points):

- **identity**: id (reverse domain), version, license, the Helios versions
  it works with, and the version of each interface it uses (the module
  contract and the application interface are versioned apart);
- **modules**: names, parameter schema versions, ports;
- **commands**: id, title, category, the condition under which they apply;
- **keybindings**: suggestions only, with a `when` context; the framework
  resolves conflicts and the user owns the map (see
  [shortcuts-research.md](shortcuts-research.md)); parameters of modules
  are actions with elements and effects, so a key can reach any slider
  without the plugin choosing one;
- **settings**: typed by a schema, under the plugin's id, with defaults and
  a page; no free configuration keys (see "The configuration contract"
  below);
- **panels and views**: area, the views they belong to, a `when` context;
- **services**: importers, exporters, vault fields, resolvers, sync
  backends;
- **activation events**: code loads when first needed;
- **capabilities**: network, file scopes, other processes, secrets, GPU,
  AI models, each with its reason;
- **text**: a title and a description in English, translated with the
  commands' titles in the plugin's own catalogues beside the manifest
  (`i18n/<locale>/*.ftl`, keys `plugin-<id>.title`, `.description`,
  `command-<command id>.title`, and `<id>-…` for its own messages).
  `helios_i18n::plugins` loads them through egui-pop's prefix-owned
  catalogues: a key that is neither the plugin's nor one of its declared
  commands' is refused, so a plugin never rewrites another's text.

## The configuration contract

What a plugin, a module or a connector lets the person configure is
declared once, as data (`helios_core::config`), at three levels: the
plugin itself (`[settings.<key>]`), each account it connects
(`[account.settings.<key>]`) and each source it reads
(`[source.settings.<key>]`). Settings renders the first two, the import
window the third; built-in connectors (folder, card) declare theirs in
code with the same types (`ConnectorProvider::config`).

```toml
[settings.quality]
type = "int"            # bool, int, float, string, choice, path, secret
default = 90
min = 1                 # int and float: min, max, step
max = 100
step = 1
label = "Quality"       # English; the key's name when absent
help = "The JPEG quality of the previews it asks for"
group = "Previews"      # the heading it is shown under
order = 0               # its place in its group, then by name
per_library = true      # may differ per library (own settings only)
restart = true          # a change restarts the plugin (own settings only)

[settings.mode]
type = "choice"
choices = ["auto", "custom"]
default = "auto"

[settings.cache]
type = "path"
path = "folder"         # or "file"
visible_when = { mode = "custom" }   # a list: any of its values

[account.settings.token]
type = "secret"         # kept in the keyring, never shown back: no default
label = "Access token"
```

`about`, which older manifests give, is read as `help`; a key without a
default is unset until the person sets one. Labels and help are
translated in the plugin's catalogues as the message
`setting-<id>-<key>` (`account-setting-…`, `source-setting-…`) with the
attributes `label` and `help`. A contract gives a JSON Schema of its
values, checked by the same checker as the node's command params, and the
manifest is refused when a declaration is wrong: an unknown type, a
default that does not fit its key (type, bounds, choices), a secret with a
default, a choice without choices, a path without its kind, bounds on a
key that is not a number, `visible_when` naming a key the level does not
declare, account settings from a plugin without `[[connect]]`, or source
settings without the `import.source` or `importer` service.

**In Settings.** Settings > Plugins has a page per plugin installed: its
permissions, then its own settings, drawn from the contract by the
Settings app's form framework. Each key is a setting `<id>.<key>`: a
toggle, a number within its bounds and step, a text, a choice, a file or
folder with Browse, or, for a secret, a masked text. `visible_when`
shows a key only while the keys it names have those values; a
`per_library` key offers "Set for: This library". The app's values are
kept in `plugins.json` in the configuration folder (by plugin, then
key), a library's in that library's settings layer through the node
(its `plugin-settings` table), secrets in the system keyring under
`plugin:<id>`: a secret set shows as a mask, and is never written to a
file, a log or a settings export. A value read that the contract refuses
(unknown key, wrong type, out of bounds) is left out, and the Settings
window says why; a library value another client changes shows at once.

**To the plugin.** A plugin is handed its values as it starts and with
each call: `initialize` carries its own settings as `settings`
(`<id>.<key>`) and as `config.plugin` (by key), and every call's params
carry `config.plugin` too. A source plugin's calls (`source.*`) also carry
`config.account` and `config.source`: the account's values (the facts its
`[[connect]]` forms kept, its secrets from the keyring, under the
account's id) and its source's (the parameters the import window's "Add
a source…" and "Edit source…" keep with the source). Each level is its
contract's defaults under the person's values that fit it; a value the
contract refuses is left out and the log says why, never with the value.
Secrets are read from the keyring as the plugin starts (its own) or as
the call is made (an account's), and go to the plugin alone: never to a
file, a log or a notice. When the person changes a plugin's own settings,
a running plugin gets the notification `settings/changed`
(`{settings, config: {plugin}}`), or, when a key that moved says
`restart = true`, it is stopped and starts again with them on its next
call.

The import window draws a source's parameters (its connector's
`[source.settings.*]`, choices and secrets aside) with egui-pop's
parameter widgets, from the same descriptors as Settings, their texts
from the plugin's catalogue (`source-setting-…`); a value its contract
refuses is said with the reason, and Next waits. When the source is an
account's, the same step shows the account's own settings
(`[account.settings.*]`, under "Account settings"), kept on the account
when the wizard ends: the values on its document, its secrets in the
keyring under the account's id (a secret set shows as a mask).

## Health checks

A plugin declares its problem checks (Help > Health check) through the
same health contract as Helios's own modules (`helios_health::Declaration`):
each `[[health]]` gives its id, its title, what it watches, the levels its
findings may have, the fix commands they may offer, and when it runs.

```toml
activation = ["onService:import.source", "onHealth"]

[compat]
interfaces = { protocol = 1, "import.source" = 1, health = 1 }

[[health]]
id = "accounts"                         # runs as `<plugin id>.accounts`
title = "Google Photos accounts"
watches = "Each Google Photos account still signs in"
levels = ["ok", "warning"]              # ok, warning, problem
fixes = ["import.reconnect"]            # the commands its fixes may run
every_minutes = 360                     # runs every 6 hours (at least 5); daily when absent
on = ["volumes"]                        # and at once when a volume comes or goes
```

Every check runs a while after Helios starts, then on its own clock
(`every_minutes`, daily without it) and at once on the events it names
(`volumes`: a disk or a card plugged in or out). "Check now" runs them
all. Each check's last findings are kept apart, so a run of some checks
leaves the others' as they were; Help > Health check groups them by
owner: Helios's modules, then each plugin.

Helios registers each check under the plugin (its owner, the plugin's
id) and runs it with the others: it starts the plugin on `onHealth` and
calls `health.check` with `{check, accounts?, config}`, waiting 20 s at
most. `accounts` comes to a plugin with `[[connect]]`: its connector's
accounts, each `{id, label, state, auth}`, `auth` an access token Helios
renewed, or null when it has none to give. The plugin answers
`{findings}`, each `{about?, level, message, detail?, fix?}`, a message
as `{key, english, args}` and a fix as `{command, args, label}`; a
finding's id is the check's, then `/about`. A disabled plugin, or one
waiting for a permission, is not started and its checks say nothing (the
plugins' own check says why). A plugin that does not start, crashes,
does not answer in time, answers what is not findings, or a finding
outside its declaration (a level or a fix it does not declare), gives
that check's "failed" problem in place of its findings. A declaration
that is unsound (an id that is not lowercase, nothing watched, no
levels, a level twice, a fix that is not a command id, `every_minutes`
under 5, an event twice, no title, an id twice) refuses the plugin with its reasons, as a bad setting does; so do
`[[health]]` without `onHealth` or without the `health` interface.

## Declared pages

A plugin shows more than its generated settings through pages it
declares, never draws: egui-pop admin manifests in JSON beside its
manifest (the `ui` interface, version 1). Helios reads and checks them
before anything of the plugin runs, so a page shows for a plugin that is
stopped or failed to start, and a refusal is said at once.

```toml
[compat]
interfaces = { protocol = 1, "import.source" = 1, ui = 1 }

[ui]
pages = ["ui/settings.json"]            # at most 8, inside the plugin's folder

[[commands]]
id = "google-photos.api-check"
title = "Check that Google Photos' Picker API answers"
read_only = true                        # a status or a record list may read it
```

A page declares one section, `main` in the `plugins` scope: its groups
join the plugin's own section of Settings > Plugins, after its
permissions. What a page may hold:

- fields bound to the plugin's own settings (`<plugin id>.<key>`) or to
  drafts of its own tasks (`<plugin id>/…`). A contract key the page does
  not place keeps its generated field, so no setting becomes unreachable;
- actions naming the plugin's own commands, or a navigation command
  (`admin.open`, `help.health`);
- statuses and record lists reading the plugin's own `read_only`
  commands; row fields and row actions naming its own commands;
- callouts.

Registered widgets, hooks (field, status, records or confirmation
hooks), other sections, scopes and wizards are the host's. Every text
(titles, descriptions, help, callouts, confirmations, columns) is a
message id of the plugin's own catalogue (`<plugin slug>-…`), translated
there. A file is at most 256 KB and a page at most 200 items; a newer
format is refused. A brick this Helios does not know (a newer `node`) is
left out before the page is read. Whatever is refused is left out alone,
with its reason, in a callout on the plugin's section and in the log; the
rest of the page still shows and Settings is never broken.

The official Google Photos plugin declares its settings page this way
(`plugins/sources/google-photos/ui/settings.json`): its Picker API
address, a status saying whether the address answers, and a Test
connection button, both through its `google-photos.api-check` command.

## Declared controls

A plugin also declares **controls**: values of its own and a card of
controls for them, drawn by the host through `helios-rack` and
`egui_hud`, never by the plugin. They are rack declarations in JSON
beside its manifest (`[ui] rack`, the same `ui` interface, at most 8
files), read and checked before anything of the plugin runs.

```toml
[compat]
interfaces = { protocol = 1, device = 1, ui = 1 }

[ui]
rack = ["ui/controls.json"]
```

```json
{
  "version": 1,
  "title": "io-github-quazardous-helios-gphoto2-camera-capture",
  "values": {
    "iso": {"type": "choice", "label": "…-iso", "choices": ["auto", "100", "200"], "default": "auto"},
    "shutter": {"type": "float", "label": "…-shutter", "min": 0.000125, "max": 30,
                "default": 0.008, "unit": "s", "logarithmic": true}
  },
  "case": {"items": [
    {"part": {"name": "iso", "control": "implicit"}},
    {"part": {"name": "shutter", "control": "implicit"}}
  ]}
}
```

- **Values.** Each key (lowercase letters, digits, `-`, `_`) is a value
  of the store at `plugin/<plugin id>/<key>`, declared when the plugin is
  enabled with its type (`float`, `int`, `bool`, `choice`, `text`), its
  range, step, unit, precision and default. Its label and description
  are message ids of the plugin's own catalogue. Their steps are the
  plugins' history scope, kept when another photo opens.
- **The card** is an `egui_hud` case: each part names a value and the
  control it is edited by, a control of Helios's catalogue (its type
  checked against the value) or `implicit`, the value's own managed
  control (a slider for a number, a menu for a choice). `egui_hud`
  patches (`{module: <plugin id>, param, control, jack}`) add parts too.
  A plugin adds no control of its own, and the card's chrome is the
  host's. It shows in the plugin's section of Settings > Plugins.
- **Checks.** A part naming a value not declared, a control not in the
  catalogue or one whose type does not fit, a value badly typed, a text
  that is not the plugin's message id, a patch of another plugin's
  values: each is left out with its reason, said on the plugin's section
  and in the log, and the rest of the card stays. A file is at most
  256 KB, 200 values and parts in all; a newer format is refused whole.
- **The values stay on the host's side.** A drag is one undo step and
  a drag given up leaves no trace, as for any parameter (inside the
  Settings window, Escape is the window's own for now: it closes it). A plugin
  never writes its values over the protocol (`ui` 1); it hears each
  committed change as the notification `ui/changed` (`{paths, values,
  cause}`: the store paths, the values by key, `edit`, `undo` or
  `redo`), once per step, once per undo or redo, never for a drag's
  frames or a drag given up. A stopped plugin is not started for it: it
  is handed its values at `initialize` (`ui.values`, by key).

The gphoto2-camera example declares its capture controls this way (ISO
as a choice, the shutter speed as a number of seconds) and sets each
change on the camera with `gphoto2 --set-config`.

## Declared tools on the image

The same rack file declares **tools on the image**: handles over the
open photo on the plugin's own number values, drawn by the viewport
(egui-pop's overlays, `egui_hud`'s handle kinds), never by the plugin.

```json
"tools": [{
  "name": "focus",
  "label": "io-github-quazardous-helios-gphoto2-camera-focus",
  "when": "focus-show",
  "handles": {"format": "egui_hud-handles/1", "handles": [
    {"name": "focus", "kind": "point", "centre": {"x": "focus-x", "y": "focus-y"}, "look": "move"}
  ]},
  "ranges": {}
}]
```

- **Handles** are an `egui_hud` handles file: each a kind that carries
  its maths (`point`, `radius`, `feather`, `angle`, `line`) with its
  look, Shift snap, double-click reset and wheel. A handle writes `float`
  values the plugin declares and may read a `bool` (a feather in
  proportion). Its position is in the photo's pixels.
- **`ranges`** holds, by handle, the tool's own `[min, max]` for the
  first value it writes, inside the value's range (a feather no wider
  than 200). `when` names a `bool` value: the tool shows while it is on;
  without it, the tool shows whenever a photo is open.
- **Checks.** A handle of a kind this Helios does not know is left out
  with its reason, the tool's other handles kept; `custom` (code) never
  comes from a file. A handle on a value not declared or not a number,
  a label not in the plugin's catalogue: left out, said on the plugin's
  section and in the log. A tool left with no handle is left out.
- **Gestures stay on the host's side**, as for the card: a drag is one
  undo step in the plugins' scope, Escape gives it up with no trace, a
  double click resets, the wheel turns one step, Shift snaps as
  the handle declares (the masks' rule); the plugin hears the
  committed change by `ui/changed`, never a drag's frames.
- **On the host's own parameters**: a tool with `"module": "mask_circle"`
  is drawn on each node of that module in the photo's graph, and its
  handles read and write those nodes' parameters (`x`, `y`, `radius`…),
  not the plugin's values. It needs the brokered `edit.controls`
  capability, declared in the manifest and granted by the user: without
  it the tool is not shown and the reason is on the plugin's section and
  in the log; a grant or a revoke shows at once. A drag is one undo step
  in the photo's own history, not the plugins' scope.

The gphoto2-camera example's focus point is such a tool: a point on
`focus-x`, `focus-y`, shown while its card's switch is on, which sets
the camera's live-view zoom position when a drag ends.

## Packaging and trust

- A signed archive: the manifest, the plugin's code, its modules.
- A plugin's modules are held to the module contract alone and run
  sandboxed, so a module can be used without trusting the plugin around it.
- Capabilities are enforced: plugins run out of process and reach Helios
  through brokered interfaces. Until that exists, the manifest calls them
  what they are, a disclosure.
- One reviewed registry, plus self-hosted ones, so forks are not split from
  their extensions.

## Proof of concept

`crates/helios-plugin` runs external plugins out of process, behind a
broker. It covers what is needed to judge the design, not the packaging
(no signed archives, no registry).

**Protocol.** A plugin is a directory holding `helios-plugin.toml` and any
executable that speaks JSON-RPC 2.0 over its standard input and output,
one message per line (the shape of LSP and MCP, without their headers).
The broker reads the manifest first and refuses it, before anything runs,
when the id is not a reverse domain, the Helios version is outside the
range it gives, an interface or its version is unknown, a capability is
unknown or comes without a reason, an activation event names nothing the
plugin declares, or its configuration contract is wrong (a setting's
default that does not fit its type, among others). The
manifest's command runs in the plugin's directory (a program found there
is run from there, any other is looked up on `PATH`).

The broker starts a plugin on its first activation event
(`onStartup`, `onService:<service>`, `onCommand:<id>`) and sends
`initialize` with the Helios version, the interface versions it speaks,
the capabilities granted and the plugin's settings (`<id>.<key>`, typed
by the manifest, the person's values over the defaults; see "The
configuration contract"); the plugin answers, then gets `initialized`. Calls wait
at most a timeout, after which the plugin gets `$/cancelRequest`. The
plugin may send `$/progress` and `$/log` notifications; a request from the
plugin is answered "method not found", since Helios offers plugins nothing
but the calls it makes. A plugin left idle, disabled, or whose grants
change is sent `shutdown` then `exit`, and killed if it lingers; so is
every plugin when Helios exits.

A crash costs that plugin alone: the call in flight fails at once with the
plugin's last line of standard error, a `Crashed` notice goes out, and the
next call restarts it, after a wait that doubles with each crash in a row.

Four services: `importer` (see "Importers" below), `import.source` (a
source of the import window, such as `google-photos`: see
docs/google-photos.md), `metadata.read` (an image path in, fields out,
each with the tag it came from: camera, lens, exposure, GPS, keywords…)
and `device` (`device.list`, `device.info`, `device.capture`,
`device.download`, with progress). The desktop declares these commands
on its registry, so its menus, palette and agents run them like any
other: `plugin.list`, `plugin.capabilities`, `plugin.enable`,
`plugin.disable`, `plugin.grant` (`granted: false` takes the capability
back), `plugin.revoke`, `metadata.read`, `device.list`, `device.info`,
`device.capture`, `device.download`, and the commands plugins contribute
(`[[commands]]`), each run in its plugin, which starts on
`onCommand:<id>` and holds to its grants as on any call. A contributed
command whose id is taken already is left out, said in the log.

One plugin's start holds no other: a plugin is started outside the lock
of its state, marked as starting meanwhile, so a call to another plugin,
`plugin.list` and the idle sweep go on; a second call to the plugin that
is starting waits for that start and shares its process.

**What is enforced: crash isolation plus brokered data.** Each capability
is either *brokered*, where the broker controls the access and checks it
on every call, or *ambient*, where the plugin's process could act on its
own:

- `images.read` (brokered): a plugin is handed only the path of the image
  it is asked about, after the broker resolved it; without the grant the
  call is refused and the plugin not even started. Read-only is what it is
  told, not yet what the system enforces.
- `source.read` (brokered): an importer is handed only the file or
  folder the user picked for it, checked first against what the importer
  declares; picking it is the grant, for that one scan (a portal's
  pattern), so no standing grant is kept.
- `folder.write` (brokered): a download goes to a fresh staging folder;
  the broker keeps only the plain files the plugin reports inside it,
  moves them into the destination itself and removes the rest.
- `edit.controls` (brokered): a plugin's tools on the image may move
  the photo's own module parameters; the host shows such a tool only
  while the capability is granted.
- `process.spawn`, `device.usb`, `network`, `secrets`, `gpu`, `ai.models`
  (ambient): the broker cannot police them, so it refuses to start the
  plugin until the user grants each one.

**Asking, and remembering the answer.** The user grants capabilities
when they are first needed: an action of a plugin that lacks some of the
capabilities it declares (connecting a Google Photos account) opens a
consent dialog instead of running, with the plugin's name and id and each
capability it asks for, with the reason its manifest gives. Allow grants
them all and runs the action again; Don't allow runs nothing and says
where to allow them later. `source.read` is never asked: picking the
source is its grant.

The grants are kept in the user's settings layer (the node's `user`
layer, so they follow the person), as the table `plugin-grants`: each
plugin's id with the capabilities granted. The broker is given them at
start and writes them back through the node each time one is granted or
taken back. A capability the plugin no longer declares is not granted,
so one a newer version of its manifest adds is asked for again; the
grants of a plugin no longer installed are dropped when the grants are
next written. Settings > Plugins lists each plugin's capabilities on its
page with a switch each (`plugin.capabilities`, given `plugin` for one
plugin's, and `plugin.grant`); taking one back stops the plugin.

A plugin's process still runs with the user's rights: it could read or
write other files, or run programs it was not granted. Holding the process
itself to its capabilities (namespaces, portals, seccomp) is the next
step; until then the ambient capabilities are a disclosure the user must
accept, not a guarantee.

Examples live in `plugins/examples/`: `exif-exiftool` (Python, standard
library alone, wraps `exiftool` for `metadata.read`) and `gphoto2-camera`
(Rust, a workspace member, wraps `gphoto2` for `device`: list, info,
capture, download with progress; its tests run against a fake `gphoto2`
put first on the plugin's `PATH`, no camera needed).

## Importers

An importer lists what a source holds, a folder or a file such as
another application's catalogue, with what it knows of each photo. Helios
imports the files itself, through its library, so a plugin never writes
the library. Each importer is an entry under **File > Import from →** on
the desktop (the submenu shows only when one is installed); choosing it
asks for the source with egui-pop's path field, and where the photos go
as File > Import… does (see docs/library.md).

**Manifest.** The plugin serves `importer` (interface version 1, or 2:
see below),
declares `source.read`, and one `[[importers]]` table per entry:

```toml
services = ["importer"]
activation = ["onImporter:ratings-folder"]   # or onService:importer

[compat]
helios = ">=0.58.0, <0.59.0"
interfaces = { protocol = 1, importer = 1 }

[[importers]]
id = "ratings-folder"            # unique in the plugin
label = "Folder with ratings.json"
source = "folder"                # what the user picks: "folder" or "file"
holds = ["ratings.json"]         # a folder: names it must hold
# patterns = ["*.lrcat"]         # a file: the names it accepts (`*` globs)
# anywhere = true                # a catalogue: images may lie outside the source

[[capabilities]]
name = "source.read"
reason = "Reads the JPEGs of the folder picked and its ratings.json"
```

The manifest is refused when importers come without the service or the
capability, two share an id, an id or a label is empty, `patterns` are
given for a folder or `holds` for a file, or `onImporter:<id>` names no
importer. The label is translated in the plugin's catalogues under
`<plugin id>-importer-<importer id>` (both written with every character
other than an ASCII letter or digit as `-`):

```text
org-example-ratings-folder-importer-ratings-folder = Dossier avec ratings.json
```

**Before the plugin starts**, the broker checks the source: it exists, is
a folder holding each name of `holds`, or a file whose name matches one
of `patterns`. A source that is not one the importer reads is refused
without starting anything.

**`importer.scan`** (Helios to the plugin), with the scan timeout
(10 minutes by default, not the 30 s of other calls):

```json
{"jsonrpc": "2.0", "id": 7, "method": "importer.scan", "params": {
  "importer": "ratings-folder",
  "source": "/photos/trip",
  "kind": "folder",
  "progress": "org.example.ratings-folder#scan-3"
}}
```

`source` is absolute, symbolic links resolved. The answer:

```json
{"jsonrpc": "2.0", "id": 7, "result": {
  "images": [
    {"path": "a.jpg", "rating": 5, "labels": ["red"], "tags": ["trip"], "title": "Low tide"},
    {"path": "/photos/trip/b.jpg", "rating": 2, "rejected": true},
    {"path": "c.jpg"}
  ],
  "warnings": ["ratings.json names gone.jpg, which the folder does not hold"]
}}
```

| Key | Type | Applied as |
|---|---|---|
| `path` | text, required | absolute, or relative to the source folder (to the folder of a source file) |
| `rating` | 0 to 5 | set where the photo has none |
| `rejected` | true or false | set where the photo has none (stars kept beside it) |
| `labels` | `red`, `yellow`, `green`, `blue`, `purple` | each added |
| `tags` | non-empty texts | each added |
| `title`, `description` | text | set where the photo has none |
| `gps` | `{lat, lon, alt}`: decimal degrees, north and east positive; metres, optional | set where the photo has no position, only in range (latitude -90 to 90, longitude -180 to 180) |

The answer may also carry `synonyms`, the other names of the keywords
its images carry, each keyword path to a list of texts:
`"synonyms": {"Animals|Dog": ["hound"]}`. Helios keeps those of a
keyword an image it imports carries, adds them to the synonyms the
keyword has (nothing removed, one of each whatever its case, so an
import made again adds none), and drops with a warning a value that is
not a text; a synonym holding `|`, or equal to the keyword's own name,
is left out and said in the import's log. They are part of the import's
step: its undo takes them back.

Other keys are ignored, so a later version can add some. Helios checks
every image before importing anything:

- **refused** (left out, listed with why): no path, a path that does not
  exist, is not a plain file or not an image Helios reads, a path listed
  twice, a path outside the source (a symbolic link is followed first),
  unless the importer declares `anywhere`, as a catalogue naming photos
  where they are must;
- **dropped** (the image kept, a warning said): a value that does not fit
  its field, such as a rating of 7 or an unknown label.

Then Helios imports the files that passed as any import does (referenced
or copied, duplicates by content, each photo's darktable sidecars as
versions) and applies the values under the importer's name
(`importer:<plugin>/<importer>` in the audit trail), before the
sidecars: the plugin's values are its application's truth, a sidecar may
lag behind. Nothing the library holds is overwritten. A duplicate left
out gets no values.

**Progress.** The plugin may send
`{"method": "$/progress", "params": {"token": "<progress>", "done": 1, "total": 3, "message": "a.jpg"}}`;
the scan is a job of its own (kind `importer.scan`) in the jobs centre,
its progress the plugin's. The import that follows is the library's
`import` job.

**Errors.** A JSON-RPC error answers the scan:

| Code | Meaning |
|---|---|
| -32001 | not a source this importer reads; the message is shown to the user |
| -32602 | invalid parameters |
| -32800 | the request was cancelled |
| any other | the scan failed; the message is shown |

A scan that fails imports nothing; the error goes to the Log panel and a
toast.

**Cancellation.** Cancelling the scan's job sends the plugin
`{"method": "$/cancelRequest", "params": {"id": 7}}` and stops waiting at
once: the import ends cancelled before its first file. The plugin should
stop and may answer -32800; any later answer to that id is ignored, and
the plugin stays running for the next call. Cancelling the import job
afterwards stops it between two files, as for any import.

### Importer interface version 2

A plugin declares `importer = 2` in `compat.interfaces`; Helios accepts
1 and 2, and a version 1 importer runs as above, unchanged. Version 2
adds two things.

**Paged answers.** Helios adds `"pageSize": 500` to `importer.scan`'s
params. The plugin sends its images in pages, notifications carrying the
scan's progress token, in order, before its answer:

```json
{"jsonrpc": "2.0", "method": "importer/page", "params": {
  "token": "<progress>", "images": [ … up to pageSize images … ],
  "done": 500, "total": 100000
}}
```

then answers with the count of pages sent (and `total` when known):
`{"pages": 200, "total": 100000, "warnings": [ … ]}`. An answer may also
carry a last `images` list, and `synonyms` (as in version 1). Helios checks that every page announced
came, checks each image as in version 1 (a path listed twice is refused
across pages too), and shows each page's `done`/`total` as the scan's
progress. The plugin looks for `$/cancelRequest` before each page, so a
cancel stops it between pages. A plugin may still answer without pages
(an `images` list, no `pages`), as in version 1.

**Edits as history.** An image may carry `edits`, one per darktable
duplicate (`version`, 0 for the original), each with `from` (`library`
or `xmp`), `why` it was chosen (said in the import's log), and either:

- `xmp`: the absolute path of the duplicate's sidecar, read as Helios
  reads any darktable sidecar; or
- `history`: the edit itself, in the shape of
  `helios_xmp::Sidecar::from_history`:

```json
"history": {
  "end": 7,
  "iop_order_version": 5, "iop_order_list": "rawprepare,0,…",
  "items": [{"num": 0, "operation": "exposure", "modversion": 6,
             "enabled": true, "params": "<hex>", "multi_name": "",
             "multi_priority": 0, "blendop_version": 14,
             "blendop_params": "<hex>"}],
  "masks": [{"num": 4, "id": 1, "type": 1, "name": "circle 1",
             "version": 6, "count": 1, "points": "<hex>"}]
}
```

`params`, `blendop_params` and `points` are darktable's bytes in a
sidecar's own encodings (hex, or `gz` + base64 of zlib data), decoded by
the same function, so a history and the `.xmp` spelling the same edit
map onto the same Helios chain, report included. An image with `edits`
gets those as its versions (`import:xmp`, with darktable's duplicate
number), in place of the sidecars found beside it; one without keeps
Helios's own sidecar lookup. An edit with neither a `version` nor a
`history` or absolute `xmp` is dropped with a warning.

**Report.** The scan's line goes to the Log panel: how many photos were
found and left out, each one left out with why, and the plugin's
warnings; then the import's end as usual, with how many photos took
values from the importer.

**What a plugin cannot do through it.** It never writes the library or
the photos; it is handed one path, and what it names is checked. As
other plugins it still runs with the user's rights (see "What is
enforced" above). Not in version 1: views (another application's
folders or film rolls), stacks, edits other than sidecars, and paging
for very large catalogues; see docs/darktable-library-import.md for
what darktable's catalogue would need.

**Shipped importers.** Official importers live in the repository under
`plugins/importers/` and are Rust programs, workspace members built
beside Helios's own executable (one binary per system, nothing else to
install; decided 2026-11-07). Their manifests and catalogues are
compiled into Helios (`helios_plugin::bundled`); the desktop writes them
out once, with a copy of each program found beside it, into Helios's
cache folder (`~/.cache/helios/plugins/<version>-<digest>/`), read as
built-in after `<exe>/../share/helios/plugins` (a copy installed there
wins). A program built for Windows may carry `.exe` where the manifest's
command does not. A test checks that every manifest and catalogue of
their folders is bundled. `cargo xtask release` moves their
`compat.helios` range with each release. The first is
`darktable-library` (see docs/darktable-library-import.md); the second,
`lightroom-catalog`, reads a Lightroom Classic `.lrcat` (stars, rejects,
labels, keywords, collections as tags; the schema it assumes is listed in
its crate documentation). The first source, under `plugins/sources/`,
is `google-photos`: the `import.source` service over Google's Photos
Picker API, with its connection steps declared in `[[connect]]` (an
`oauth` step, then a `test`); see docs/google-photos.md. Beside them, a
source plugin lists how the import window browses its sources,
`browsers = ["picker"]` (any of `tree`, `folder`, `collections`,
`timeline`, `picker`, in the order offered; `picker` when absent): see
docs/design/import-connectors.md, section 3.9.

The test plugin `crates/helios-plugin/tests/fixtures/ratings-folder`
(Python, standard library alone) reads a folder of JPEGs and the
ratings, labels, tags and titles of its `ratings.json`; the broker's
tests and the desktop's import tests run it.
