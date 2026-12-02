kind: changed

A node's photo tree is now the library's storage: a folder declared with `storage = true` (and its class and quota) is scanned and also takes the copies the node receives, at the same folders as on the sending machine, never over a file (` (2)` when the name holds other content). There is no backup folder and no backup or archive role any more, every copy counts the same; `helios-node-setup --storage DIR:CLASS[:QUOTA]` replaces `--support`, and old `[[supports]]` entries and roles still load as storage.
