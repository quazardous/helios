kind: added

A known node's addresses are now hints: it keeps a short list of the addresses it was reached at, the last that answered first. When another node links to this one from a new address, recognised by its pinned key, that address is added to the list; a ping tries the list in order and says which address answered. A node whose IP changed on the home network is found again without pairing it anew. A node recorded with one address gets it as its list at its next ping.
