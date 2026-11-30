kind: added

A linked node's jobs show on this one: an import or a backup running on the NAS appears in the PC's jobs centre and in its Activity, its title followed by the node's name (`Import 300 photos (NAS)`), read-only (it is cancelled on its own node). Its progress crosses merged, at most 100 updates a second per link. The file a job is on, its log, the items it failed on and its error text are private: they reach only a node granted private data (`nodes.grant.set`), the rest of the job crossing without them.
