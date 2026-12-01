kind: added

Library conflicts become decisions: when two nodes changed the same thing apart (a photo's rating on the PC and on the NAS, an album, a stack's top), `nodes.conflicts` lists each with the two values, the node and time of each, and the winner the rule chose by default. `nodes.conflicts.resolve` keeps the winner or writes the other value again, which then replicates to every node; `nodes.conflicts.accept` keeps the winner for a whole group at once, such as every rating conflict.
