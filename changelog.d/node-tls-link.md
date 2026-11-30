kind: added

Node link over TLS: `helios-node --listen tls://0.0.0.0:7443` (or `listen = "tls://…"` in its config) serves the link to paired nodes on one port, behind a self-signed certificate each vault mints once. `nodes.add` with a `tls://host:port` reach pins the certificate's SHA-256 fingerprint when the pairing token is accepted (or checks the one `nodes.pairing` gave), and a node presenting another certificate later is refused with both fingerprints. How a node is reached is now a transport driver chosen by the reach (`tls`, `ssh`, `local`).
