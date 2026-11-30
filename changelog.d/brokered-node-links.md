kind: added

Backups reach a PC that does not listen: when a copy's target node cannot be dialed, a listening node it calls in at (a NAS, `nodes.listen.set`) brokers the link. The target opens a short-lived listener of its own and the copy goes there directly, over TLS with the certificate pinned at pairing; when that dial fails (NAT, a firewall), the copy goes through the listening node's live relay, which stores nothing. Each copy records the route it took (direct, brokered or relay), shown on the node in `nodes.list`; a refused link gives its reason.
