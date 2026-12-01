kind: changed

`helios-node-setup` now opens the node's `tls://` port in firewalld or ufw with `--enable` (local subnet by default, `--firewall lan|any|off`), and `--remove` takes back what it added, never the library. `--yes` and `--no-support` never ask, an empty library root is given to the service's user, a mount without ACLs gets a `chown` fix, and the enrolment commands are printed. A package upgrade restarts a running node.
