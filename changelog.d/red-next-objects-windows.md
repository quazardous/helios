kind: internal

The node's object channel builds on Windows: its Unix-socket server and client are Unix-only, and on Windows serving or reaching an object socket is refused with "object transfer needs a Unix socket or the link transport on this platform". Linux is unchanged. The endpoint test checks `commands.list` against the command registry itself (`endpoint::specs`) instead of a sum of module counts, so a module adding commands no longer breaks it.
