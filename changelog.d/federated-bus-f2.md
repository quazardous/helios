kind: added

A node joins the library once. The library keeps its member nodes (each one's certificate and addresses) and shares them through the library exchange: a second computer that enrols the NAS joins the library the NAS belongs to, and the computers already in it learn the new one and link with it without being paired by hand (`nodes.members` lists them). Removing a member (`nodes.remove`) reaches every node: each one forgets it, with its link and grants, and refuses its exchanges and its later writes.
