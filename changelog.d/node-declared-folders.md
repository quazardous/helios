kind: added

A headless node scans the folders its config declares (`[[folders]]` in `node.toml`, `--folder`) and imports their photos in place: nothing is written under the folder. It scans at start, every `[scan] every` (6 hours by default) and on `library.scan.now`, at a lower priority, skipping exact duplicates; `library.scan.status` gives the last counts. `map_dirs` and `auto_import_dirs` become deprecated aliases.
