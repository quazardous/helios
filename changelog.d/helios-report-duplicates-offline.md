kind: added

`helios report duplicates` lists the exact duplicates within this node (`--local`) and across nodes (`--cross`), each file with its node, volume and path and the copy the library reads, with the bytes the local extra copies take and the renamed pairs; `helios report offline` lists the photos this node cannot read, grouped by why (a volume unplugged, a node offline, a file missing, a photo only on another node). Both read the new `library.duplicates` and `library.offline` commands; a local duplicate or a missing file exits 1.
