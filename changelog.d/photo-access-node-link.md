kind: changed

A photo held on several nodes opens from any of them: when the first node holding its original is offline, or its link is cut during the fetch, the original comes from the next node that holds it, instead of failing. The photo-access layer now reaches other nodes, serving a photo's small thumbnail from the node that published it, and the desktop opens a photo from another node through it. During a node's first library exchange, its photos' thumbnails arrive between the exchange's rounds, so the Library fills while the exchange runs instead of only after it ends.
