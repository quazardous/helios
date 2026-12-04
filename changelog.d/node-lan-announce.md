kind: added

A node with a TLS port announces itself on the LAN (mDNS `_helios._tcp`, carrying only its id and key fingerprint), and a node hearing a known node's announce, matched by its pinned key, adds its address to that node's addresses, so a node whose IP changed is found again in seconds. Unknown nodes are ignored and pairing is unchanged. `[lan] discovery = false` in the config, or `HELIOS_LAN_DISCOVERY=off`, turns it off.
