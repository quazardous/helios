kind: fixed

A library that cannot be reached (its disk unplugged, its network share offline) no longer gets a new, empty library made in its place. Helios opens "Your library is not reachable" instead, with the folder and the reason: Try again (it also checks on its own every few seconds), locate the library's new place, or create a new library, said to start empty. The same holds for `--library-root` and `HELIOS_LIBRARY_ROOT` naming a library Helios has opened before.
