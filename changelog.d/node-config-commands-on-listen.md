kind: fixed

A node started from a config file (`helios-node --config`, or a library root) answers commands on its listen socket, as the docs show (`helios run library.scan.status --node /run/helios/node.sock`), and writes its rendezvous file; it also keeps where each photo is up to date (the volume scan) and no longer warns at every start that the backups' listener orders itself against a missing scan.
