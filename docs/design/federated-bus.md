# The local bus and a federated bus across nodes

Status: **analysis, not decided** (2026-11-29). It asks whether the bus
should reach across Helios nodes (a laptop, a desktop PC, a headless NAS,
all in one library), what may cross, what never does, and how. It
describes the code on `next` and the node-to-node work in review as of
that date. The recommendation and the questions for the owner are at the
end; the ROADMAP records a decision once the owner settles them.

Related notes: [architecture.md](../architecture.md) (four kinds of
communication; "Data: not on the bus"),
[node-client-split.md](node-client-split.md) (what runs on a node; the
relay carries jobs only), [node-protocol-research.md](node-protocol-research.md)
(the node protocol, versioning, auth), [sync.md](sync.md) (replicas,
change log, merges), [network-backup.md](network-backup.md) (nodes and
supports, the NAS node, the transport drivers), [hooks.md](hooks.md)
("not on the bus = does not exist"), [bus-tiers.md](bus-tiers.md) (each
point's tier; only domain and node points cross).

## 1. In short

- **The bus stays local.** It is a process's orchestration: facts in the
  past tense, requests to the owner of a state, listeners in a declared
  order. A federated bus does not make the network look local.
- **A narrow crossing between nodes is worth having.** Facts first
  (read-only: Activity, jobs, decisions and health of every node of the
  library), then a short, declared list of addressed requests (cancel a
  job, answer a decision, start a backup now) under per-node grants.
- **State and bytes keep their own channels.** The library exchange (and
  later sync's change log) carries state; the object socket carries
  bytes; the control channel carries the link's own handshake. The
  federated bus only tells a node *that* something changed, so it reads
  again or exchanges sooner.
- **Many nodes from the start.** Facts and requests go one hop, over
  direct links between the nodes that see each other. State reaches a
  node that is not linked through any node in between, because the
  exchange is transitive by version vectors. A node joins the library
  once; it does not pair with every other node by hand.
- **A catalogue write is always local, then exchanged.** Two GUI nodes
  editing the same photo while apart is sync's merge problem, solved by
  its rules, never by a remote request.

## 2. What exists

### The bus inside a process

- `helios-core::bus` ("orchestration, never data"): each fact kind is
  declared once in a contract table (`FactDecl`), journaled in a ring,
  and is an event point of the application's bus (`bus-contract`).
- Points are named `<crate>.<subject>.<moment>`, the prefix naming the
  crate that declares them (`helios.job.finished`, `stack.window.closed`);
  a crate never declares under another's prefix (the `bus-contract`
  README, "Naming points").
- Requests are addressed to the owner of a state and answered (accepted
  or refused); data stays on the edges of the graph and in buffers
  (architecture.md).

### The crossing between processes

`bus-contract-crossing` (0.2) is the contract for what crosses a process
boundary. `bus-bridge` (0.2) is its reference transport. Together they
already give most of what a federated bus needs:

| Property | Where |
|---|---|
| Opt-in per point: only points declared with the `relayable` facet and a codec cross; `FactDecl::relayable()` in Helios | crossing, `relayable` |
| Facts served from a cursor (journal run and number); a gap or a restart is reported (`Lost::Gap`, `Lost::Restarted`), never skipped | crossing, `Relay::resume` |
| Facts taken in are not served again: two relays do not echo | crossing, `Relay::ingest` |
| Asks answered across processes: fail-closed, a deadline counted on each side, "no answer is a no", answered once per (run, number) | crossing, `Relay::answer`, `far_listener` |
| Authorities shown everything that crosses in, before decoding; one refusal refuses | crossing, `Relay::add_authority` |
| Origin set by the link's configuration, never by the peer; an `agent` field for an agent's session | crossing and journal, `Origin` |
| Point versions; a version mismatch is refused; codecs accept unknown fields | crossing, `IngestError::Version` |
| Reconnection from the receiver's cursor, back-pressure (`max_in_flight`, `Saturated`), receipts | bus-bridge, `Endpoint` |
| Peer check: the peer's user id from the kernel (`SO_PEERCRED`), default same user | bus-bridge, `PeerPolicy` |
| Transports: in-process and Unix socket, one wire format; a transport is any byte stream (`Stream`, `Dial`, `Accept`) | bus-bridge, `transport` |

### How Helios uses it today

- `helios-node` serves its relayable facts over bus-bridge on a Unix
  socket next to its inspect socket (`crates/helios-node/src/bridge.rs`).
  The desktop's end is receive-only.
- The desktop follows a node with `--node` (`crates/helios-gui/src/relay.rs`):
  jobs through the inspect endpoint (`describe jobs`, then `subscribe`),
  Cancel through the control endpoint, and the relayable facts through
  bus-bridge, ingested with origin `relayed:<name>`. A hole says
  `helios.node.resync`.
- Relayable today: decisions (`answered`, `waiting`), export `written`, a
  library fact, the node's job facts (`helios-node-core`).
- One machine, one user: the peer check is "same user", the sockets are
  local.

### The node-to-node work in review

Five pull requests build the first links between nodes, none of them on
the bus:

| Channel | What it carries | Auth |
|---|---|---|
| Control (`nodes.*`) | known nodes kept in the vault, `nodes.add` with a pairing token, `nodes.ping`, `nodes.hello`; from the network only `nodes.hello` is answered | pairing token, then the vault id checked |
| Objects (`objects.have/put/get`) | photo bytes to a backup support and back, resumable, hashed with BLAKE3 | pairing token in each header |
| Transport trait (`local`, `ssh`, `tls`) | one stream per channel (`Control`, `Objects`); TLS on one port, the channel named in the first line | TLS certificate pinned at pairing |
| `library.exchange` | shared documents (supports, copies, rules, photo records), last writer per key, version vectors, journaled | the same token, a library id |
| Remote use | presence follows the link; thumbnails fetched; originals on demand | as above |

So the parts exist on both sides: a crossing contract that is careful
about meaning, and a node link that is careful about trust. They are not
joined yet.

## 3. Responsibilities and limits

### Only on the local bus

- **Interface and view state**: selection, focus, hover, open panels,
  the viewport, gestures, drag and drop, undo groups in progress. These
  belong to a client (node-client-split.md, "client" bucket).
- **Engine-rate facts**: a tile rendered, a preview step, a cursor
  sample, cache hits. They are `fact_only()` already and never cross.
- **Alter and collect points**: a listener that changes a value in
  place, or a collection gathered from listeners, only makes sense
  inside one order of listeners. The crossing contract refuses them.
- **Anything whose meaning is a local handle**: a buffer handle, a
  window id, a file descriptor, a GPU allocation.

### What may cross between nodes

- **Facts marked crossable**: a job started, progressed (coalesced),
  finished; a decision waiting or answered; a backup copy verified; a
  health check result; a node's support plugged or unplugged; "shared
  documents changed" (to exchange sooner). Each is small, in the past
  tense, and safe to miss: a receiver that missed some reads the state
  again.
- **Addressed requests marked crossable**, to one named node, on a short
  declared list: `helios.job.cancel`, `helios.decision.answer`,
  `helios.backup.run_now`, `helios.health.run`, `helios.import.scan_now`.
  Each one is an action of that node (its jobs, its devices, its
  queue), not a write to the catalogue.
- **Subscriptions**: a node asks another for the crossable facts of
  some kinds, from its cursor. It is how bus-bridge works already.

### What never crosses

- **Pixel and file data.** Bytes go on the object channel. The bus
  carries at most a reference (a hash), as on one machine.
- **High-rate events.** Over a few per second per kind: coalesced on the
  sending side (the latest progress of a job) or kept local.
- **Catalogue state as events.** A rating, a tag, a version, a location
  travel in the library exchange (sync's change log later), whose
  merges converge whatever the order. A fact "rating changed" may cross
  as a notification; it is never applied as the write.
- **Private data without a grant.** Paths, people, places, accounts and
  album names follow the private-data rules of the agents (docs/gui.md,
  "Private data"): a crossable fact carrying them is redacted for a node
  without the grant, as the journal redacts a private command's
  arguments.
- **Secrets**: tokens, keys, the pairing identity (`nodes/self`,
  `nodes/secrets`) never cross, on any channel.

### The existing channels

| Channel | Absorbed by the federated bus? | Why |
|---|---|---|
| Control (`nodes.hello`, `nodes.ping`, pairing) | **No, kept separate** | It authenticates the link the bus would run on. A bus cannot check its own link; the handshake stays below it. |
| Objects | **No, kept separate** | Bytes, large and long. On a shared stream they would block every fact behind them (Erlang's head-of-line lesson, section 5). |
| `library.exchange`, then sync's change log | **No, kept separate**; the bus only triggers it | State with merge rules, durable, transitive through other nodes. The bus is lossy by design: its facts leave the window. A fact `helios.shared.changed` can start an exchange now instead of at the next 30 s round. |
| The desktop's job relay (inspect `subscribe`, `job.cancel` on control) | **Yes, over time** | Jobs are already relayable facts. Cancel becomes the crossable request `helios.job.cancel`. One path instead of two. |

## 4. Semantics across nodes

### Addressing

- **Point ids do not change.** A fact from the NAS is still
  `helios.job.finished`, declared once by its crate. Putting the node in
  the id (`nas.helios.job.finished`, MQTT's remote prefix) would mean
  declaring every point once per node, against the contract table and
  the crate-prefix rule.
- **The node is in the origin.** A fact taken in carries
  `Origin::process("node:<vault id>")`, set by the link, never by the
  peer. A listener that cares filters by origin; the Activity groups by
  it. The user sees the node's name, which the known-nodes list maps
  from the vault id.
- **Requests have an explicit route.** An ask goes to one node: the
  asking side registers a far listener on the point for that node
  (`Endpoint::listen_far(point, "node:<vault id>", deadline)`). There is
  no broadcast request and no "whichever node answers".
- **One hop.** A request reaches only a node this node has a live link
  to. A node not linked answers "not reachable from here", at once.

### Delivery and ordering

- **Facts**: in order per origin node, at least once inside the sender's
  journal window, deduplicated by (run, number). No order across nodes:
  the NAS's facts and the desktop's interleave by arrival. A gap or a
  restart says `helios.node.resync` and the receiver reads the state
  again. This is what the relay does today.
- **Requests**: run at most once (answered once per run and number), or
  refused. An answer that did not come in time is a refusal on both
  sides. A request whose effect must not happen twice after the asker
  restarts carries an idempotency key, as node-protocol-research.md 6.4
  says for writes.

### Offline and partitions

- **Facts are not queued for an absent node.** The sender keeps its
  journal window; a node back later resumes from its cursor or resyncs.
  The laptop away for two weeks reads the NAS's state when it returns,
  not two weeks of facts.
- **Requests to an absent node are refused**, at once ("NAS: offline,
  last seen 3 h ago"). The bus never holds an intent for later.
- **Intents that must survive go elsewhere**: a job on the node itself,
  a write to the local replica that the exchange carries later, or a
  line in the Decisions panel. That is where durability already lives.
- **Expiry is the deadline.** An ask past its deadline is refused,
  whatever the far side did after. A long action is a job: the request
  starts it and answers at once with the job's id; its progress comes as
  facts.

### Deadlines, cancellation, back-pressure

- Every crossable request declares a deadline (seconds, not minutes);
  the crossing contract counts it on each side, so clocks are never
  compared.
- Cancelling an ask is giving up on it: the asker holds it refused. To
  stop work that started, cancel the job it started.
- Back-pressure is bus-bridge's `max_in_flight` per flow, reported as
  `Saturated`. On top of it: progress facts coalesced on the sending
  side, a budget of facts per link per second, and the objects on their
  own stream so a large copy never delays a fact.

### Security

- **Who may link**: a node of the same library, its certificate pinned
  (the TLS driver), its vault id checked (the control channel). The
  bus-bridge peer check by user id means nothing between machines; the
  link needs a new peer identity, "this pinned node", given by the
  transport (`PeerIdentity` is non-exhaustive, so this is an addition
  to bus-bridge).
- **Facts**: a linked node gets the crossable facts, private ones
  redacted unless the library grants it private data.
- **Requests**: refused by default. Each node keeps a grant table, a
  library document: for each other node, the request points it may ask.
  An authority on the link (`Relay::add_authority`) reads the table
  before anything is decoded or run.
- **Agents on another node**: an agent on the laptop asks through the
  laptop's node. The laptop checks the agent's own grants first (as for
  any agent today); the NAS checks the laptop's grant, which is the
  ceiling. The NAS cannot trust an agent name written by the laptop; it
  records it as "said by node laptop", in the origin's `agent` field.
- **Audit**: every request crossing in or out is journaled on both
  sides (point, node, agent as said, verdict, time), with private
  arguments redacted as today. Facts are not audited one by one; the
  link's ups, downs, gaps and refusals are.

### Versioning between builds

- Each point carries its version; a mismatch is refused
  (`IngestError::Version`), and codecs accept fields they do not know.
- `nodes.hello` exchanges each side's build and the list of crossable
  points with their versions, so the GUI can say "NAS runs an older
  Helios: its health checks are not shown" instead of failing in
  silence.
- Facts are tolerant (a missing field is filled); requests are strict (a
  request the far side does not know at that version is refused before
  it runs). Library state is stricter still: the exchange refuses a
  peer whose document schema it cannot read, since a wrong merge loses
  data (Akka's warning on mixed configurations, section 5).

## 5. Many nodes

The owner asked that the design hold for many nodes from the start
(2026-11-29). The case: a laptop and a desktop PC, both GUI nodes, and a
NAS, headless, in one library. The laptop is often away.

### Topology

| Shape | For | Against |
|---|---|---|
| **Full mesh**: each node links to each node it can reach | no single point of failure; one hop; each link is a pair with its own trust | n(n−1)/2 links; a node behind NAT is reached by nobody |
| **Hub**: everything through the NAS | the NAS is always on; one place to look | the NAS down blinds every node; two GUI nodes side by side on a train cannot see each other; the hub must forward requests |
| **Any node relays**: facts and requests forwarded hop by hop | reaches nodes without a direct link | loops (MQTT bridges warn about them), duplicates, a TTL, and trust that has to travel along the path |

For an owner's library, n is small (2 to 6 nodes): a mesh is 1 to 15
links, which Erlang's experience says is fine (its full mesh becomes a
problem in the hundreds, see section 6). **Recommendation: a mesh of
direct links among the nodes that see each other, one hop for facts and
requests, and a transitive path for state.** A node behind NAT or away
is reached through a mesh VPN (sync.md: Tailscale or the like), not
through forwarding of our own.

### Reaching a node that is not linked

- **State** gets there anyway. The library exchange carries documents by
  writer and counter, and a node forwards what it received from others:
  the laptop's ratings reach the desktop through the NAS while the
  laptop is away. This is how Syncthing's version vectors and CRDT sync
  work with many peers.
- **Facts** do not travel further than one hop. The crossing contract
  already guarantees that (entries taken in are not served again). What
  a far node did is learned from its state when the exchange brings it.
- **Requests** do not hop. A later option, if needed: an explicit route
  through a hub, each hop applying its own grant (NATS leaf nodes'
  per-account imports and exports). Not proposed now.

### Pairing many nodes

- **Pair each pair** (today's `nodes.add` with a token): with three nodes,
  three pairings; with five, ten. Tedious, and a new node needs every
  other node's consent.
- **Join once and trust the library**: a new node pairs with any member
  (token, pinned certificate); the member adds it to the library's
  **membership**, a shared document listing each node's vault id, name,
  reach and certificate fingerprint, signed by who added it. Every member
  then accepts a link from it with that pin. Removing a node from the
  membership revokes it everywhere it reaches. This is Syncthing's
  introducer, made explicit and limited to one library.
- **Recommendation: join once**, with the membership as a library
  document and the grants beside it. Pairing a pair by hand stays for a
  node outside the library (none today).

### What a GUI node shows of the others

| Of the headless NAS | Of the other GUI node |
|---|---|
| its jobs and their progress, its Activity | its jobs (an export running on the desktop) |
| its supports, free space, health checks, decisions waiting | that it is online and which build it runs |
| its photos, through the shared library | its photos, through the shared library |
| steering: cancel a job, start a backup or a scan, answer a decision | steering: cancel its jobs only |
| never: its config file or secrets | never: its windows, selection, open photo, workspace or undo |

A GUI node's interface state is client state and stays local. "Show what
the desktop is editing" or "open this photo on the desktop" would be new
features with their own design, not a consequence of the bus.

### Two GUI nodes edit the same photo while apart

Not the bus's problem. Each writes to its own replica; the exchange
merges by sync.md section 5: a rating or a title by last writer (hybrid
logical clock), the replaced value kept in the history; tags and labels
as add-wins sets; two edits of the same photo as two versions, never
merged. The bus only says, when the nodes meet, that the shared library
changed, so the grid redraws. This is also why a catalogue write never
goes as a remote request: an edit made while apart cannot wait for a
link.

## 6. Prior art

### Messaging and IPC

- **D-Bus** federates the processes of one machine (a system bus and a
  session bus per login). It refuses the network: the spec says it is
  "intended for potentially high-resolution same-machine IPC, not
  primarily for Internet IPC", and its revision 0.33 deprecates TCP on
  Unix and non-local TCP everywhere. Lesson: a local bus's assumptions
  (cheap calls, a trusted peer read from the kernel) do not survive the
  network; that is our "the bus stays local".
  <https://dbus.freedesktop.org/doc/dbus-specification.html>
- **NATS** federates subjects (a dot hierarchy, wildcards). Core NATS
  delivers at most once, only to who is connected; JetStream adds
  streams and consumers for at least once and replay. **Leaf nodes** dial
  out to a hub, forward only the subjects with interest on the other side,
  bind to an account so that only its imports and exports cross, and
  compose into trees, not only one hub. Lessons: interest-based
  forwarding (send only kinds someone subscribed to), the account as the
  trust boundary, durability as a separate layer from the bus.
  <https://docs.nats.io/running-a-nats-service/configuration/leafnodes>,
  <https://docs.nats.io/nats-concepts/jetstream>,
  <https://docs.nats.io/nats-concepts/subjects>
- **MQTT bridges** (in the Eclipse reference broker) map topics in, out or both, rewriting a
  local and a remote prefix, and queue messages for a disconnected
  persistent session up to a limit. The manual warns that topics mapped
  both ways can loop, each broker forwarding the other's messages.
  Lessons: prefix rewriting is fragile across many brokers; loops are
  the price of forwarding; a bounded queue still loses. Our one-hop
  rule and the origin field avoid both.
  <https://mosquitto.org/man/mosquitto-conf-5.html>
- **ZeroMQ** gives patterns, not a bus. Its guide defines reliability by
  the failures handled; Lazy Pirate retries a request after a timeout
  and gives up; a queue that overflows discards; pub-sub gives no
  feedback, so a subscriber asks for what it missed out of band; the
  Titanic pattern adds disk to get disconnected reliability. Lessons:
  "no answer in time is a refusal" and "resync from state" are the
  honest primitives; durability is a separate service.
  <https://zguide.zeromq.org/docs/chapter4/>

### Distributed runtimes

- **Erlang/OTP distribution** federates processes: send to a pid
  anywhere. Nodes connect lazily and transitively into a full mesh; the
  cookie guards against accidents and is not meant to be
  cryptographically secure, traffic is clear unless TLS distribution is
  set, and a node reachable without TLS may give an attacker full access
  to the cluster. Hidden nodes and `-connect_all false` exist
  because transitivity is not always wanted. Partisan (USENIX ATC 2019)
  shows the full mesh's O(n²) connections and the head-of-line blocking
  of one TCP connection carrying control and application traffic.
  Lessons: no transitive trust by default; separate streams for bulk and
  control; one connection per pair is fine at our scale.
  <https://www.erlang.org/doc/system/distributed.html>,
  <https://arxiv.org/abs/1802.02652>
- **Akka Cluster and location transparency.** Akka is "designed to work
  in a distributed setting" and optimises from remote to local, but its
  own docs list the limits: messages must be serialisable, delivery over
  a network is slow and loss more likely. A member unreachable stops the
  leader's duties until it is downed (a split brain resolver); nodes
  with different settings "may lead to data loss or data corruption".
  **Waldo, Wyant, Wollrath and Kendall, "A Note on Distributed
  Computing"** (Sun Labs, 1994) argue that local and remote calls must
  not be unified: latency, memory access, partial failure and
  concurrency differ in kind. Lesson: a crossing request must look
  remote in the API (a deadline, a refusal, an origin), as the crossing
  contract already makes it.
  <https://doc.akka.io/libraries/akka-core/current/general/remoting.html>,
  <https://doc.akka.io/libraries/akka-core/current/typed/cluster.html>,
  <https://waldo.scholars.harvard.edu/publications/note-distributed-computing>
- **ROS 2 and DDS domains** federate every node on a subnet by multicast
  discovery, partitioned by a domain id; `ROS_AUTOMATIC_DISCOVERY_RANGE`
  narrows it to localhost or static peers, and the community discusses
  making localhost the default because unconfigured DDS floods networks.
  Lesson: open discovery by default is a mistake; explicit peers are
  the safe default.
  <https://docs.ros.org/en/jazzy/Concepts/Intermediate/About-Domain-ID.html>,
  <https://discourse.openrobotics.org/t/proposal-restrict-dds-to-localhost-by-default/36018>

### Sync and local-first

- **Syncthing** federates folders among many devices, with no bus. Each
  file's version is "a version vector describing the updates performed
  to a file by all members in the cluster", so a device's index holds
  what it learned from others. Relays only forward end-to-end encrypted
  traffic. The **introducer** lets one trusted device add the devices it
  shares a folder with, and introducers of introducers too. Lessons:
  state syncs transitively with many peers; joining once through a
  trusted member scales, but trust must stay scoped (to a folder there,
  to a library here) and revocation must propagate.
  <https://docs.syncthing.net/specs/bep-v1.html>,
  <https://docs.syncthing.net/users/introducer.html>,
  <https://docs.syncthing.net/users/relaying.html>
- **Home Assistant's websocket API** federates nothing between instances;
  one client talks to one instance: an access token first, then
  numbered commands, `subscribe_events` by type, `call_service`,
  `unsubscribe_events` by id. Lesson: a small, explicit remote surface
  (subscribe, call, by id, after auth) is enough for a rich UI.
  <https://contributors.home-assistant.io/core/internals/websocket-api/>
- **Local-first and CRDTs.** Ink & Switch's essay asks for no spinners,
  work across devices, an optional network; CRDTs merge concurrent
  changes, any channel can carry them (a server, peer to peer, a USB
  stick), and a server becomes a "cloud peer", not the source of truth.
  Automerge-repo syncs with many peers through network adapters, point to
  point. ElectricSQL syncs the read path only; writes go through the
  application's own API. Lessons: replicate state with merges, not
  commands; a NAS is a peer that is always on; reads and writes may take
  different paths.
  <https://www.inkandswitch.com/essay/local-first/>,
  <https://automerge.org/docs/reference/repositories/networking/>,
  <https://electric.ax/docs/guides/writes>

### Photo catalogues across machines

- **Lightroom Classic** refuses a catalogue on a network drive, and syncs
  only one catalogue with Adobe's cloud, through smart previews in synced
  collections; two Classic installs cannot sync their catalogues.
  <https://helpx.adobe.com/lightroom-classic/kb/sync-faq.html>
- **Capture One** lets several users open a locked catalogue read-only,
  one user edit it, and does not support working off a NAS; real-time
  multi-user sessions came in 2026, LAN only.
  <https://support.captureone.com/hc/en-us/articles/360002518297>,
  <https://petapixel.com/2026/06/25/capture-one-adds-real-time-multi-user-sessions-for-studio-pros/>
- **digiKam** can put its database on a MySQL or MariaDB server, but its
  docs recommend one database per machine; bug reports tell of
  collections lost from two computers on one database.
  <https://userbase.kde.org/Digikam/Manage_Photos_from_Multiple_digiKam_Installations>,
  <https://bugs.kde.org/show_bug.cgi?id=310106>

Lessons from the catalogues: a shared database or file across machines
corrupts or locks; what users get is one owner per catalogue plus a
cloud or a manual copy. No photo application offers several machines
that see and steer each other. That is the opening; the replicas of
sync.md are the ground for it, not a shared bus.

## 7. Opportunity study

Three options. All keep the control, object and exchange channels.

### (0) No federation: dedicated channels only

Every need gets its channel: `nodes.*` verbs for a remote node's jobs,
health and decisions, polled or subscribed one by one.

- **User value**: the NAS's photos and copies (the exchange) and its
  bytes (objects). Activity across nodes and steering need a verb each.
- **Cost**: low at first, growing with every feature (a verb, its
  schema, its poller, its UI).
- **Risks**: small surface; many small protocols to version; facts the
  bus already has are rebuilt by hand ("not on the bus = does not
  exist" breaks at the node boundary).
- **Unlocks or blocks**: blocks Activity across nodes and agents that
  watch another node, unless each is built twice.

### (1) A minimal relay: facts only, read-only

The node link gets a third channel, `Bus`, beside `Control` and
`Objects`, over the same transport drivers (TLS, SSH, local). On it a
bus-bridge endpoint per linked node serves the facts marked crossable
and takes in the peer's, with the origin `node:<vault id>`. Nothing is
asked.

- **User value**: Activity, the jobs centre, decisions waiting and
  health of every node in one place; a backup running on the NAS seen
  from the laptop; notifications for any node's job; the shared library
  redraws as soon as the NAS changed it; an agent on the PC can watch
  the NAS's facts with the tools it already has.
- **Cost**: small to medium. bus-bridge needs a stream transport over
  `link::Transport` and a "pinned node" peer identity; Helios needs a
  `crossable` mark distinct from today's `relayable` (so a fact relayed
  between processes of one machine is not sent to the network by
  accident), redaction of private fields, coalescing of progress facts,
  and the desktop's relay folded onto it.
- **Risks**: a read-only surface; a private-data leak if a crossable
  fact carries a path (redaction, tested per kind); version skew shown
  as missing facts (named by `hello`).
- **Unlocks or blocks**: unlocks (2) with no rework; blocks nothing.

### (2) A full federated bus: facts plus addressed requests

(1), plus crossable request points answered by the named node, under
grants.

- **User value**: steer the NAS from the PC (cancel, start a backup or
  a scan, answer a decision), one Cancel path for every node's jobs, an
  agent on the laptop that starts a scan on the NAS within its grant.
- **Cost**: medium on top of (1): the grant table and its page, the
  authority, the audit on both sides, deadlines per point, idempotency
  keys, tests of refusal (offline, no grant, wrong version, past
  deadline).
- **Risks**: the attack surface grows with each request point; a
  generic "call anything remotely" would be the Erlang mistake (full
  access to whoever links). Debugging crosses machines: the audit and
  the origin must make a refusal obvious from either side.
- **Unlocks or blocks**: a NAS that is fully operable from any GUI node
  without a remote desktop. If taken as "all requests cross", it blocks
  the clean separation of state and orchestration; taken as a declared
  list, it blocks nothing.

### Recommendation: (1), then a narrow (2)

A staged plan, each stage small and tested headless with nodes in one
process, then two `helios-node` processes over the TLS driver:

1. **F0, prerequisites.** The node link, objects and transports merged
   (in review). The `crossable` facet and the rule that `relayable`
   stays process-only. A `Bus` channel on the transport trait.
2. **F1, facts between nodes.** bus-bridge over a node stream with a
   pinned-node identity; one endpoint per linked node; origin by vault
   id; private fields redacted; progress coalesced; `hello` lists the
   crossable points. The jobs centre and Activity show every node.
3. **F2, membership.** Join the library once; the membership document
   with pins; revocation; links opened to every member seen.
4. **F3, the first requests.** `helios.job.cancel` and
   `helios.decision.answer`, with the grant table (default: none),
   deadlines, audit on both sides. The desktop's inspect-based job relay
   retired.
5. **F4, more requests on demand.** `backup.run_now`, `health.run`,
   `import.scan_now`, each its own small change with its grant and test.

Not planned: multi-hop facts or requests, catalogue writes as requests,
a generic remote call, our own relay server.

## 8. Decision table

| Question | Options | Recommended |
|---|---|---|
| Federate the bus at all? | (0) none, (1) facts, (2) facts and requests | (1) now, a narrow (2) after |
| What a crossing point is | reuse `relayable`; a separate `crossable` mark | a separate mark, default off |
| Addressing | node in the point id; node in the origin, explicit route for requests | origin plus explicit route |
| Topology | mesh, hub, any node relays | mesh of direct links, one hop; state transitive |
| A node not linked | forward facts and requests; refuse and rely on state | refuse; state reaches it by the exchange |
| Pairing | each pair; join the library once | join once, membership document |
| Offline requests | queue; refuse | refuse; durable intents are jobs, replica writes or decisions |
| Requests allowed | any; a declared list under grants | a declared list, default none |
| Catalogue writes | remote requests; local write then exchange | local write then exchange |
| Private data | crosses; redacted without a grant | redacted without a grant |
| Version skew | refuse the link; refuse per point and show it | per point, shown in the GUI |
| Control, objects, exchange | absorb into the bus; keep | keep; the bus absorbs the job relay only |

## 9. Questions for the owner

1. **Go for (1), facts between nodes**, as the next node slice after the
   link work in review? Or stay at (0) until a user need shows?
2. **Steering the NAS from a GUI node** (cancel, start a backup, answer
   a decision): wanted soon (F3), or later?
3. **Trust inside a library**: join once and trust every member
   (recommended), or confirm each new node on each existing node?
4. **Private data between your own nodes**: should nodes of one library
   see each other's paths, places and people by default (they are your
   machines), or only with a grant per node?
5. **Agents on another node**: may an agent on the laptop act on the NAS
   at all, within the laptop's grant (recommended), or only on its own
   node?
6. **The other GUI node**: is "its jobs and that it is online" enough,
   or do you want to see what the other GUI node is doing (the photo it
   has open), a feature of its own?
