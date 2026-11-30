kind: added

Paired nodes of one library now replicate the person's marks and collections: ratings, picks, rejects, colour labels, keywords and albums travel between nodes, last writer per field (a tie goes to the same node everywhere), only the changes since each node's last exchange. Losing a node loses none of them. Concurrent edits of the same field are kept as conflicts for a later review. Replication backs off while nothing changes and waits while the machine is busy.
