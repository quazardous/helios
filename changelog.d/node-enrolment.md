kind: added

Enrolment by a one-time file: `helios-node --vault FILE enrol --out FILE [--valid 24h] [--uses 1]` (or `nodes.enrolment.create`) writes a private file with the node's name, vault id, addresses, certificate fingerprint and a one-time token, whose hash alone the node keeps. `nodes.add {"enrol": FILE}` checks the certificate against that fingerprint before sending the token, and the node joins the PC's library; a used, expired or mismatched file is refused with its reason. Each node gets a `listen` role option (`--listen`, `nodes.listen.set`).
