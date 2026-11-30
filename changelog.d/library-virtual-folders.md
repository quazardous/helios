kind: added

The Library keeps a tree of virtual folders of its own. An import places each photo in the folder mirroring the one it came from, a library made before gets the same tree once when it opens, and a photo can be in several folders without copying a file. The `library.vfolder.*` commands list, create, rename, move, delete and fill them, each undone, and the search key `vfolder:` (or `in:`) finds the photos of a folder and those below it (`vfolder:=` for its own only).
