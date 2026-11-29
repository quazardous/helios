kind: added

A node can link to another one, on this machine or on a NAS over SSH: `nodes.add` pairs with it once (its pairing token, its vault id recorded), `nodes.list` shows it even offline, `nodes.ping` says whether it is online, and `nodes.remove` forgets it. SSH uses the user's own config, keys and agent; Helios never keeps a password or a key.
