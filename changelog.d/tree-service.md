kind: changed

Explore's Physical tab shows the folders at once: the node builds the folders tree once, in the background, for every view, and keeps it current as the library changes. Counting the folders takes about 30 ms instead of 2 s on a library of 10,000 photos, and a node going online or offline no longer recounts them.
