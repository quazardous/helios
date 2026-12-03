kind: fixed

A node no longer reads its whole catalogue every 30 seconds while nothing changes, nor rewrites its disks' records at every volume scan; on a NAS this kept the disks busy, so it never powered off when idle. The link watch now publishes only after the library was written to, logs each such round with its counts and duration, and shows it in the node's running jobs.
