kind: changed

A headless node's folder scan no longer reads again what it left out: a skipped exact duplicate, or the source of a file it copied into the library, is known by its size, modification time and hash on the next scan. Declared folders are now watched (`[scan] watch`, on by default): a new or changed file is imported once it has settled. `[scan] every = "off"` turns the schedule off, and `--scan-every` and `--scan-watch` set both, for a NAS fed only by Helios. A scan leaves one import-history record per folder, not one per worker.
