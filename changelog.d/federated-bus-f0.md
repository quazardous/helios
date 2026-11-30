kind: added

Nodes can share bus facts: a fact kind declared `crossable` (off by default, separate from `relayable`, which stays between the processes of one machine) crosses to a linked node over a new bus channel of the node link, beside its control and object channels, over the local, SSH and TLS drivers. A fact taken in carries the origin `node:<vault id>`, set by the link from the node it paired with, never by the peer; a node not paired both ways is refused the channel. No Helios fact is crossable yet.
