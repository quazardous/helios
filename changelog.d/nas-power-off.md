kind: added

A NAS that powers itself off when idle and the headless node now work together: `helios-node status --busy` (or the `[power] busy_flag` file) tells its power-off script to wait while the node works, an idle node writes nothing to its vault, and a node stopped by SIGTERM or a poweroff tells the other nodes it is going away, which show it as asleep instead of lost.
