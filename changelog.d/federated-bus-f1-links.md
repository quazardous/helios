kind: added

Nodes link to each other by themselves: a node with a vault now serves the bus channel and dials it to every node it knows, keeps one link per pair, dials a node that went away again after a growing wait (1 s up to a minute), and closes every link when it stops. Progress facts about one job are merged and capped per link, with counts of what was held back in the inspect entity `bus_links`. `nodes.hello` lists the node's crossable bus points and their versions, kept on the peer's record by a ping.
