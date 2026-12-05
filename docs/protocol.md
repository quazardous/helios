# The node protocol

A Helios node (`helios-node`) serves three endpoints: **inspect**
(`--socket`, read-only, every build), **control** (`--control`, debug
builds with `HELIOS_DEBUG_CONTROL` set) and **batch** (`--batch-control`,
every build, the verbs a batch needs). Each is a Unix socket, or loopback
TCP behind a session token (`{"auth": "<token>"}` as the first line).
An endpoint serves at most 64 connections at once: one more gets
`{"ok": false, "error": "too many connections: …"}` and is closed.

All three speak **JSON-RPC 2.0**, one JSON object per line in each
direction. Why JSON-RPC, and what other projects do, is in
[design/node-protocol-research.md](design/node-protocol-research.md).

## Calls

```json
{"jsonrpc": "2.0", "id": 1, "method": "workflow.runs", "params": {}}
{"jsonrpc": "2.0", "id": 1, "result": {"seq": 12, "runs": [], "now": 1763000000000, "command": "workflow.runs", "origin": "control"}}
```

- **Method**: on the control and batch endpoints, a command's id, as
  `commands.list` lists it (`export`, `workflow.submit`,
  `library.import`); on the inspect endpoint, the inspection requests
  (`state`, `describe`, `events`, `wait_event`, `wait_idle`). Each
  command is declared by the crate that owns its concept, with the
  `helios-command` contract (the workflow's in `helios-node`, the
  decisions' in `helios-decision`, the caches' in `helios-cache`), and
  the node gathers the sets.
