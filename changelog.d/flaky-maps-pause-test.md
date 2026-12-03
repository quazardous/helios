kind: internal

The Activity focus test of the image map's Pause and Resume waits for the work's pauser as well as the promise: the node writes the promise first and runs the pauser just after, on its own thread, so checking the pauser right after the promise changed could see it a step behind.
