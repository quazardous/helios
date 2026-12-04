kind: changed

An idle node no longer rescans every photo location every five minutes, which kept a NAS's disks too busy to power off: the full pass now runs at start and once a day, a volume plugged in or out rescans that volume only, and a watched photo folder is rescanned a few seconds after its files change (hourly when it cannot be watched). Each scan logs its scope and count.
