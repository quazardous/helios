kind: fixed

Paired nodes of one library: a virtual folder made just after another was deleted no longer takes over the deleted folder's place on the other nodes (it could receive photos meant for the deleted one). A mark now wins by when it was made, not by when its node next exchanged: each node keeps a hybrid logical clock, so a later edit wins even when it travels first. Deletions and removals are forgotten once every node of the library has seen them, instead of piling up, and a node taken out of the library can no longer bring anything back.
