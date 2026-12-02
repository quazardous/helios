kind: fixed

Choosing a library on "Where is your library?" (and a catalogue restore or a reset) starts Helios again as it should: the new Helios waits for the one quitting to let go of its single-instance socket, where it used to hand over to it and exit, leaving no Helios open.