- **Params**: an object, by name, as the command's schema in
  `commands.list` describes it; checked against it before the command
  runs. `_meta.origin` names who runs a command (`user`, `cli`,
  `control`, `midi`, `agent:NAME`, `script:NAME`, `remote:NAME`;
  `control` when not given): a change to the edit is saved under it.
  `user`, the person at the desktop, is the desktop's own in-process
  calls alone: a call over a connection naming it is refused (-32004).
  `_meta.request_id` is the call's key: sent again with it, the call is
  applied once ([Request ids](#request-ids)).
- **Id**: a number or a string. Each call runs on a thread of its own, so
  one connection carries several calls at once; answers come in the order
  the calls end, matched by id. A call without an id is a notification:
  it runs, and nothing is answered.
- Batches (an array of calls) are not served yet: send one call per line,
  or several commands as one `command.batch` ([Command batches](#command-batches)).

## Protocol methods

| Method | Endpoint | What it does |
|---|---|---|
| `node.hello` | all | `protocol` (semver), `oldest` (the oldest version still served), `instance` (the node's, the same on its three endpoints; a restarted node has another), `endpoint` (`inspect`, `debug`, `batch`), `permissions` (`inspect`; `batch`; `batch` and `debug`), `server` (name and version) |
| `commands.list` | all | the capability list: on control and batch, every command with its schema, needs, `scope` (`node`), and whether it runs here, with `disabledReason` when it does not (`filter`, `enabled_only`); on inspect, its methods |
| `command.run` | control, batch, a vault's | `{id, params, origin}` (and on a desktop's, `window`, `scope`): runs a listed command by its id, its params checked against its schema, a greyed one refused with its reason; the same as calling the id as a method |
| `command.batch` | control, batch, a vault's | `{steps, stop_on_error, window, scope, origin}`: runs several commands in one call, each step as `command.run` runs it, and answers each step's result in order ([Command batches](#command-batches)) |
| `events.subscribe` | inspect | `{prefix, since}`: answers `{subscription, last_seq, gap, instance}`, then sends the events whose kind starts with `prefix` as notifications on the same connection |
| `events.unsubscribe` | inspect | `{subscription}`: stops it |
| `$/cancel` | all | `{id}`: stops a call still running |

Changes to the protocol are additive within a major version: a new
method, a new optional field. A client reads `node.hello` to know what it
talks to.

## Init steps

The setup steps modules declare (the library folder first, see
[module-contract.md](module-contract.md#init-steps-what-a-module-asks-first))
are read on a vault's endpoint:

- `init.steps`: every step in order, each with its `id`, `owner`,
  `title`, `why`, the settings it `fills`, its `command` when one fills
  it, `required`, its `done` test (`{"set": [settings]}`) and the steps it
  comes `after`; `requires` lists, by module, the steps it needs.
- `init.status` (`module`, optional): each step with `done`, and
  `missing`, by module, the required steps (with their dependencies) not
  done yet. An unknown `module` is refused.

- `init.set` (`values`: setting to value): fills steps by setting the
  settings they fill, each checked as its keeper does
  (`{"values": {"library.folder": "/home/me/Pictures/Helios"}}`: a full
  path, made if missing, written in, with room left); answers the steps
  with `done`. A setting no step fills, or a value refused, is an error.

An agent fills a step with `init.set`, or by running its command
(`init.libraryFolder` with a `path`, on a desktop), then reads
`init.status` again.

## Events

After `events.subscribe` answers, the node sends, on the same connection
and between the answers to other calls:

```json
{"jsonrpc": "2.0", "method": "events.event", "params": {"subscription": "…", "event": {"seq": 13, "kind": "job.ended", "payload": {}}}}
{"jsonrpc": "2.0", "method": "events.heartbeat", "params": {"subscription": "…", "last_seq": 13}}
```

The journaled events after `since` come first, then the new ones as they
are published. `gap` true says the journal no longer holds every event
after `since`: read the state again. A heartbeat comes after a second
without an event, so a client sees a dead link.

## Cancellation

`$/cancel {"id": N}` asks call `N` to stop. `wait_event` and `wait_idle`
stop at once and answer error `-32800`. A call that runs to its end
(every command so far) is answered `-32006` (not cancellable); a call no
longer running is answered `{"cancelled": false}`. Sent without an id,
`$/cancel` is a notification and answers nothing.

## Errors

```json
{"jsonrpc": "2.0", "id": 4, "error": {"code": -32001, "message": "only the debug control endpoint runs it (helios-node --control, debug builds)", "data": {"message": {"key": "node-command-debug-only", "english": "…"}}}}
```

`message` is English; `data.message`, when there, is the keyed message
(`{key, args, english}`) for a client to show translated. `data` also
carries what the older form's answer carried beside its error (the last
events seen on a wait's timeout, the entities known on a miss).

| Code | Meaning |
|---|---|
| -32700 | the line is not JSON |
| -32600 | not a valid request (wrong `jsonrpc`, a batch, an id still running, a request id given to another call) |
| -32601 | no such method or command |
| -32602 | params do not match the schema |
| -32603 | internal error |
| -32000 | the command ran and refused or failed |
| -32001 | the command is not served on this endpoint |
| -32002 | the command needs a vault, and the node keeps none |
| -32003 | the command needs a desktop window |
| -32004 | the origin is not one |
| -32005 | a wait ran out of time |
| -32006 | the call cannot be cancelled |
| -32007 | no such cursor: closed, or its lease ran out |
| -32008 | outcome unknown (set by the client, never sent by a node) |
| -32800 | the call was cancelled |

**Outcome unknown, never resend.** When the connection closes after a call
was sent and before its answer came, the client answers the call -32008
itself: the node may have run it. A client reads the state (the image's
parameters, the command's own list or state) before sending it again, and
never resends a change blindly. A call made on a connection already
closed was not sent (-32603). A call sent with a request id may instead be
sent again with the same one.

## Request ids

A client may give a call that changes something a key of its own,
`_meta.request_id` (a string of 1 to 128 bytes, unique to that call):

```json
{"jsonrpc": "2.0", "id": 7, "method": "command.run", "params": {"id": "theme.select", "params": {"name": "helios-light"}, "_meta": {"origin": "cli", "request_id": "3f9c0d2e8a41b7c6d5e4f3a2b1c0d9e8"}}}
```

Each endpoint remembers the keys of the calls it answered, with their
answers. When a key comes again, on any connection, for the same call (its
method and params, `_meta` aside), the node does not run it again: it
answers the remembered result, with `"already_applied": true` added (a
result that is not an object is held in `result`). So after an outcome
unknown (-32008), the client sends the call again with the same key and
reads from the answer whether it had already run.

- A key given again with another call is refused (-32600): a key names
  one call.
- A call that failed (an error answer) is not remembered: it changed
  nothing, and sent again it runs again.
- A key that comes again while its call still runs waits for that call
  and answers its result.
- The store is bounded and time-limited: an endpoint keeps at most 1,000
  keys, the oldest answered forgotten first, each for 10 minutes. A key
  sent again after that runs the call again: resend soon, or read the
  state.
- The older form takes the key too, as `"_meta": {"request_id": …}` on
  the line; an answer `"ok": true` is remembered, and given again with
  `"already_applied": true`.
- An in-process client (`Client::in_process`) calls the service directly:
  there is no connection to lose, and keys are not looked at.
- A step of a command batch takes its own key (its `request_id`), looked
  at as its `command.run`'s would be ([Command batches](#command-batches)).

`helios-mcp` sends a key with every tool that changes something (the
control tools that write, `helios_command_run`, `helios_command_batch`), a new one unless the
agent gives `request_id`, and names it after an outcome unknown. The `helios` CLI does
the same with `--request-id` ([cli.md](cli.md)).

## Command batches

`command.batch` runs several commands in one call: each step is
`{id, params, window, scope, request_id}` (only `id` required), run in
order as `command.run` would run it, by the batch's origin (`origin`,
else `_meta.origin`). A step without its own `window` or `scope` takes
the batch's.

```json
{"jsonrpc": "2.0", "id": 9, "method": "command.batch", "params": {"steps": [{"id": "theme.select", "params": {"name": "helios-light"}}, {"id": "library.stacks.dissolve", "params": {}}, {"id": "library.stacks.list"}], "_meta": {"origin": "cli"}}}
{"jsonrpc": "2.0", "id": 9, "result": {"steps": [{"id": "theme.select", "ok": true, "answer": {…}}, {"id": "library.stacks.dissolve", "ok": false, "error": {"code": -32602, "message": "…"}}, {"id": "library.stacks.list", "skipped": true}], "ran": 1, "failed": 1, "skipped": 1, "cancelled": false, "atomic": false}}
```

- **One result per step, in the order sent:** `ok: true` with its
  `answer`, `ok: false` with its `error` (as a call's), or
  `skipped: true`.
- **`stop_on_error`** (true when not given): the first failed step stops
  the batch, the steps after it are skipped. False, every step runs
  whatever the others did.
- **Not atomic** (`"atomic": false`): the steps that ran before a failed
  one stay applied. Read the answer to know which.
- **At most 256 steps;** more, an empty list or a step without `id` is
  refused (-32602) before any step runs.
- **Cancelled** (`$/cancel`): the running step ends, the rest are
  skipped, and `cancelled` is true.
- **Keys:** a step's `request_id` is its run's key, so a step sent again
  in a later batch with the same key is applied once and its result says
  `already_applied`. The batch may carry a key of its own
  (`_meta.request_id`): sent again, the batch's whole answer comes back.
  After an outcome unknown (-32008) on a batch, send it again with the
  same key, or read the state; never resend it blindly.
- The batch's answer is a success even when a step failed; a failed step
  is in its result, not in the call's error.
- **One undo step on a desktop:** what the window commands of a batch
  change in the library is one step of its history, "Agent: 3
  commands", by the batch's origin. One undo takes it all back; a batch
  stopped by a failed step leaves one step for what ran, and one that
  changed nothing undoable leaves none.

## Cursors

The library's photos are read through cursors on the vault's endpoint
(`VaultService`: the desktop's node, in-process clients), so a client
never pulls a whole collection.

| Method | Params | Answers |
|---|---|---|
| `cursor.open` | `query`, `lease` (seconds, 60 by default, at most 3600) | `cursor`, `count`, `version`, `lease` |
| `cursor.window` | `cursor`, `offset`, `len` (at most 10,000), `fields`, `locations` | `rows` (`id`, `fields`, and `locations` when asked), `count`, `version`, `current`, `stale` |
| `cursor.rank` | `cursor`, `image` | `rank` (null when not in it) |
| `cursor.refresh` | `cursor` | `changed`, `count`, `version`, `inserted`, `removed`, `replaced` |
| `cursor.close` | `cursor` | `closed` |

- **A snapshot.** `cursor.open` runs its query once and keeps the
  ordered ids on the node. Windows page that snapshot: a write made
  during the paging never shifts the pages, and each photo is read once.
  The fields of a window are read when it is read.
- **Stale, not wrong.** A window says the version its snapshot was taken
  at and the catalog's (`current`); `stale` when they differ. The client
  then calls `cursor.refresh` (the photos inserted and removed, and those
  whose copies moved) or reopens the cursor.
- **A lease.** A cursor not read for its lease is closed by the node;
  reading it then answers -32007, and the client reopens it from its
  query. `cursor.window` is cancellable (`$/cancel`): it stops between
  chunks of rows and the cursor stays open.
- **The query**, every term optional (none: the whole Library by id):
  `min_rating`, `label`, `labels`, `flags` (`pick`, `reject`, `none`),
  `tags`, `keywords` (keyword branches, each held when a photo carries
  the path or one below it: `Animals` takes `Animals|Dog`),
  `captured_from`, `captured_before`, `words`, `cameras`,
  `lenses`, `file_types`, `folder`, `album`, `presence` (`present`,
  `offline`, `missing`), `cull`, and `order` (`{"by": "captured",
  "descending": true}`; `by` one of `captured`, `imported`, `name`,
  `rating`, `edited`, `size`, `focus`, `id`), `rules` (a smart album's
  rule tree) with `now` (the clock its relative dates resolve against),
  and `backup` (`{"rule": …, "states": ["met", "short", "unverified",
  "none"]}`, the rule as `library.facets` takes it).
- **Locations.** A window asked with `"locations": true` gives each row
  where its copies are: `path`, `size`, `modified`, `last_verified`,
  `volume`, `rel_path`, `presence` (`present`, `offline`, `missing`), as
  the scans stored them; no file is read.

`library.facets` (`query`, `rule`) counts the photos of a query by facet
(`facets`: each facet, each value, how many photos); `rule` is the backup
rule the `backup` facet counts against (`{"volumes": [{"id", "drive",
"off_site"}], "copies", "off_site_required"}`), none: no `backup` facet.
`library.aggregate` (`query`, a search text, or `images`; `measure`, a
stored numeric field such as `focus`; `op`: `count`, `min`, `max`,
`mean`, `rank`, `best`; `by`: `all`, `stack`, `burst`) answers one value
per group of a set of photos, read-only and from stored fields only:
`groups` with each `key`, `members` (capture order), `measured`,
`missing` (members without the measure, skipped), `value` and `holders`
(every photo at the `min` or `max`, the ranked photos, or the one on top
for `best`, with `why`). An empty set has no value.
`library.changed.list` lists the photos another application changed
(`images`: `image`, `at`), until acknowledged.

`library.fields.set` (`changes`: `{image, field, value, op}`) writes
photos' fields, audited under the call's origin and announced as
`helios.vault.field_changed`. `op` is `set` when not given (a null value
clears the field), `set_if_absent` (only an empty field), `add` or
`remove` (the name `value` put in or taken out of a set field, such as
the colour labels, the others kept). `library.fields.get` (`images`,
`fields`, `locations`) reads those fields as stored: `rows` (`id`,
`fields`, and `locations` when asked), in the order asked.

`library.images.remove` (`images`) takes photos out of the Library
(Lightroom's "Remove from Catalog"): their Library flag only, set by
the call's origin; their files, fields, versions and sightings stay,
and an import finds them again by their hash. It answers `removed` (how
many were in it) and `changes`, the step as the vault records it, which
its revert puts back: the desktop's Ctrl+Z. Announced as
`helios.vault.library_changed`, as an undo or a redo of a library step is.

`library.images.rotate` (`images`, `turn`: `left`, `right` or `reset`)
turns photos a quarter counter-clockwise or clockwise, or back to their
file's EXIF orientation (Lightroom's "Rotate Left" and "Rotate Right",
darktable's "reset rotation"): their `rotation` field (quarter turns
clockwise, on top of the file's orientation), set by the call's origin
with its audit row; no file is touched and no pixel decoded. A photo
named twice turns once, and a reset leaves an unturned photo out. It
answers `rotated` and `changes`, the step its revert undoes (the
desktop's Ctrl+Z), and announces each turn as `helios.vault.field_changed`.

`library.images.duplicate` (`images`, `from`: `current`, the default,
or `original`) makes a new version of each photo, a new head beside the
others (Lightroom's "Create Virtual Copy", darktable's "duplicate" and
"duplicate virgin"): a copy of its newest head's edit, continuing the
same versions (it shares their history), or a first edit with no
modules. The copy's edit carries a number under `duplicate`, so two
copies of one edit stay two versions; it is labelled `Duplicate`, made
by the call's origin, and, being the newest head, is the one an edit
opens next. A photo named twice is copied once. It answers `duplicated`,
the new version of each photo (`versions`) and each photo's head count
(`heads`), and announces each copy as `helios.vault.version_added`.
`library.versions.heads` (no params, read-only)
answers the head count of every photo with more than one, for the
grid's versions badge:

```json
{"id": 7, "method": "library.images.duplicate",
 "params": {"images": ["4f1c…"], "from": "current"}}
{"id": 7, "result": {"duplicated": 1, "versions": {"4f1c…": "9a02…"},
 "heads": {"4f1c…": 2}}}
{"id": 8, "method": "library.versions.heads", "params": {}}
{"id": 8, "result": {"heads": {"4f1c…": 2}}}
```

`library.versions.list` (`image`, read-only) answers a photo's heads,
oldest first: each `version`, its `number` (from 1), `label`, `at` and
whether it is `current`, the head an edit opens (the versions strip).
The current version is the head the user picked, else the newest.
`library.versions.switch` (`image`, `version`, one of its heads) picks
it, in the photo's `current_version` field with an audit row; once an
edit continues it, the newest head (that continuation) is current
again. `library.versions.remove` (`image`, `version`) removes a copy:
that head and the versions only it leads to, the history it shares
with the other heads kept; a photo's last head is refused. Both answer
`changes`, the step the vault's revert undoes (the desktop records it
in the library history, so Ctrl+Z brings a removed copy back), and
`remove` also the count of versions `removed` and of `heads` left:

```json
{"id": 9, "method": "library.versions.list", "params": {"image": "4f1c…"}}
{"id": 9, "result": {"image": "4f1c…", "heads": [
 {"version": "77b0…", "number": 1, "label": null, "at": 1700000000, "current": false},
 {"version": "9a02…", "number": 2, "label": "Duplicate", "at": 1700000100, "current": true}]}}
{"id": 10, "method": "library.versions.switch",
 "params": {"image": "4f1c…", "version": "77b0…"}}
{"id": 10, "result": {"image": "4f1c…", "current": "77b0…", "changes": {…}}}
{"id": 11, "method": "library.versions.remove",
 "params": {"image": "4f1c…", "version": "9a02…"}}
{"id": 11, "result": {"image": "4f1c…", "removed": 1, "heads": 1, "changes": {…}}}
```

Manual stacks (Lightroom's "Group into Stack" and "Unstack"):
`library.stacks.group` (`images`, `top`) groups photos into one stack,
collapsed; the stacks any of them is in already are merged into it, so
grouping one member of a stack with another photo adds that photo. The
photo on top is `top`, else the first merged stack's top, else the
first photo. `library.stacks.ungroup` (`images`) dissolves the stacks
any of them is in; the photos stay. Both, and `library.stacks.top`,
answer `changes`, the step the vault's revert undoes (the desktop's
Ctrl+Z); each change is announced as `helios.vault.stack_changed`:

```json
{"id": 12, "method": "library.stacks.group",
 "params": {"images": ["4f1c…", "77b0…"], "top": "77b0…"}}
{"id": 12, "result": {"stack": {"id": "c3d9…", "members": ["4f1c…", "77b0…"],
 "top": "77b0…", "expanded": false, "who": "user", "at": 1700000200},
 "merged": 0, "changes": {…}}}
{"id": 13, "method": "library.stacks.ungroup", "params": {"images": ["4f1c…"]}}
{"id": 13, "result": {"ungrouped": 1, "stacks": ["c3d9…"], "changes": {…}}}
```

Keywords are photos' `tags` written as paths, levels joined with `|`
(`Animals|Dog`, as darktable writes them). A branch is a path and every
keyword below it. `library.keywords.rename` (`from`, `to`) renames a
branch on every photo of the Library that carries a keyword of it, the
keywords below it along (`Animals|Dog` becomes `Fauna|Dog`); a `to`
that photos carry already is refused (a merge). `library.keywords.merge`
(`from`, `into`) moves a branch into one photos carry, what both had
becoming one keyword. A branch never goes inside itself. Both carry
every reference to the branch in the same step: its synonyms, the smart
albums' `tag` and `keyword` conditions, the metadata templates'
keywords and the pinned and recent filters name the new path after it,
and so do the saved import sources' Apply keywords (the person's
document `user/import-sources`, rewritten on the node and announced as
`helios.settings.layerChanged`; `sources` says how many changed, and the
step's `changes` holds the document, so the revert sets it back too).
Both set each
photo's `tags` by the call's origin with its audit row, answer how many
`photos` changed and `changes`, the step the vault's revert undoes (the
desktop's Ctrl+Z), and announce each photo as `helios.vault.field_changed`:

```json
{"id": 14, "method": "library.keywords.rename",
 "params": {"from": "Animals", "to": "Fauna"}}
{"id": 14, "result": {"photos": 12, "sources": 1, "changes": {…}}}
{"id": 15, "method": "library.keywords.merge",
 "params": {"from": "Fauna|Dog", "into": "Pets|Dog"}}
{"id": 15, "result": {"photos": 3, "changes": {…}}}
```

A keyword's synonyms are its other names, kept as library documents
beside the photos' tags (namespace `library/keywords/synonyms`, one per
keyword path), never on the photos. A query's `tag:`, `keyword:` and
plain words also take the keywords they are a synonym of (whatever the
case; a word, any synonym holding it), in every store, for the search,
the smart albums and the facets alike. `library.keywords.synonyms.set`
(`keyword`, `synonyms`: a list, empty for none) answers them as kept
(trimmed, one of each) and `changes`, the step the vault's revert undoes;
a synonym holding `|`, or the keyword's own name, is refused.
`library.keywords.synonyms.get` answers every keyword's. A rename or a
merge carries a branch's synonyms along, in the same step:

```json
{"id": 16, "method": "library.keywords.synonyms.set",
 "params": {"keyword": "Animals|Dog", "synonyms": ["hound"]}}
{"id": 16, "result": {"synonyms": ["hound"], "changes": {…}}}
{"id": 17, "method": "library.keywords.synonyms.get", "params": {}}
{"id": 17, "result": {"synonyms": {"Animals|Dog": ["hound"]}}}
```

A group edit of metadata (`docs/design/library.md`, L13):
`library.meta.set` sets fields on every photo of `images` in one step.
`fields` holds a value per field set on all of them: `title`,
`description`, `creator`, `copyright` (text; `null` or `""` clears),
`rating` (0 to 5), `labels` (the whole set) and `flag` (`pick`,
`reject` or `none`). A field not named keeps each photo's own value.
`keywords` (`add`, `remove`: paths) adds a keyword to every photo or
takes it off, with those below it; `labels` (`add`, `remove`) does the
same for colour labels, one by one, each photo's others kept. Read-only
fields (the capture's) are refused. It answers how many photos
`changed` and `changes`, the step the vault's revert undoes, and
announces each field as `helios.vault.field_changed`. In a `command.batch`
the desktop records the batch's steps as one:

```json
{"id": 16, "method": "library.meta.set",
 "params": {"images": ["4f1c…", "77b0…", "a2e9…"],
            "fields": {"creator": "Ann Lee", "copyright": "© 2026 Ann Lee", "rating": 4},
            "keywords": {"add": ["Wedding|2026"], "remove": ["Draft"]},
            "labels": {"add": ["green"]}}}
{"id": 16, "result": {"changed": 3, "changes": {…}}}
```

Metadata templates are a library document (`library.documents.get` and
`.set`, `ns` `meta`, `key` `templates`):
`{"templates": [{"name", "fields", "keywords"}]}`; applying one is a
`library.meta.set` with its `fields` and its `keywords` as `add`.

RAW+JPEG pairs ([design/raw-jpeg-pairs.md](design/raw-jpeg-pairs.md)): a
raw and the camera's JPEG or HEIF of one shot are one photo with two
files. `library.pairs.pair` (`images`, `exact`) finds the pairs among the
photos given (the whole Library when `images` is absent: the health
check's offer), by name in one folder, else by capture time and camera;
with `exact`, or when two photos are given and no pair is found, the two
are paired as they are (a raw and a JPEG or HEIF). Each pair becomes the
raw's photo, the JPEG its `camera` file, off the Library on its own. The
marks are merged: a single-valued mark (rating, flag, rotation, title,
description) is the raw's when set, else the JPEG's, and two set values
that differ keep the raw's and are listed in `conflicts`; labels and
tags are united; the JPEG's place in albums and stacks goes to the raw;
the JPEG's versions are kept hidden (`hidden_versions`) until Unpair.
`library.pairs.unpair` (`images`: photos or their files) makes each file
a photo of its own again, in the Library with a copy of the photo's
marks, beside it in its albums, its own versions back. Both answer
`changes`, one step the vault's revert undoes; a pair refused (an image
twice, one off the Library, a file paired already) writes nothing:

```json
{"id": 14, "method": "library.pairs.pair", "params": {"images": ["4f1c…", "77b0…"]}}
{"id": 14, "result": {"paired": 1, "conflicts": 1, "pairs": [{"photo": "4f1c…",
 "file": "77b0…", "conflicts": [{"mark": "rating", "kept": 2, "dropped": 4}],
 "hidden_versions": 0}], "changes": {…}}}
{"id": 15, "method": "library.pairs.unpair", "params": {"images": ["4f1c…"]}}
{"id": 15, "result": {"unpaired": 1, "files": [{"photo": "4f1c…", "file": "77b0…",
 "versions": 0}], "changes": {…}}}
```

`library.images.trash` (`images`, `plan`, `quota_gb`) deletes photos
into the Library trash (`helios_library::photo_trash`): they leave the
Library, no file is touched, every copy stays. It answers `trashed`,
`removed`, `changes` and `quota` (`purged`, `bytes`, `job`: what the
trash's quota, `quota_gb` or 20 GB, purged, the oldest first). With
`plan`, it only says `images` and `bytes`.
`library.images.restore` (`images`) puts trashed photos back
(`restored`, `changes`). `library.trash.list` lists the trash, the
oldest first (`photos`: `image`, `at`, `by`, `size`).
`library.trash.empty` purges it all (`purged`, `bytes`, `job`). A purge
deletes this node's files of each photo (to the system trash, else for
good) as a journaled trash job, and records the photo in
`library/purged`, replicated as the shared document kind `purged`: each
node receiving it deletes its own copies.

`library.sidecars.write` (`images`, `job`, `overwrite`) is "Save
Metadata to Files": each photo's rating (-1 when rejected), colour
labels, keywords, title, description, creator, copyright and turn
(`tiff:Orientation`, the file's EXIF orientation composed with the
Library's quarter turns) merged into the XMP sidecar beside each copy,
darktable's name `photo.ext.xmp`, created when there is none
(`helios_xmp::metadata`, `helios_library::sidecars`). Only those
properties change: darktable's history, masks and every other property
stay byte for byte. The job is kept as the library document
`sidecars/<job>` before any file is written, each file with its outcome
(`pending`, `written`, `conflict`, `refused`, `failed`, `missing`, with
the `reason`). Helios keeps the hash of each sidecar it wrote
(`library/sidecar_hashes`): one changed outside Helios since is not
overwritten, it is a `conflict` and its photo is marked changed outside
(`library.changed.list`). Cards and volumes not plugged in are refused.
It answers `job`, `written`, `missing`, and `conflicts`, `refused` and
`failed` (the files, with their `reason`). With `job`, it resumes a job
kept; with `overwrite` too, its conflicts are written anyway.
`library.sidecars.jobs` (`job`) reads the jobs kept, or one.

`library.copies.trash` (`images`, `plan`, `job`, `anyway`) removes
copies of photos that stay in the Library, as a journaled job
(`helios_library::trash`). The job is kept as the library document
`trash/<job>` before any file moves: each file with its outcome
(`pending`, `trashed`, `refused`, `asked`, `failed`, `missing`, with the
`reason`), written as it goes. Files on a memory card or on a volume not
plugged in are refused, with the reason. Any other file is checked
against its photo's copy quorum (`helios_library::quorum`,
docs/design/network-backup.md, section 5): the last verified copy, or a
removal that breaks the rule's minimum, is `refused`; one that relies on
an offline node's copy is `asked`; both are marked `overridable`. The
trashed files' locations are marked missing; a photo leaves the Library
only once no copy of it is left. It answers `job`, `trashed`, `missing`,
`refused`, `asked` and `failed` (the files, with their `reason`),
`held_back`, `anyway` and `removed`. With `plan`, it only says what it
would do: `images`, `files`, `folders`, `refused`, `asked` and
`held_back`. With `job`, it resumes a job kept; with `anyway` too, the
files the quorum held back go as well, each marked `anyway`.
`library.trash.jobs` (`job`) reads the jobs kept, newest first (`jobs`),
or one (`job`).

`library.documents.get` (`ns`, `key`) reads a library document
(`document`, null when there is none), such as the Library's pinned and
recent filters; `library.documents.set` (`ns`, `key`, `document`) keeps
one, a null `document` removing it. `library.folders` (`query`, the
whole Library when none) counts the photos by folder: `folders`, one
entry per volume (`volume`, null for files on no known volume) with its
`folders` (each folder's path and how many photos it holds), counted
from one flat read of the copies rolled up their folders.
`trees.sources` (`kind`: `physical`) and `trees.get` (`kind`,
`source`) read the node's tree service, the trees the explorer shows,
built once for every view and kept in memory: the sources in their
fixed order (`local`, then `node:<vault id>` for each other node whose
places the library holds), each with its `name`, `state` (`pending`,
`fresh`, `refreshing`), `online` and `last_seen`; one source's tree as
`{kind, source, state, online, last_seen, as_of, mark, version, root,
nodes, counts}`, its `nodes` flat and parent-indexed (`parent`,
`level`: `source`, `volume` or `folder`, `key`, `label`, `count`,
`volume`). The service builds them first when a tree is first read
(never at start), then again a moment after the library
changed (its contents, its copies' places, an import) and says each
tree built anew, or whose source went online or offline, as
`helios.trees.changed` (`kind`, `source`, `version`, `state`,
`online`). Read-only, answered from memory.
`library.folders.anomalies` (`disk`, true by default; `limit`, 1000)
reads what is wrong with the folders holding copies directly:
`anomalies`, each with its `kind` (`unbound`: counted under no volume
and under a volume, transient while a scan links copies to their
volume; `two_volumes`; `missing`: gone from this machine's disk, the
topmost folder gone with the photos below it; `empty`: there with
nothing in it), its `path`, `photos` and, for the first two, `volumes`
(`volume`, `photos`); `more` (left out by `limit`) and `disk_checked`.
The disk is looked at only for this machine's folders whose copies are
not all offline, never for another node's places. Read-only.
`library.duplicates` (`scope`: `local`, two copies or more on this
node; `cross`, copies on two nodes or more; `all`, the default; `limit`,
1000 groups) reads the exact duplicates, one photo's copies:
`groups`, each with the photo's `id`, `size`, `local`, `cross`,
`renamed` (its files have different names), `nodes` and `files` in the
order they are read (`node`, null for this one, else the other node's
vault id; `volume`; `path`, on another node the path there; `size`;
`presence`; `master`, the copy a reader opens); sorted by the bytes
their local extra copies take, largest first; `more` (left out by
`limit`); `totals` over all of them: `groups`, `local` (`groups`,
`extra_copies`, `reclaimable_bytes`), `cross` (`groups`,
`extra_copies`, `bytes`: the copies on other nodes, backups) and
`renamed`. `library.offline` (`disk`, true by default; `limit`, 1000
examples per group) reads the photos with no copy this node can read,
each under one reason, the first that holds: `missing` (a copy of this
machine gone from its disk, looked at when `disk`), `volume_unplugged`
(`place`: the volume), `node_offline` (`place`: the node's vault id),
`remote_only` (copies only on other nodes, `place`: the first's node):
`groups` (`reason`, `place`, `photos`, `examples`: `id`, `path`),
`totals` (`photos` and one count per reason) and `disk_checked`.
Both read-only.
`library.backup.coverage` (`limit`, 1000 groups and examples each)
measures the photos' backups against the library's backup strategy,
counting copies as the strategy's levels do (verified copies on
supports of a class that counts, one per physical drive, other nodes'
supports included): `strategy` (null when none is set; else `name`,
`copies`, `off_site_required`, `destinations`, `rules` with their
`minimum` and `target` alternatives, and `counts` per rule: `photos`,
`below_minimum`, `at_minimum`, `at_target`); `totals` (`photos`, and
the three states, null without a strategy); `short`, the photos below
their minimum grouped by where they live (`node`, null for this one,
else the other node's vault id; `volume`; `photos`; `examples`: `id`,
`path`, `rule`, `copies`), most photos first, and `more`; `supports`,
each known volume that is not a card (`volume`, `name`, `node`,
`class`, `off_site`, `destination` of the strategy, `last_seen` in
seconds, `copies` held, `backup_copies`, Helios's own copies (placed
and verified in a storage place, or in the old `Helios Backup/` or
`Helios Archive/` folders), `verified`); `cards` (`volume`,
`name`, `last_seen`, `photos`, `short`, `safe`: every photo on it meets
its minimum; without a strategy no photo does). Read-only.
`library.workshop.sessions.list` lists the workshop sessions' records
(`sessions`: `id`, `record`), and `library.workshop.sessions.set` (`id`,
`record`) keeps one, a null `record` dropping it.

`library.albums.list` reads the albums, smart albums and album sets
(`albums`: `kind`, `id`, `name`, `images`, a smart album's `rules`, the
`set` it is in, and for a smart album or a set the `count` of photos it
selects), the quick collections (`quicks`: `id`, `name`, none for the
first one, `quick`, until it is renamed, `images`), the target's key
(`target`: where B puts photos; the first one when none was set) and
the target's photos (`quick`, image ids).
`library.albums.edit` makes one change, named by `op`: `create` (`id`,
`name`, `images`), `rename` (`id`, `name`), `delete` (`id`, `members`:
a set's albums forgotten too), `createSet` (`id`, `name`, `set`),
`move` (`id`, `set`, null for the top), `add` and `remove` (`id`,
`images`), `createSmart` (`id`, `name`, `rules`), `rules` (`id`,
`rules`), `quickToggle` (`id`, `images`), `quickClear` (`id`),
`quickSave` (`from`, `id`, `name`, `clear`), `quickCreate` (`id`,
`name`, `images`), `quickRename` (`id`, `name`), `quickDelete` (`id`,
never `quick`; the target deleted, the first is the target again),
`quickTarget` (`id`), `quickAdd` and `quickRemove` (`id`, `images`).
On a quick collection, `id` names it, and without it the target (for
`quickSave`, `from` names it and `id` is the new album's). It answers what the step changed, as an undo history
keeps it (`changes`: the `images` with their rows `before` and `after`,
and the `documents` with theirs), the album's `name` (the new one for a
creation, the one it had otherwise), the `count` of photos the step put
in or took out and, for `quickToggle`, whether it put them in
(`added`).

```json
{"jsonrpc": "2.0", "id": 4, "method": "library.albums.edit", "params": {"op": "rename", "id": "trip-2024", "name": "Summer 2024"}}
{"jsonrpc": "2.0", "id": 4, "result": {"name": "Trip 2024", "count": 0, "added": true, "changes": {"images": [], "documents": [{"ns": "library/collections", "key": "trip-2024", "before": {"kind": "album", "name": "Trip 2024", "images": []}, "after": {"kind": "album", "name": "Summer 2024", "images": []}}]}}}
```

`library.changes.apply` walks such `changes` back (`forward` false: an
undo) or again (`forward` true: a redo), all or nothing, and answers
what it did: images `removed`, `restored`, `changed`, and `kept` as they
are (changed since, or gone).

`library.storage.get` reads the library's backup strategy (`strategy`,
null when none is set) and the volumes it knows (`volumes`, by name):
the desktop copies a catalogue snapshot to the strategy's disks plugged
in with them.

The Storage page reads and writes through `storage.*`, each on the
node's vault:

- `storage.volumes` reads the volumes the library knows (`volumes`, by
  name) and how many copies of photos each holds (`photos`, by volume
  id): `{"volumes": [{"id": "uuid:a", "name": "Backup", …}], "photos":
  {"uuid:a": 120}}`.
- `storage.statuses` reads every photo's backup status against the
  library's strategy, by image id: `{"statuses": {"0a…": {"have": 1,
  "want": 1, "off_site_ok": true, "unverified": 0}}}`.
- `storage.levels` reads the strategy's rules (its own, or the default
  rule its `copies` migrate to: minimum and target `(1 + copies) ×
  normal`) and each rule's counts: `{"rules": [{"name": "Default",
  "minimum": [{"normal": 2}, {"protected": 1}], "target": […]}],
  "counts": [{"rule": "Default", "photos": 120, "below_minimum": 4,
  "at_minimum": 16, "at_target": 100}]}`. Empty lists without a
  strategy.
- `storage.volume.save` (`volume`, as read) keeps its name, roles, off
  site and RAID flags and answers the volume kept;
  `{"volume": {"id": "uuid:a", "name": "Backup"}}`.
- `storage.volume.mark` (`volume`, `mount`, `library`) writes the
  identity file on a volume plugged in at `mount` and moves its record to
  the marker's id: `{"volume": {"id": "label:B"}, "mount": "/media/b",
  "library": "/photos"}`.
- `storage.strategy.set` (`strategy`, null removes it) keeps the
  library's backup strategy and answers `{"set": true}`.
- `storage.card.safety` (`root`, `path`, `label`, `files`: `[path, image
  id or null]` for each file read on the card) answers the card with
  `safe_to_format` computed now: `{"root": "/photos", "path":
  "/media/card", "label": "EOS_DIGITAL", "files":
  [["/media/card/DCIM/a.cr3", null]]}`.

The desktop sends the writes from a thread of their own, in the order
made, then reads `library.storage.get`, `storage.volumes` and
`storage.statuses` again; a frame shows what was last read.

`calibrate.offer` (`camera`, and `image` when a photo is open) reads
what a photo's calibration header offers: the camera's `profiles` as
`calibrate.profiles.list` lists them, its default camera look's
`look_default` (`preview`, null without one) and the file the image is
read from (`path`, null when the photo-access layer has none at hand,
with its `reason`: a message, `key` and `english`, such as "On Ann's
card, unplugged"; the offer fetches nothing). The calibration commands
that read a photo (`calibrate.apply`, `calibrate.chart` by `image`,
`look.camera.fit`) ask the layer for its original: one held only by
another node is fetched, two at a time, and one that cannot come refuses
the command with the layer's reason. `calibrate.open`
(`image`, `camera`, `light`: the as-shot light in CIE xy, or null) is
what the desktop calls as a photo opens: a raw never edited gets its
camera's default profile, saved as its first edit by the call's origin.
It answers the `offer` and the `default`: its `outcome`, `applied`
(with the `profile` and its `name`), `refused` (with the `reason` and
its `key`: no as-shot light, the nearest light too far), `edited` (the
photo has an edit already) or `none` (no default for the camera).

`look.camera.default` (`camera`) reads a camera's default camera look,
as the "Camera look" preset puts it on a photo: `look`, the two nodes'
parameters (`cameracolour`, `cameratone`), null when the camera has
none.

```json
{"jsonrpc": "2.0", "id": 6, "method": "look.camera.default", "params": {"camera": "test bayer"}}
{"jsonrpc": "2.0", "id": 6, "result": {"camera": "test bayer", "look": {"cameracolour": {"matrix": [1, 0, 0, 0, 1, 0, 0, 0, 1]}, "cameratone": {"tone": [0, 0, 1, 1]}}}}
```

A calibration command that writes (a profile saved, deleted, imported or
applied, a default set, a camera look fitted or kept) answers what it
changed in the library as `changes`, in the form `library.changes.apply`
takes, so a client's history can undo it. `look.camera.fit` can be
cancelled: it stops before its next photo and writes nothing.

`library.edit.head` (`image`) reads an image's newest edit: `head`, the
whole version (`id`, also as `version`, `image`, `parents`, `edit`,
`origin`, `at`, `label`, `meta`), null for an image never edited.
`library.edit.history` (`image`) reads the undo history of an image's
current head, rebuilt from the step markers of its line of versions:
`undo`, the steps an undo walks back (oldest first), and `redo`, those a
redo makes again (the next first), each with `version`, `edit` (the edit
it reached), `label`, `origin` and `at`. A step starts from the edit of
the one before it (`redo`'s first from `undo`'s last), the first from the
unedited image.
`library.edit.add` writes one step of an edit session a client keeps on
its side (its versions' ids are computed from their content):
`version`, in the form `head` has, `step`, the session's step number,
and `inProgress`, a step saved during a gesture. It refuses a version
whose parents are not written, and announces the step as `helios.edit.saved`.
`library.snapshots.get` (`image`) reads an image's snapshots, oldest
first (`snapshots`: `id`, `name`, `origin`, `at`, the `version` each is
pinned to, null for the image with no edit, and that version's `edit`,
or an `error` when it cannot be read); `library.snapshots.set` (`image`,
`snapshots` in that form, without `edit`) replaces them, an empty list
removing them.

```json
{"jsonrpc": "2.0", "id": 5, "method": "library.edit.add", "params": {"version": {"id": "9f…", "image": "0a…", "parents": ["41…"], "edit": {"modules": []}, "origin": "user", "at": 1700000000, "label": "set exposure"}, "step": 2, "inProgress": false}}
{"jsonrpc": "2.0", "id": 5, "result": {"image": "0a…", "version": "9f…"}}
```

The desktop's library writes its fields, its stacks' expansion, its
filter history, its workshop sessions' records, its albums, its photos
taken out, the steps of the edit shown and its snapshots this
way, on an in-process client of its embedded node: the calls run off
the UI thread, one write after the other in the order made, and their
answers are picked up at the next frames. Its grid reads the same way:
the photos through a cursor kept open for an hour (refreshed when the
catalog moves, read whole again when its sort changes or the cursor is
gone), the search filter's photos through a cursor of their own and its
counts through `library.facets`, each read on a thread of its own and
shown at a coming frame, through a `ReadCache` fed by the bus's events.
The Folders section's counts and the filter history are read through
the node too, and shown at the frame their answer comes.

### Worker reads

The desktop's worker threads read through the node too, never the vault,
each call made on the thread that needs it (an export's render, a
thumbnail of a head version, an import window's scan):

- `library.version.get` (`version`) reads one version, in the form
  `library.edit.head` answers it, null when there is none of that id:
  an export renders each photo's version so.
- `export.plan` (`images`, `settings`: the export's format, folder,
  pattern and clash rule; `node`, the graph node rendered) plans an
  export over the library and answers its `request`: each image's copy
  as the node's photo-access layer would serve it (and the node it is
  fetched from when it is not at hand; an image the layer cannot read
  now is refused in the request with the layer's reason), its head
  version and its output name, decided now. The run asks the layer
  (`photo.get`, `original`) for each item's file; a node without the
  layer refuses the plan.
- `import.known` reads what an import's prefilter compares a card with:
  the library's images as `partials` (`[size, partial hash]`) and their
  present copies as `present` (`[image, path, size, modified]`).
- `import.recorded` (`folder`) reads what the image map saw under a
  folder whose volume is offline: the image files' `sightings`, on the
  known volume last mounted above it, and that `mount` (null when the
  folder is on no known volume).

```json
{"jsonrpc": "2.0", "id": 6, "method": "import.recorded", "params": {"folder": "/media/card/DCIM"}}
{"jsonrpc": "2.0", "id": 6, "result": {"mount": "/media/card", "sightings": [{"volume": "uuid:a", "rel_path": "DCIM/IMG_0001.CR3", "path": "/media/card/DCIM/IMG_0001.CR3", "size": 24000000, "modified": 1700000000, "partial": "5e…", "image": null, "taken": 1699990000, "camera": "Canon EOS R6", "presence": "present", "seen_by": "import"}]}}
```

A thumbnail of a photo's head version reads `library.edit.head` through
the desktop's read cache.

### Workshop runs

A workshop run (experimental) and its review read and write the library
through the node, on the run's thread or the command's, never the
frame's:

| Method | Params | Answers |
|---|---|---|
| `workshop.photo` | `image` | `head` (the photo's newest version, null: never edited), `file` (the original the photo-access layer hands, fetched from the node holding it when needed; null when it cannot come, with the layer's `reason`), `name` (its file name) and `rows` (the photo's rows, as a change holds them) |
| `workshop.version.add` | `version` (id, image, parents, edit, origin, at, label, meta) | `change`: the photo's rows before and after the version, for the run's library step |
| `workshop.book.get` | `workshop` (id@version) | `book`: its decision book, null when none |
| `workshop.book.set` | `workshop`, `book` | `kept` |
| `workshop.record.get` | `run` | `record`: the run's record, which its review reads, null when none |
| `workshop.record.set` | `run`, `record` (null drops it) | `kept` |

A review's revert walks its change forward with `library.changes.apply`
(`forward: true`).

```json
{"jsonrpc": "2.0", "id": 7, "method": "workshop.book.set", "params": {"workshop": "backlit@1", "book": {"answers": {}, "decided": {}, "runs": 2}}}
{"jsonrpc": "2.0", "id": 7, "result": {"kept": true}}
```

The image map's job, the shared thumbnail cache's re-check and the
recorder of what the import window's scans list run on the node's vault,
as the node's jobs: the node stops the map's job and the re-check before
the vault closes, and a quit does not ask about them.

## Promises

A long piece of work answers at once with a **promise**: a handle to its
result to come, not the result. The caller (a window, the CLI, an agent
over MCP) keeps the id, may go away, and reads the result once the
promise is settled. Promises are durable and shared: the vault keeps
them (they survive a restart), and every client of the node sees them.

```json
{"id": "promise-7", "owner": "import-promise-7", "kind": "import", "label": "Import 2,000 photos", "request": {}, "state": "running", "done": 120, "total": 2000, "note": "IMG_0120.CR3", "cancel_asked": false, "attempts": 1, "created": 1763000000, "updated": 1763000042}
```

- **States:** `pending`, then `running` (`done`, `total`, null while not
  known, and a short `note`), then settled once: `done` (`result`, the
  work's own answer), `failed` (`reason`, and `retryable`: running it
  again may work) or `cancelled`. A settled promise never changes again,
  except a failed one retried, which goes back to `pending`.
- **Held:** a running promise whose work waits on something outside it
  carries `paused`: `{"wait": "quota" | "sign_in", "reason": "...",
  "until": 1763000300}` (`until` when the service said when). It stays
  `running`; `paused` goes with its next progress. A quota goes on by
  itself at `until`; a refused sign-in goes on after a sign-in; both go
  on at once on `promises.retry`.
- **Paused by a person:** a running promise whose request says
  `pausable: true` (the image map's standing promise) pauses on
  `promises.pause`: `paused` is `{"wait": "asked", ...}`, kept through its
  progress, until `promises.retry` lets it go on.
- **Its owner** is the job its work reports under (`helios.job.*`, the jobs
  centre); `kind` names the work, so a node knows how to run it again.

| Method | Params | Answers |
|---|---|---|
| `promises.get` | `id` | `promise` |
| `promises.list` | `states`, `owner`, `kind`, `limit` (at most 1,000) | `promises`, newest first, and `total` |
| `promises.wait` | `id`, `timeout_ms` (at most 600,000) | `promise`, `settled`: answers when it settles or at the timeout, whichever comes first |
| `promises.cancel` | `id` | `promise`: its work is asked to stop (its job is cancelled too), and settles it `cancelled`; one with no runner on the node is settled `cancelled` at once |
| `promises.retry` | `id` | `promise`, pending again with one more `attempts`; refused unless it failed `retryable` and this node runs its kind; a held one (`paused`) goes on at once, answered as it is; a paused one resumes |
| `promises.pause` | `id` | `promise`, paused (`wait: "asked"`); refused unless it runs and its work can pause (`pausable`) |

- **One way to wait on anything long.** `promises.wait` answers at the
  timeout with `settled: false`: wait again. It is cancellable
  (`$/cancel`) and stops at once. An agent reaches it through
  `helios_command_run`; the 10-minute cap is the MCP wait cap.
- **Events.** `helios.promise.progress` (created, progressing, retried) and
  `helios.promise.done` (settled, once), each with the promise as its payload,
  on the node's bus.
- **After a stop or a crash.** As the node starts, a promise left
  `pending` or `running` with no runner is taken up again when its kind
  can resume (its work skips what it already did), with one more
  `attempts`; any other is settled `failed` with the reason
  `interrupted`, `retryable` when the node knows its kind. No promise
  stays running with nobody working on it.
- **Every long job is one.** The desktop's jobs and the headless
  `helios-node`'s (`helios.job.*`: an export, a batch, the trash, a backup, a
  catalogue snapshot, a calibration, a workshop run, the capture and cull
  passes, the health check) are mirrored as promises of their node
  (`helios_node_core::job_promises`), owned by the job's id, their
  `request` `{"job": id, "cancellable": bool}`: running with the job's
  `done` of `total` and its item as `note`, settled `done` with
  `{job, done, total, failed: [{path, error}], skipped}`, the photos the
  job named as it started (`images`, image ids, at most 500: a batch's,
  the trash's; what "Show in Library" shows, `library.show`) and what the
  job finished with (`folder`, `path`, `actions`), `failed` (not
  retryable) or `cancelled`. `promises.cancel` cancels the job. A job
  relayed from a connected node (`node:<name>/<id>`) is not cancelled
  through the promise (`cancellable: false`); when that node can cancel
  it, its request says `"relayed": true` and the desktop sends the cancel
  to that node. A job inside another (an export of a batch), a job naming
  the promise it is the work of (`promise` in `helios.job.started`: an import by
  rule, already a promise) and the background upkeep (`map`,
  `stacks.suggest`, `importer.scan`) are left out. The newest 100 settled
  ones are kept.
- **Work with no end** (the image map, kind `map`; the thumbnail
  re-check, `thumbs`) stands as one promise while it runs, its `request`
  `{"standing": true}`: no total, settled `done` when it stops. The
  status bar does not count it as running.
- The desktop shows the promises in one place: the status bar's
  Activity item and the Activity focus (what each stands for, its
  progress, then its outcome, with Cancel while it runs and Retry when
  it failed and may be retried). The import window shows no line of its
  own.

**The library's import by rule** answers with one
([design/import-slow-sources.md](design/import-slow-sources.md)):
`library.import` with a `source` (an absolute folder or card) and a
`rule` (`all`, the default; `new`, what the library does not know; or
`{"items": [absolute paths]}`), beside the import's choices (`copy`,
`into`, `rename`, `layout`, `duplicates`, `signals`, `darktable`: each
photo's darktable sidecars kept as versions, off when absent,
`camera_look`, and a saved source's `filter` and `apply`),
answers `{"promise": …}` of kind `import` at once. Its work lists the
source through its connector (`note`: "listing: N found"), then imports
each file (`done` of `total`, the file's name as `note`), and settles
`done` with `{report, failed: [{path, error}], history, camera_looks}`:
the import's report, the files that failed and why, the import
history's record id. Cancelled, it stops before its next file and keeps
what it imported. The kind resumes after a stop: the same import runs
again and skips what the library already holds. `library.import` with
`paths` still answers once done with its report. The desktop hands the
person's imports (the import window's Import, Import again, a drop, File
› Import) to its node this way, with the paths as the rule's `items`, and
follows the promises in its status bar; an agent's, a script's or an
automatic import there, and an importer plugin's, still run on the
desktop's own `library.import` command.

**The import history** (`import.history.list`, `limit`) lists each
import's record, newest first: its sources, choices, counts, when and who
asked. Each record keeps the photos it brought into the Library or found
again, the import session the Library shows as a collection and smart
albums' `import` and `imported` rules read; they are listed only with
`images: true`:

```json
{"id": "import.history.list", "params": {"limit": 1, "images": true}}
{"imports": [{"id": "01763130000-0004242-000000001", "when": 1763130000, "origin": "user",
  "sources": ["/media/EOS_DIGITAL"], "choices": {"copy": true}, "counts": {"added": 2},
  "images": ["<id>", "<id>"]}]}
```

**Import profiles** (`import.profiles.list`, `.get`, `.set`,
`.remove`) are named sets of import choices, kept by the node as the
person's document `user/import-profiles` (JSON): the desktop's import
window edits them, its saved sources point at one, and the node's
automatic imports read the profile a source points at. A profile's
`choices` are `copy_folders`, `into`, `layout`, `rename`, `duplicates`,
`darktable`, `camera_look`, `filter` and `apply`; a choice missing is the
local sources' default. `everyday` is built in: always first, never
removed, its name kept. `library.import` (by rule or with `paths`) takes
`profile` (an id) beside the choices: the profile's choices are used
under the ones given, so `{"profile": "cards", "duplicates": "keep"}`
keeps duplicates whatever the profile says. A profile the node does not
keep is refused.

```json
{"id": "import.profiles.set", "params": {"profile": {"id": "", "name": "Monthly",
  "choices": {"copy_folders": true, "layout": "month", "rename": "{date}_{stem}"}}}}
{"id": "monthly"}
{"id": "import.profiles.list", "params": {}}
{"profiles": [{"id": "everyday", "name": "Everyday", "choices": {}},
  {"id": "monthly", "name": "Monthly", "choices": {"copy_folders": true, "layout": "month",
  "rename": "{date}_{stem}"}}], "current": "everyday", "defaults": {"card": "monthly"}}
{"id": "import.profiles.get", "params": {"id": "monthly"}}
{"profile": {"id": "monthly", "name": "Monthly", "choices": {"copy_folders": true, "layout": "month",
  "rename": "{date}_{stem}"}}}
{"id": "library.import", "params": {"source": "/media/EOS_DIGITAL", "rule": "new", "profile": "monthly"}}
{"promise": {"id": "…", "kind": "import", "state": "pending"}}
{"id": "import.profiles.remove", "params": {"id": "monthly"}}
{"removed": true}
```

`set` adds the profile, or replaces the one of its id (an empty id is
made of its name) and answers its id; choices an import would refuse
(a layout that is not one, a rename pattern that does not parse) are
refused. `current` is the profile the window uses when no source has
one, `defaults` each connector's default profile, `filters` the named
filter presets.

Photos chosen in a service's page (Google Photos) are imported the same
way by the process that holds their connector: it hands them to its node
(`import_promise::hand`, in process) and asks `library.import` with
`remote` (the key it got) and a `rule` (`all` or `new`). The promise
downloads them one by one (`done` of `total`, the item's name as
`note`), each a verified copy in `into` or the library folder; a rate
limit or an expired download address is waited out, and it settles as an
import by rule does, `failed` naming each `item`. A pick lives in its
process: a `remote` key the process does not hold is refused, and a
promise of one taken up after a restart fails, not retryable (the photos
chosen again skip those already imported, by their item ids).

### Checking a run's models first

A run whose nodes call models (an extractor diagram) is checked before
its promise is made: every model node's route is resolved and checked,
and a node nothing serves refuses the submission with the node named,
the reason and where to fix it; nothing runs halfway. The check is the
AI service's (`Ai::check_run`), and agents reach it with the MCP tool
`helios_ai_check` (request `ai.check`), answered by the MCP server
itself like every `helios_ai_*` tool:

```json
{"nodes": [{"node": "caption", "capability": "vision", "prompt": "image.describe@1"}, {"node": "vectors", "capability": "embeddings"}], "items": 120}
```

```json
{"ok": false, "refused": ["node `vectors` (embeddings): nothing is routed for embeddings: …"], "fix": "Set the routes in the AI settings …", "nodes": [], "leaves": [], "remote_calls": 0, "remote_ceiling": 500}
```

`leaves` lists the nodes whose images go off the machine, to which
provider, and how many. The fields, and the per-provider limits a run's
calls wait on, are in [ai-models.md](ai-models.md) ("The check before a
run", "Limits").

## A client cache

Every answer of the vault's endpoint carries `seq`: the bus's sequence
once the call ran. Every event of a write is at or below it.
`helios_inspect::cache::ReadCache` keeps the answers of the reads it
knows (`cursor.window`, `cursor.rank`, `library.edit.head`,
`library.stacks.list`, `library.stacks.decisions`, the settings layers'
reads), keyed by method and params, and follows the node's events
(`events.subscribe` on its inspect endpoint) to drop what they name:

| Event | Drops |
|---|---|
| `helios.vault.field_changed`, `helios.vault.version_added`, `helios.edit.saved` | the reads naming its `image` |
| `helios.vault.stack_changed`, `helios.library.decision` | the stacks' reads |
| `helios.settings.layerChanged` | the settings' reads |
| `helios.library.imported`, `helios.vault.locations_changed`, `helios.vault.library_changed`, `helios.vault.captures_set`, `helios.vault.changed_outside`, `helios.node.ready` | everything |

- An answer read at a sequence older than an event already heard is
  checked against that event before it is kept.
- A `gap`, a subscription that ends, or a node of another `instance`
  (restarted) empties the cache.
- **Read your writes**: a writer waits until the cache has seen its
  answer's `seq` (`wait_seen`); from then on, the cache shows the write.
- A cached window keeps the `stale` it was read with: `cursor.refresh`
  is never cached, and is how a client learns its snapshot moved.

## Finding a node

One node owns a vault at a time. It holds the vault's lock
(`.helios/NAME.node.lock` beside the vault file `NAME`, an OS file lock
released when its process ends, even killed). A second node started on
the same vault (one taking over the runs of a dead one) works but is not
advertised. Once it serves, a node started with `--vault`
and `--batch-control` writes its rendezvous file, `.helios/NAME.node.json`:

```json
{"address": "/run/…/batch.sock", "inspect": "/run/…/inspect.sock", "instance": "…", "protocol": "1.0.0", "pid": 4242, "vault": "/photos/library.db"}
```

`address` is the endpoint running the vault's commands, `inspect` the
read-only one, `token_file` (TCP endpoints only) where the session token
is. The node removes the file as it stops. A file left by a killed node is
told apart by the lock: nobody holds it.

The desktop's embedded node does the same while it holds its library
(`helios_node_core::endpoint::advertise`): it serves the library's
commands (`library.import`, `library.importDarktable`,
`library.keepSidecar`, `library.edit.head`, `library.edit.history`, `library.edit.save`,
`library.edit.add`, `library.snapshots.*`, `library.stacks.*`, plus `node.hello`, `commands.list` and
`command.run`) on a private socket (loopback TCP behind a session token where there are no Unix
sockets), writes the rendezvous file, whose `inspect` names that same
endpoint, and removes it as Helios quits. The CLI and `helios-mcp` then
reach the desktop's node instead of starting another.

That endpoint lists the desktop's window commands too: `commands.list`
(`window`: the window evaluated, `main` by default) gives the node's
commands (`scope: "node"`) then the window's (`scope: "window"`, the
egui-pop commands offered to agents), each with `enabled` and, when
greyed, `disabledReason`, the reason its menu entry gives ("Only in the
Helios window", "Does not apply here (…)"). `command.run` (`id`,
`params`, `origin`, `window`, `scope` to pick one where both have the
id) runs a window command on the interface's thread in that open window,
announced on the bus once run as `helios.control.command` with its origin, and
refuses it with that reason where it does not apply, announced as
`helios.control.command.refused` (`id`, `origin`, `reason`). A `dry_run` (or
`dryRun`) that is not `false` is refused unless the command takes one
(its declared arguments name it) or only reads: a command that ignores
it would run for real.

The `helios commands` and `helios run` CLI verbs and `helios-mcp`'s
generic pair (`helios_commands_list`, `helios_command_run`) are these two
methods on the node a client finds this way: every command, the node's
and a desktop's window commands, reached without a tool or a verb of its
own, run as `cli` or `agent:mcp`.
`helios-mcp --tools generated` also offers each command of the registries
compiled in as a tool of its own (`helios_cmd_<id>`), its params schema as
the tool's input schema; a call is that `command.run` with `scope: "node"`
([cli.md](cli.md)).

A client (`helios_node::connect`):

1. uses `--node ADDRESS` or `HELIOS_NODE` when given (the token of a TCP
   endpoint in `HELIOS_TOKEN`), and the rendezvous file otherwise;
2. with no node holding the vault, takes the start lock
   (`.helios/NAME.start.lock`), starts `helios-node --vault FILE
   --batch-control … --idle-exit SECONDS`, waits for its `ready` line and
   its rendezvous file, then connects. A client racing it waits on the
   lock and finds the node the first one started;
3. the node started so exits once no client has been connected and no job
   has run for `--idle-exit` seconds.

In a Rust process, `helios_inspect::client::Client` is the client: over a
socket (`Client::connect`) or in process (`Client::in_process`, the
endpoint's own service called directly, with the same checks: schema,
origin, the bus event of a change). `Client::call` returns at once with a
`Pending` to poll or wait on; `_meta.origin` (and `_meta.undo_group`) go
with every call. Windows named pipes are not served yet: there the
endpoints are loopback TCP behind the token.

## Linking a NAS node over SSH

A node knows other nodes, kept in its vault while they are offline
(`nodes/known`): a name, how to reach it, the vault id it paired with,
its version, its state (`online`, `offline`, `refused`), when it was
last seen and the supports it published (none yet). A node is reached
at its batch endpoint's Unix socket, here (`/path/to/batch.sock`) or on
another machine through SSH: `ssh://[user@]host[:port]/path/to/batch.sock`.

For SSH the node runs the system `ssh` (or the program `HELIOS_SSH`
names) as `ssh -N -L <here.sock>:<there.sock> -o BatchMode=yes …`: the
user's ssh config, keys and agent are used, Helios never sees nor keeps
a password or a key, and ssh fails rather than ask. The forwarded socket
lives in a folder only the node's user can read. The tunnel is kept
between calls; one that fails is closed and opened again on the next
ping.

Pairing is done once. On the NAS, `nodes.pairing` answers its vault id
and its pairing token. On the PC, `nodes.add` reaches the NAS, presents
that token (`nodes.hello`, answered to the right token only), records
the vault id it answers, and keeps the token in the vault's
`nodes/secrets`, never listed and never sent to another node. Every
later link checks both: a node answering another vault id is refused.

```sh
# On the NAS (its node serves /srv/photos/.helios/batch.sock):
helios run nodes.pairing --node /srv/photos/.helios/batch.sock
# On the PC:
helios run nodes.add --vault library.db \
  --json '{"name": "NAS", "reach": "ssh://photo@nas.example/srv/photos/.helios/batch.sock", "token": "…"}'
helios run nodes.list --vault library.db
helios run nodes.ping --vault library.db --param id=node-…
```

`nodes.ping` (`id`) answers `online`, `state`, `latency_ms`, `version`,
`vault_id`, `last_seen` and, when not online, `reason`. A node with a
vault pings every known node every 30 s (`HELIOS_NODES_PING_S`, `0` for
only when asked), so each is seen going offline and coming back. A ping
writes the vault only when the node's state, reason or version changes,
or its recorded `last_seen` is over an hour old: an idle node's pings
write nothing, and `last_seen` is the sighting recorded, up to an hour
old.

### A node's status record

`nodes.hello` answers, beside the vault id and version, what the node
is (`status`), and `nodes.ping` and `nodes.add` pass it on: the node
that pings keeps the latest in memory (recorded with the known node's
next write, so pings still write nothing), shows it in `nodes.list`
(`status`), and publishes it on its bus as the fact `helios.nodes.status`
(`{id, vault_id, latency_ms, status}`). A node older than the record
sends none: `nodes.list` says `status: null`, shown as unknown.
`nodes.list` also answers this node's own (`self`: `version` and
`status`), so a window lists every node of the network in
one table, this one included.

```json
{
  "format": 1,
  "kind": "headless",
  "version": "0.92.0",
  "package": "node-rpm",
  "os": { "name": "linux", "version": "Fedora Linux 42", "arch": "x86_64" },
  "uptime_s": 7200,
  "at": 1764770000000,
  "folders": [{
    "id": "uuid:…", "name": "photos", "used": 500000000000,
    "free": 1000000000000, "capacity": 4000000000000,
    "quota": 2000000000000, "class": "protected", "preferred": true
  }],
  "health": { "ran": true, "level": "warning", "attention": 2,
              "last_run": 1764769000000, "running": false },
  "jobs": { "running": 1, "ids": ["folder-scan-1"] }
}
```

- `kind`: `headless` (`helios-node`) or `desktop`; `null` when unsaid.
- `version`: its Helios; `package`: what it was installed from, so
  another node can say how to update it (`appimage`, `flatpak`, `rpm`,
  `deb`, `node-rpm`, `node-deb`, `tarball`, `static-tarball`,
  `container`, `dev`; absent from a node older than the field); `os`: its system, release (Linux's
  `os-release`, else `null`) and architecture; `uptime_s`: since its
  node started; `at`: when the record was made (ms since the epoch).
- `folders`: its safe folders, the volumes with support terms seen on
  that machine: the bytes of Helios's copies there (`used`), free space
  and size as last seen, `quota` (`null`: none), `class` (`protected`
  is redundant: ZFS, RAID) and `preferred`.
- `health`: the health check's last run (`ran`, the worst `level`
  shown, `attention` findings to look at, `last_run`, `running`);
  `null` when the node runs none.
- `jobs`: how many jobs run now (scans, backups, imports), and their ids
  (10 at most).

A field added keeps `format`; a field changed or removed bumps it. Last
seen and the round trip's latency are measured by the node that pings
(`last_seen`, `latency_ms` on the known node's record).

A node that stops (SIGTERM, SIGINT, its machine powering off) tells
every known node it last saw online that it is going away
(`nodes.goodbye`, `token` and its `vault_id`, on the control channel
of each one's transport, all told side by side within 3 s). The node
told marks it
`asleep`: offline as expected, with no reason, its copies still
counted. It stays `asleep` while pings do not reach it, and turns
`online` again when one does. The notice reaches only nodes that know
the one stopping, so pair both ways to have it.
`nodes.remove` (`id`) forgets a node, its token and its tunnel.

Not yet: exchanging supports between nodes
([design/network-backup.md](design/network-backup.md), section 14).

## Linking nodes over TLS

TLS is the preferred transport between machines: it depends on no
system program (no `ssh`, no sshd), only on the node itself. How a node
is reached is a **transport driver**, chosen by the reach's scheme
(`helios_node_core::link`): `local` (a Unix socket here, `/path` or
`local:/path`), `ssh` and `tls`. `nodes.*` and the object transfer use
the driver only, so all three behave the same. Each driver reports the
state of its link to a node: `connecting`, `up`, `down` or `refused`.
The `local` and `ssh` drivers are Unix only (no Windows named pipes).

**Serving.** A node with a vault listens with
`helios-node … --vault FILE --listen tls://0.0.0.0:7443`. One port
carries both services: after the TLS handshake the client sends one
line, `{"channel":"control"}` or `{"channel":"objects"}`, and the stream
then carries that channel exactly as the Unix sockets do. The control
channel answers `nodes.hello`, `nodes.goodbye` and `nodes.enrol` only; any other method is refused, so no
other command of the node is reachable from the network. The objects
channel is the object frame above, its token checked on every request.
The node prints `tls tls://ADDRESS:PORT` once it listens.

**The certificate.** Each vault mints once a self-signed certificate
(ECDSA P-256) and keeps it, with its private key, in `nodes/self` beside
its identity: never listed, never replicated. Its fingerprint is the
SHA-256 of the certificate's DER bytes, as 64 lowercase hex digits;
`nodes.pairing` answers it with the vault id and the token.

**Pairing pins the certificate.** There is no certificate authority.
`nodes.add {name, reach: "tls://host:port", token}` connects before the
certificate is trusted, presents the token, and once the remote's
`nodes.hello` accepts it, records the certificate's fingerprint with the
known node (`fingerprint`). Given `fingerprint` too (read from the
NAS's `nodes.pairing`), `nodes.add` checks it on that first connection
instead, so not even the token reaches another machine. Every later
connection requires that exact fingerprint; the handshake's signature
is checked against the certificate's key. Another certificate fails the
handshake: the node is `refused`, with both fingerprints in the reason
(`refused: the certificate changed: pinned …, presented …`). To accept
a new certificate on purpose, remove the node and add it again.

An example NAS, serving its library and the TLS link:

```sh
# On the NAS:
helios-node --socket /srv/photos/.helios/node.sock \
  --vault /srv/photos/library.db \
  --batch-control /srv/photos/.helios/batch.sock \
  --listen tls://0.0.0.0:7443
helios run nodes.pairing --node /srv/photos/.helios/batch.sock
# → {"vault_id": "…", "token": "…", "fingerprint": "3f9a…"}
# On the PC:
helios run nodes.add --vault library.db \
  --json '{"name": "NAS", "reach": "tls://nas.example:7443", "token": "…", "fingerprint": "3f9a…"}'
helios run nodes.ping --vault library.db --param id=node-…
```

Open the port to the PC only (the NAS's firewall): the token guards
every request, but the port need not face the internet.

**The bus channel** (`helios_node_core::bus_link`;
`docs/design/federated-bus.md`, slice F0). A third channel, `bus`
(`{"channel":"bus"}` on the TLS port, `<command socket>.bus` for the
`local` and `ssh` drivers), carries the facts of the points marked
**crossable** (`FactDecl::crossable`, off by default; `relayable` alone
stays between the processes of one machine), both ways, as bus-bridge
frames. Before them, a handshake of JSON lines checks both nodes: the
dialing node sends `{"token"}` (the serving node's pairing token) and
gets `{"vault_id"}`, which must be the vault it paired with; it then
sends `{"from", "from_token"}` (its own vault id and pairing token) and
gets `{"accepted": true}` only from a node that paired with it too.
Both lines also say what their node speaks, `version` (its Helios) and
`crossable` (as `nodes.hello` lists them), for the compatibility check
below; a node older than it reads past them.
Otherwise `{"refused": "unpaired" | "unknown" | "linked", "message"}`
and the stream closes. A fact taken in carries the origin
`node:<vault id>`, from the node's own record of the peer, never from the
peer; it is read-only there (journaled and heard, never sent on).

**Links kept by the node** (slice F1). A node with a vault serves the
bus channel (beside its object socket and on its TLS port) and dials it
to every node it knows, reading its known nodes again every 30 s. Two
nodes paired both ways would link twice: the link dialed by the smaller
vault id is kept, the other side refuses the second one (`linked`) or
drops its own, and dials again only once the kept link is gone; a node
reachable one way only is still linked by the node that reaches it. A
peer that cannot be reached is dialed again after 1 s, doubling up to a
minute. On the sending side, `helios.job.progress` facts about one job
are merged (only the latest of a batch goes), and a link sends at most
100 of them a second; the merged and dropped ones are counted, never
queued. The inspect entity `bus_links` shows each link (`dialed`: node,
vault id, connected, connections, lost, saturated, merged, dropped;
`answered`: vault id, merged, dropped). The node's stop says goodbye to
its peers, then closes every link both ways before its vault closes.

`nodes.hello` answers the node's crossable points beside its vault id
and version: `crossable: [{point, version, private}]`, so a peer can
tell what the other side speaks; a ping keeps the list on the known
node's record (`crossable`, shown by `nodes.list`).

**Compatibility** (`helios_node_core::compat`). At pairing, at each ping
and each time a bus link opens, a node compares what the other says it
speaks with its own. A crossable point both declare at another major
version is **incompatible**: its entries are not crossed (not sent, and
refused when taken in with the reason `incompatible: <point> v2 here, v1
there`), logged, and counted per link in `bus_links` (`incompatible:
[{point, here, there, reason, refused}]`); the rest of the link stays
up. A different minor, or a point one side only declares, is fine.
Another Helios major or minor is a warning: the other node is `behind`
or `ahead`. The outcome is kept on the known node's record, `compat:
{state, own, peer, points}` (left out when compatible), shown by
`nodes.list`: the desktop shows it as a symbol on the node's row, and an
incompatible node as a question in its Decisions panel.

**Crossable facts** (slice F1): decisions waiting and proposed
(`helios.decision.pending`, `helios.decision.proposed`) and library
decisions (`helios.library.decision`) cross to every node linked;
decisions answered (who answered), exports written (the path) and
imports ended (the files) are **private** (`FactDecl::crossable_private`)
and cross only to a node this node granted its private data:
`nodes.grant.set {id, private: true | false}`, kept on the known node's
record (`grants.private`, shown by `nodes.list`). The person's setting
`nodes.private_without_grant` (off by default) sends them to every node
linked. Both are read again before each private fact crosses; a fact
withheld is not sent later.

**Job facts** (slice F1) cross too: `helios.job.started`, `progress`,
`cancelling`, `paused`, `resumed`, `finished`, `failed` and `cancelled`
are public, with their private fields left out for a node not granted
private data (`started`: `images`, `promise`; `progress`: `item`;
`finished`: `actions`, `result`; `failed`: `error`;
`helios_core::jobs::PRIVATE_FIELDS`); `helios.job.log` and
`helios.job.item_failed` name files, so they are private facts whole.
On the receiving node, a job taken in keeps its origin and is read-only:
its node mirrors it as a promise of its own (`node:<vault id>/<id>`,
`request: {job, cancellable: false, origin}`), titled with the node's
name as this node knows it (`Import 300 photos (NAS)`), so the
Activity lists it; `describe jobs` leaves it out (it is not this node's
job). A desktop following the node shows it in its jobs centre with the
ids `node:<vault id>/<id>`, the same title, no pause or retry, and a
Cancel only under the grant below (F3). The desktop's facts link from
its own node takes no job fact in (its job relay has them).

**Requests between nodes** (slice F3,
`helios_node_core::cross_requests`). A node may ask a linked node a
**closed list** of requests over the same bus link (a bus-bridge ask,
answered by the target's relay):

| Request | Input | Answer |
|---|---|---|
| `helios.job.cancel` | `{id}`: the job's id on the target | `{cancelling: id}` |
| `helios.decision.answer` | `{node, values}`: the decision node, its answer's parameters | the decision's new version |
| `helios.node.granted` | `{}` | `{requests: [...]}`: which of the two above the asker is granted |

Nothing else is answered. The target runs a request only when **it**
granted the asking node that request: `nodes.grant.set {id, requests:
["helios.job.cancel", "helios.decision.answer"]}` (with or without
`private`; the list replaces the one before), kept on the known node's
record (`grants.requests`, shown by `nodes.list`). The grant is read on
the target when the request comes; the asker is the node at the other
end of the authenticated link (the link's origin `node:<vault id>`,
from the target's own record of its peer), never a field the asker
writes. `helios.node.granted` is always answered and tells the asker
about itself only.

A node asks with `nodes.request {id, request, input?}` (`id`: the known
node's id or its vault id), waiting at most 2 seconds. The answer comes
back as `{id, request, answer}`; a refusal comes back as its plain
reason, `<code>: <message>`:

| Code | When |
|---|---|
| `not_granted` | the target did not grant the asking node this request |
| `unknown_request` | not a request of the list (refused before it leaves, and by the target) |
| `offline` | no bus link to the target is up, or it did not answer in time |
| `not_found` | no running job (or no decision) of that id on the target |
| `answered` | the decision was answered already |
| `unavailable` | the target does not run that request |
| `invalid` | the input is not what the request takes |

**Linked nodes' decisions on the desktop.** A decision waiting on a
linked node (`helios.decision.pending` or `.proposed`, origin
`node:<vault id>`), crossed to the desktop's node or heard through a
followed node, is a card in the desktop's Decisions panel with the
node's badge (the jobs centre's `On <node>` symbol). Its Accept sends
`helios.decision.answer {node, values: {}}` (the decision as it stands)
with `nodes.request`, through the node the desktop heard it from; a
refusal (`not_granted`, `answered`…) stays on the card as a warning
symbol whose tip gives the reason. `helios.decision.answered` from that
node removes the card.

On the desktop, a linked node's job is cancellable in the jobs centre
only when that node granted the followed node `helios.job.cancel` (read
through it with `helios.node.granted`, kept 30 seconds); Cancel is then
asked through the followed node. Without the grant it stays read-only.

### Enrolling with a one-time file

Rather than copying a pairing token and a fingerprint by hand, the
listening node writes an **enrolment file**, and the PC adds the node
with it (`helios_node_core::enrol`).

```sh
# On the NAS (the vault not held by a running node):
helios-node --vault /srv/photos/library.db enrol --out /tmp/nas.enrol \
  [--valid 24h] [--uses 1] [--name NAS] [--address tls://nas.example:7443]
# or, on the running node: nodes.enrolment.create {out, valid_s?, uses?, name?, addresses?}
# On the PC, the file carried over:
helios run nodes.add --vault library.db --json '{"enrol": "/tmp/nas.enrol"}'
```

**The file** is JSON, mode 0600: `format` (`helios-enrolment`),
`version` (1), the node's `name` and `vault_id`, the `addresses` to dial
(the ones it listens on, `tls://host:port`; an unspecified IP is given
as the host name), its certificate `fingerprint`, a random `token`, its
`expires_at` (ms) and its number of `uses` (1 by default). The node
keeps the token's SHA-256 alone (`nodes/enrolments`, never listed nor
replicated), with the uses left and the file's path. The token is never
printed, logged, nor answered by a command.

**Adding with it.** `nodes.add {enrol}` reads the file and dials its
addresses over TLS with the file's fingerprint pinned, so the handshake
fails, and nothing is sent, if the node presents another certificate.
Then it presents the token (`nodes.enrol {token, library_id, vault_id}`
on the control channel). The node checks the token, **joins the PC's
library** (`nodes.join`'s, the library exchange's) and consumes one use; at 0 it deletes its own copy of the
file. It answers its vault id, version, `listen` option and pairing
token, which the PC keeps as the node's secret, as `nodes.add` does.
The PC then deletes the file it was given when it lies in the temp
folder; otherwise the answer's `file.left` names it, for the GUI to
offer deleting it.

The PC also admits the node and runs the first library exchange in the
same call. `exchange: false` leaves that exchange to the caller
(`nodes.sync {id}`), and the answer's `exchanged` says whether it ran.

**On the desktop** (Storage › Nodes, "Add a node…"), the add is a job
of the jobs centre with four steps, each with its time limit:

| Step | Request | Limit |
|---|---|---|
| Enrolling | `nodes.add {enrol, exchange: false}` | 1 min |
| Joining the library | `nodes.library`: the same `library_id` as the node's | 15 s |
| First exchange | `nodes.sync {id}` | 3 min |
| Linked | `nodes.ping {id}`: `online` | 30 s |

The steps run on the Storage link's thread, never on a frame; each
result is handed back through a hand-back that wakes the window
(`helios_shell::handback`). The node shows in Storage › Nodes as soon
as the add starts, its step as its state icon. A refused enrolment
records nothing and needs a (new) file. A step failing after the
enrolment leaves the node enrolled: its row says the step and the
reason, and "Finish adding" (`storage.nodes.resumeAdd {id}`) runs the
steps after the enrolment again, with no new enrolment file.

**Refusals**, each with its reason: the file expired; the token was
used already; the certificate does not match the file's fingerprint;
the node belongs to another library already (it joined or enrolled
with one, exchanged with one of its nodes, or knows other nodes); the file's format version
is unknown. Nothing is recorded and no use is consumed.

**The `listen` role** is separate from enrolment, which gives no role.
It is a per-node option: on a known node's record (`listen`) and, for
this node, in `nodes/self` (key `listen`), seeded from the `--listen`
the node starts with. `nodes.listen.set {node: "self" | ID, on}` sets
it. The node reads its own option when it starts; starting or stopping
the listener as the option changes is to come.

### The library's members: joining once

A node joins the library once (`helios_node_core::members`;
`docs/design/federated-bus.md`, slice F2). The library keeps two things
about its member nodes:

- **admission records** (`nodes/admissions`, library-wide), which make a
  node a member: signed, append-only, described under "Admission" below;
- **member documents**, one per vault id (`nodes/members`,
  library-wide), which only describe a member: `name`, the `fingerprint`
  of its certificate, the `addresses` it listens on, `signs`, `added_by`
  and `added_at`. They merge by last writer and grant nothing.

`nodes.members` lists the member documents (`self` marks this node's
own, `admitted` whether an admission chain reaches it), and each member
the admissions name whose document has not come yet. Each says who
admitted it and when (`admitted_by`, `admitted_by_name`, `admitted_at`;
the root names itself), and a removed one `removed: true`,
`removed_at` and `removed_by`.

`nodes.members.remove {vault_id}` removes a member from the library: it
writes the signed removal record (below) and the removal in place of
its member document, then brings the known nodes in line (the member's
record, link and grants go). It refuses this node's own vault id and a
node no admission or member document names. Storage › Nodes runs it
from its members table ("Remove from the library", confirmed in the
page first).

**Admission.** A node is a member only when a chain of admission records
reaches it from the library's root. An admission record is a library
document of kind `admission`, keyed `<member>\t<by>\t<act>`, whose value
is:

```json
{"act": "admit", "member": "<admitted vault id>",
 "fingerprint": "<SHA-256 of its certificate, hex>",
 "by": "<admitting member's vault id>", "at": 1764590000000}
```

It is written by the admitting member (`writer` is `by`) and carries
that member's signature like every write ("Signed writes" below). A
removal is a record of its own: `act: "remove"`, no fingerprint, written
by the member that removes. Records are append-only: a node never
writes over a record it holds, whatever a later message brings; a record
whose key and value disagree, or whose writer is not its `by`, is
malformed and refused.

- **The root** is the library's founder: the node that minted the
  library, whose own admission (`member` = `by`) is the only
  self-admission taken. Each node pins the root once, in its library
  state (`root`: vault id and fingerprint). The founder pins itself at
  its first enrolment. A node that enrols into another node's library
  pins the root that node names (`root` in the enrolment's request and
  answer). A node that joined with `nodes.join` pins the first root its
  exchange brings whose self-admission checks out. A node joining
  another library drops its root and its records.
- **A member counts** when it is the root, or when an admission record
  names it, written by a member counting itself; when two admit it, the
  earliest names its certificate. That certificate is the one the
  member is held to everywhere (links, identity, signatures); the
  fingerprint of its member document pins nothing.
- **A removal wins** over every admission of the node it names, when a
  member wrote it. A removed member's records count only when dated
  before its removal.

An enrolment's admitting side is the one whose library the other joins:
the listening node admits the node enrolling into its library, and the
enrolling node admits the listening node that joins its own, then
exchanges with it at once so the new member holds its admission and can
admit others in turn.

**Joining.** An enrolment records both nodes as members on both sides:
the enrolling node sends its `name`, `fingerprint` and `addresses` with
`nodes.enrol`, beside `fresh` (it belongs to no library yet). When the
listening node belongs to a library already and the enrolling node is
fresh, the enrolling node **joins the listener's library** instead of
being refused: a second PC enrols with the NAS and is in the library the
first PC made. Two nodes that both belong to a library are still
refused.

**Learning the others.** The admission records and the member documents
travel with the library exchange (`admission` and `member` documents).
A member this node does not know becomes a known node (`member: true`,
the certificate its admission pins, the first `tls://` address its
member document gives as its reach, no pairing token; `learned_from`
names who added it). A member that listens nowhere (its member
document gives no address: a PC behind a router) is recorded with no
`reach`; it is reached through a listening node it calls in at (see
"Links brokered by a listening node"). Once its member document gives a
`tls://` address, that address becomes its reach. A node known as a learned member that no admission chain reaches
any more is forgotten.

**Linking without a token.** Toward a member learned that way, a node
presents its own certificate over TLS in place of the pairing token:
the ping's `nodes.hello` (with an empty `token`) on the control channel,
and the object channel (an empty `token`, so `library.exchange` and the
copies). The other side accepts a caller whose certificate is the one
the membership pins for a current member. The bus channel does the
same: in its handshake the dialing node sends an empty `token` (and an
empty `from_token`), and the serving node takes a link presenting a
current member's pinned certificate, whose `from` is that member's vault
id, in place of the two tokens. Two members that learned each other
through the library link their buses with no pairing by hand.

**A member's vault id is bound to its certificate.** Every node presents
its own certificate on its TLS links (object, control and bus channels).
Over TLS, a request is refused with `code: identity` (the bus handshake:
`{"refused": "identity"}`) when:

- the link presents a current member's certificate and claims another
  vault id (`from`), whatever token it carries;
- it claims a current member's vault id and presents another
  certificate than the one the membership pins for it, or none.

The link broker's calling in and link requests check the membership's
pin first, the known node's next. The Unix sockets (this machine's)
bind nothing. A node syncing with a known node also checks the vault id
the answer names against the one recorded for it.

**Relayed writes.** Each write in an exchange names its writer: the
node exchanging, or another node whose write it relays. A relayed write
keeps its original writer, and is taken only when:

- that writer is a current member of the library (in a library that
  has a root at all; an admission record arriving in the same exchange
  counts once it checks out, whatever the order), and
- the relaying node's version vector (`seen`, sent with the exchange)
  says it holds that write (the writer's counter at least the write's).

A write refused is not marked seen, so it comes again once its writer's
admission has. The exchange's answer lists the writes it refused
(`refused`: `writer`, `seq`, `kind`, `key`, `code`, `reason`), with
`code: relay` for these two rules.

**Signed writes** (`helios_node_core::signed`). Each node signs every
library write it makes, when it makes it, with its TLS key (the ECDSA
P-256 key of the certificate the membership pins for it). A write
carries its signature in `sig`: the ECDSA P-256 SHA-256 signature
(ASN.1 DER) as lowercase hex, over the compact JSON array

```text
["helios-write/1", library id, writer, seq, kind, key, at, lc, content hash]
```

where `at` and `lc` are the write's time on its writer's hybrid logical
clock (`lc` 0 when absent; both order the writes, so both are signed),
and the content hash is the SHA-256, as lowercase hex, of the
canonical JSON (object keys sorted, no whitespace) of
`{"base": …, "members": …, "value": …}`, each null when the write has
none. A write's other fields (`sig` itself) are not covered. A node that
joins another library signs its writes again for that library.

Each exchange message (the request and its answer) carries, beside
`changes`, `certificates`: for each writer of a signed write in it, its
certificate's DER as hex, the sender's own and the ones it holds of the
writers it relays. A receiver takes a certificate only when its
fingerprint is the one the membership pins for that writer, and keeps it
to relay it in turn.

Every write received, from the node exchanging or relayed, is checked:

- a signed write of a member is taken only when its signature checks
  against the certificate its admission pins for its writer;
- an admission record is taken only when its writer is a member (the
  records held, and those of the same message taken so far, admit it)
  and its signature checks, or, for a self-admission, when it is the
  root's; it is always signed. One left out is refused with `code:
  admission` and a plain reason, and not marked seen;
- a signed write of a node no membership pins (a library of pairings
  only) is checked against the certificate given with it, if any;
- **an unsigned write** comes from a node that predates signed writes.
  It is taken only while its writer is not known to sign: once this node
  has checked a signed write of that writer, or the writer's member
  document says `signs: true` (each node writes it in its own member
  document), its unsigned writes are refused.

A write whose signature is missing (from a writer known to sign), bad,
or with no certificate matching the pin is refused with `code:
signature` and a plain reason, not applied and not marked seen: the
writer's true write of that counter can still come. A live member can
relay other members' writes but no longer make one up in their name.

**Trust** is transitive through the library only: a member learned from
another is trusted because an admission chain says so, and the records
come only through the authenticated exchange (a paired node's token
and pinned certificate, or a member's pinned certificate), bound as
above, each signed by the member that admitted. A member relaying the
exchange cannot introduce a node no member admitted: its own member
document of that node is kept as a description and makes no member. The privacy grant (`nodes.grant.set`) stays per
node: a member learned is granted nothing.

**Removal.** `nodes.remove` of a member writes a removal record (above)
and a removal in place of its document (`removed: true`, `removed_by`,
`removed_at`), which the exchange carries to every node. The record is
what counts. A removal is final: a later write
naming the member again is dropped. Each node forgets its known record
of the removed node (its link closed, its token and its grants gone),
drops every write the removed node made that reaches it afterwards,
from it or relayed by another, refuses its exchanges (`code: removed`)
and its calling in and link requests at a listening node. The node that
removes it, and each node its removal reaches, takes it out of the
library exchange at once: tombstones wait for its acknowledgement no
more.

### Links brokered by a listening node

Two PCs that do not listen cannot dial each other; a NAS that listens
(the `listen` option above) brokers a link between them
(`helios_node_core::broker`; `docs/design/network-backup.md`, slice B8).

**Calling in.** A node that does not listen keeps one control stream
open to each listening node it knows (`listen` on its record) and
long-polls it: `nodes.link.wait {token, vault_id, wait_ms?}` (`token`
the listener's pairing token, `vault_id` its own, at most 8 s a call)
answers `{offers}` as soon as one waits, or an empty list. A node that
called in within 30 s is reachable through the listener. A failed call
in is tried again after 1 s, doubling to 1 min. The node reads the
listening nodes it knows again every 30 s: it calls in at one paired
since, and stops at one removed or no longer listening.

**Bound to the caller's certificate.** The TLS port asks a client
certificate and takes any one, or none. A node calling in, or asking a
link, presents its own (the one its pairing fingerprint names), and the
listener binds the request to it:

- `nodes.link.wait` and `nodes.link.broker` (as `from`) are refused on a
  link with no certificate (`this link presented none`);
- for a vault id the listener knows (a known node with a fingerprint),
  only that certificate may call in or ask under it (`this link presents
  certificate …, not the one of node …`);
- for one it does not know, the first certificate that calls in under it
  holds it while it keeps calling in (30 s): another is refused (`node …
  is called in at this node with another certificate`);
- `nodes.link.offer` is taken only from the certificate the target
  called in with.

The asking node sends `to_fingerprint`, the target's certificate it
pinned; the listener refuses when the target called in with another.
Each offer carries `from_fingerprint`, the asking node's certificate,
and the target refuses an offer whose certificate is not the one it
pinned for `from`.

**Who called in.** `nodes.link.reachable {token, vault_ids?}` answers
`{called_in: [{vault_id, fingerprint, seen_ms}]}`: the nodes that called
in within 30 s, with the certificate each called in with. A node that
pings a known node and finds it offline asks each listening node it
knows; when one says the node called in there with the certificate
pinned for it, the ping records `reachable_via: <listening node's id>`
on the known node's record (shown by `nodes.list` and in the ping's
answer), and drops it once the node is reached directly or no longer
called in. The backup placement counts such a node reachable: its
supports are targets, and the copies go by the routes below.

**The brokered direct link.** The dialing node asks the listener
`nodes.link.broker {token, from, to, mode: "direct"}` (`from` its own
vault id, `to` the target's). The listener hands the target an offer
`{kind: "link", session, from}`; the target, if it knows the vault
`from`, opens a **temporary listener**: a TLS port of its own serving
its objects only, with a random ticket, for 2 min. It answers
`nodes.link.offer {token, vault_id, session, addresses, ticket,
expires_at}` (an unspecified host in an address is replaced by the
address the answer came from), or `{…, refused}` with its reason. The
listener answers the dialing node `{mode: "direct", addresses, ticket,
expires_at}`, within 5 s. The dialing node dials an address, the
target's certificate **pinned to the fingerprint it recorded when it
paired with the target** (never one the listener gives), and sends the
channel line `{"channel": "objects", "ticket": "…"}`; then the object
frame runs as on any link, its pairing token checked. A wrong or
expired ticket is answered `{"ok": false, "code": "ticket"}`; past its
end the port is closed.

**The relay.** When no address answers within 3 s (NAT, a firewall),
the dialing node asks `nodes.link.broker {…, mode: "relay"}`, answered
`{mode: "relay", ticket, expires_at}` (2 min). For each object request
it opens the listener's TLS port with the channel line
`{"channel": "relay", "side": "from", "ticket": "…"}`. The listener
offers the target `{kind: "relay", ticket, conn, from}`; the target
dials back with `{"channel": "relay", "side": "to", "ticket", "conn"}`.
The listener answers the dialing node `{"ok": true}` (or `{"ok": false,
"error"}`: the ticket unknown or expired, the target did not join
within 10 s) and pumps the bytes between the two streams as they come:
**nothing is stored**, no spool, one buffer. Inside, the dialing node
runs TLS again with the target, pinned the same way, so the listener
sees only ciphertext; then the objects channel line with the ticket, as
for a direct link.

**Routes.** A copy to a known node (`nodes::push`, `nodes::fetch`) tries
the node's own reach first, then through each listening node known: the
brokered link, then the relay. A route found is kept while its ticket
lasts. Each copy says its route (`direct`, `brokered` or `relay`) and
the listening node it went through; the known node's record keeps the
last (`route: {path, via}`, shown by `nodes.list`), and
`broker::routes()` counts the transfers by route.

**Members that listen nowhere.** A member learned through the library
with no reach (above) is dialed through the listening nodes only. Its
ping asks each listening node known whether it called in lately
(`nodes.link.reachable`); when one says so the member is `online`, with
that node as `reachable_via`. The library exchange (`library.exchange`)
goes by the same routes as the copies: its own reach when it has one,
then a temporary listener a listening node brokers, then that node's
relay. The bus channel goes through a brokered temporary listener too
(its channel line `{"channel": "bus", "ticket"}`, served when the
target's node calls in with its bus), but not through a relay: the bus
pump needs a short read wait a relayed stream cannot be given. On a
brokered or relayed stream the dialing node presents its own
certificate, and the target takes it as a member's in place of a pairing
token, as on a direct link (`members::bind`): two PCs that never paired
exchange through the NAS.

**Refusals**, each a plain reason: the wrong token; the node does not
broker links (its listen option is off); the target has not called in
within 30 s; the target refused the link (`this node does not know node
…`, or it could not open a listener); the target did not answer within
5 s; no link session (it ended); an unknown link mode.

**Trust.** The listener never holds the target's pairing token, and
every object request carries it; the dialing node pins the target's
own certificate, so a listener lying about addresses can only make the
link fail. A node paired with the listener calls in under its own vault
id only (its certificate), so it cannot take another's offers. A node
calling in first under the vault id of a node the listener does not
know can hold that id until it stops calling in; the asking node's
`to_fingerprint` then makes the link refused, never misrouted.

## Moving photos between nodes

The bytes of photos never go through the bus nor the JSON-RPC messages.
A node with a vault serves them on an **object socket** beside its batch
socket, `<batch socket>.objects` (`/srv/photos/.helios/batch.sock.objects`),
reached the way the batch socket is: here, or through an SSH tunnel of
its own, and on the objects channel of its TLS port ("Linking nodes over
TLS"). The frame knows nothing of the transport: it runs on any byte
stream the transport driver gives (`objects::Link`).

**The frame.** One request per connection: a JSON header line, then for
a put the bytes it announces; the answer is a JSON line, then for a get
the bytes it announces. Every header carries `token`, the serving node's
pairing token, which only a node paired with it holds (`nodes.add`).
A refusal is `{"ok": false, "code": …, "error": …}`.

| Verb | Header | Answer |
|---|---|---|
| `objects.have` | `hashes` (at most 1024), `support` (optional) | `held`: the hashes this node keeps a present copy of; `partial`: for `support`, the bytes a cut put left, by hash |
| `objects.put` | `hash`, `size`, `offset`, `support`, `path`, then `size - offset` bytes | first `{ready, offset}`, then `{verified: true, location: {support, path}}`; or at once `{already: true, location}` |
| `objects.get` | `hash`, `offset` | `{size, offset, length}`, then `length` bytes |
| `objects.rendition` | `photo`, `rendition` (`thumb.1024`) | `{size, offset, length, hash}`, then `length` bytes: the rendition, made by this node from the original it holds (rendered into its thumbnail cache at the first ask, never ahead); `unknown` when it holds no original of the photo |

```text
→ {"op":"objects.put","token":"…","hash":"<64 hex>","size":24117248,"offset":0,
   "support":"uuid:9f1c…","path":"Helios Backup/2026/11/IMG_0042.CR3"}
← {"ok":true,"ready":true,"offset":0}
→ <24117248 bytes>
← {"ok":true,"verified":true,"location":{"support":"uuid:9f1c…","path":"Helios Backup/2026/11/IMG_0042.CR3"}}
```

**Where a put lands.** `support` must be one of the receiving node's own
volumes, plugged in, strongly identified, with a backup, archive or
scratch role (never a card). `path` is the copy's path on it, relative,
under `Helios Backup/` (the `Helios Backup/<path in library>` layout),
never in `Helios Backup/.helios-part/`, never under the library folder
nor a folder the node maps. The support must have room for the bytes
left, 64 MiB kept free. The bytes go to the part file
`Helios Backup/.helios-part/node-<hash>`, hashed with BLAKE3 as they
come. Complete, the part is read back and checked against `hash`: a
mismatch removes it (`code: mismatch`); a match places it without ever
replacing a file (`IMG_0042-1.CR3` when the name is taken by another
file) and records it in the receiver's vault as a present location and
a verified copy.

**Resuming.** A link cut during a put leaves the part with what came.
`objects.have` with `support` reports it in `partial`, and a put with
that `offset` sends only the rest (an offset below what the part holds
starts over from there; one above is refused).

**Refusals.** `unpaired` (wrong token), `support` (not this node's, not
plugged in, weakly identified), `read-only` (a card or a disk without a
backup, archive or scratch role), `path`, `map-dir`, `quota`, `limit`
(objects over 1 TiB, too many hashes), `busy` (the hash is being
received), `offset`, `mismatch`, `unknown` (a get of a hash the node
knows no present copy of: it serves only the originals and copies its
vault knows), `header` (a header line over 64 KiB or not JSON). A put of
a hash the node holds already is answered `already`, nothing written.
Every read and write on the socket times out after 60 s.

`helios_node_core::nodes::push(vault, remote, support, path, file)`
sends a file to a known node, resuming a cut put, and answers the copy it
verified (or held already); `nodes::fetch(vault, remote, hash, part)`
reads an object into a part file, resuming, and checks its hash.

## Sharing the library between nodes

Paired nodes of one library share its documents, before sync's change
log exists (`docs/design/sync.md`): the supports with their terms, the
copies verified by hash, the backup strategy rules and the photos each
node imported. They travel on the object socket, as one more verb:

| Verb | Header | Answer |
|---|---|---|
| `library.exchange` | `library_id`, `from` (the caller's vault id), `seen`, `acks`, `changes`, `certificates` | `library_id`, `vault_id`, `seen`, `acks`, `changes`, `certificates`, `more`, `refused` |

**The documents** (`helios_node_core::shared`), one per kind and key:

| Kind | Key | Value | Mirrors |
|---|---|---|---|
| `support` | volume id | the volume's terms (roles, class, off site…) and `owner`, the node it belongs to; never `mount` nor `free` | `storage/volumes` |
| `copy` | `<image>\t<volume>\t<path>` | `verified_at` (seconds) | `storage/verified` |
| `rule` | scope (`library`) | the strategy | `storage/strategies` |
| `photo` | `<image>\t<vault id>` | `image`, `name`, `size`, `partial`, `modified`, `node`, `support`, `path` (on the support), `thumb` (its thumbnail object's hash) | the Library |
| `field` | `<image>\t<field>` | the field's value (`null`: cleared); the fields are `rating`, `rejected`, `picked`, `labels`, `tags` (keywords), `title`, `description`, `creator`, `copyright` and `rotation`; `labels` and `tags` are add-wins sets, `{"orset": {element: {writer: [add, removed]}}}` | the photo's field, audited as `sync:<writer>` |
| `album` | a collection id | the collection (album, smart album, set or quick collection; `null`: deleted); beside the value, `members`, its images as an add-wins set | `library/collections` |
| `vfolder` | a folder's global key (`<vault id>:<local id>`; the root is `root`) | `parent` (its key), `name`, `position` (`null`: deleted) | the `vfolders` table |
| `vlink` | `<folder key>\t<image>` | `true` while linked (`null`: unlinked) | the `vfolder_photos` table |

Only library-wide data replicates: each kind is declared with what it
mirrors in `helios_vault::shared::REPLICATED`, and a test refuses one
whose table or namespace is node-local (`helios_vault::scope`).

Each change carries its write: `writer` (a vault id), `seq` (that
writer's counter, kept in the writer's vault), its time on the writer's
hybrid logical clock, `at` (ms) and `lc` (the logical counter; a change
without one reads as 0), `base` (the `writer` and `seq` of the write
it replaced on its node, `null` for a first write), and `sig`, its
writer's signature over the library id, the stamp, the kind and key and
the content's hash ("Signed writes" under the library's members;
`certificates` beside `changes` carries the writers' certificates). A
field's time is taken when it is edited, the others' when they are
published; a node's clock moves past every time it receives, so a write
made after seeing another is later. **The last writer wins**, by
`(at, lc, writer)`, so a tie goes to the greater vault id on every node. The sets merge instead: a
merge neither side held whole is written again as the merging node's. A remote write whose `base`
is not the write held here, from another writer and with another value,
was made without seeing it: a **conflict**, resolved by the same rule
and kept in `shared/conflicts` (the document, the winner and the loser,
each with writer, seq, time and value) for the Decisions panel.
`nodes.conflicts` lists them as decisions (`id`, `kind`, `key`, a
field's `photo` and `field`, its `group` such as `field:rating`, the
`winner` and the `other` side with their value, node, name and time,
and `default`: `winner`), leaving out one a later write made after its
winner settled. `nodes.conflicts.resolve` (`id`, `keep`: `winner`, the
default, or `other`) answers one: keeping the other side writes its
value again as a new write of this node, published at once, so it
replicates and settles the conflict on the other nodes.
`nodes.conflicts.accept` (`group`) keeps the winner of every decision of
a group. A remote write that wins is mirrored
into the storage document (the fields only this machine knows, its
`mount` and `free`, are kept) and journaled in `shared/journal`: what,
who wrote it, when, and through which link it came.

**The cursor** is a version vector, `seen`: for each writer, the highest
`seq` the vault has received. A node answers the documents above what
the caller's `seen` says of their writer, in `(writer, seq)` order,
40 KiB at a time (`more: true` when some are left); a document
superseded by another writer's is not sent, the newer one is. Before it
answers, and before a caller asks, a node publishes what changed in its
own storage documents, collections and Library since it last did, each
with its next `seq`. The fields are read incrementally, from the audit
rows above the last one published (`audit` in `shared/state`).

```text
→ {"op":"library.exchange","token":"…","library_id":"4be1…","from":"9a07…",
   "seen":{"9a07…":12},"changes":[],"certificates":{}}
← {"ok":true,"library_id":"4be1…","vault_id":"c3d2…","seen":{"c3d2…":40,"9a07…":12},
   "changes":[{"kind":"photo","key":"<64 hex>\tc3d2…","writer":"c3d2…","seq":38,"at":1764400000000,
     "value":{"image":"<64 hex>","name":"IMG_0042.CR3","node":"c3d2…","support":"uuid:9f1c…",
              "path":"Photos/2026/IMG_0042.CR3","thumb":"<64 hex>",…},"sig":"3045…"}],
   "certificates":{"c3d2…":"3082…"},"more":false,"refused":[]}
```

The caller then sends its own changes above the answer's `seen`, until
neither side has more.

**Tombstones.** A deleted document (`value: null`) and a set's removed
adds are kept until every member of the library has acknowledged them.
Each side sends `acks`, the version vectors it knows of the other
members (by vault id); with the other side's `seen`, each node keeps
every member's vector, raised by the greater counter. A tombstone whose
write every member's vector holds is collected: the document forgotten,
the set's removed adds dropped. A change a node has seen already (its
`seq` at or below `seen` for its writer) is never applied again. A
member taken out of the library writes no more: its changes are
refused, even relayed by another node, and an exchange with it is
refused (`code: removed`, the same refusal as for a member removed).
The members a tombstone waits for are the library's current members
(`nodes/members`, see "Joining the library once"), and this node; a
library of no membership yet (its nodes paired, none enrolled) waits
for every writer and every node whose vector it has heard of. A
relayed change that is refused is not counted in this node's `seen`,
so it is acknowledged by no one: it comes again once it can be taken. `nodes.library` counts the `tombstones`
held. `nodes.sync` (`id`) runs one exchange now; the
link watch runs one with each node it finds online. The watch is gentle:
it publishes every period, but exchanges with a node whose exchanges
brought nothing back off (twice the wait after each quiet one, up to 16
periods), and none starts while the machine's load is above 0.75 of
its CPUs.

**One library.** A vault mints its library id the first time
(`nodes.pairing` answers it with the vault id and token). Another node
joins it with `nodes.join` (`library_id`) before it has exchanged with
any node. An exchange between two library ids is refused (`code:
library`), both ways, and nothing is merged. `nodes.library` shows the
id, `seen` and the documents by kind.

**A photo on another node** becomes a photo of this Library. Its
location is the node's place, `helios-node:<vault id>/<support>/<path>`,
which no file of this machine has; it is `offline` on the node's support
(the support named `node:<vault id>` when the photo is on none), greyed
as for an unplugged disk. A `copy` on another node's support becomes
such a location too, when the photo is known here, so the strategy
counts it as it counts a copy on an unplugged backup disk.

**Thumbnails.** A node publishes a photo's thumbnail as an object
(`shared::publish_thumbnail`): `objects.get` serves it by its hash beside
the photos' copies. After an exchange, the caller fetches the
thumbnails of the node's photos it lacks into its thumbnail folder
(`<library>/.helios/thumbs/nodes/`), checked by hash, and keeps them:
the photos are still shown once the node is gone.

## The older form

A line without `"jsonrpc"` is the older protocol, answered as before:
`{"cmd": "state"}` answers `{"ok": true, …}` or `{"ok": false, "error":
…}`, and `{"cmd": "subscribe"}` turns the connection into a stream. The
`helios` CLI still sends it ([cli.md](cli.md)); it goes once every client
in the tree speaks JSON-RPC.

`{"cmd": "subscribe", "relay": {"run", "seq"}}` streams instead the
relayable facts of the node's application bus after that cursor
(`bus-contract`'s `Relay::resume`), for the desktop to take in on its
own bus (`Relay::ingest`). The first line is `{"ok": true, "relay":
true, "present", "next", "lost"}`: `present` the node's cursor now (a
reader starting from now skips what came before), `lost` `"restarted"`
for a cursor of another run (the node restarted: the reader reads its
state again, then the run's facts from its start), `"gap"` when the
facts after the cursor left the journal, else `null`. Then one
`{"relayed": {seq, kind, cause, text}}` per fact, `text` written by
the point's codec (JSON that a reader of another version reads,
unknown fields ignored), a later `{"lost": "gap", "next"}` if the
reader fell behind, and `{"heartbeat": seq}` when quiet.

Both streams name the fact kinds under their `helios.` prefix only for
a client that says it reads them so (`"prefixed": true`, which the
desktop sends from 0.93 on). Without it, as a desktop of 0.92 or before
asks, each `event` and `relayed` line names its kind as that release did
(`job.started`, not `helios.job.started`), and `prefix` is read in those
names. A `wait_event` on an old name waits for the kind under its new
one. The desktop maps the old names an older node writes to the new ones
as it reads them. Both go in 0.94 (`helios_core::legacy_kinds`).
