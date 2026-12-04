# Helios: rules for agents

**Before any change, read and follow [docs/next.md](docs/next.md)**: how a
change reaches `next` (branch from `next`, local checks, a pull request
with its test manifest, stop; the tester runs the box jobs and merges). It applies to every agent and every repository of the project
(Helios, egui-pop, egui_stack, egui_fit, egui_hud).

- **Before writing any UI code, read [docs/ui-index.md](docs/ui-index.md)**:
  each need (a search field, an empty state, a section title, a value
  still loading) mapped to the call to use, Helios's preset first, then
  the egui-pop widget. Helios makes no widgets and writes no raw egui
  where the index names a call. It is generated (`cargo xtask ui-index`)
  from `/// Need (group): ...` doc lines: give a new preset its line.
- **Before adding a file or folder Helios writes, read
  [docs/file-layout.md](docs/file-layout.md)**: its kind decides where it
  lives (caches only under a cache folder) and how it is named.
- Public project: everything written to files (code, comments, docs, commit
  messages) is in English, with no private paths, tracker IDs or links an
  outside reader cannot follow. The user chats in French: answer in French.
- Read `ROADMAP.md` before starting, and the fork's `doc/helios/PHASE0.md` for
  phase 0. There is no handoff file: status lives in the ROADMAP checklists.
- Split: what concerns darktable directly (phase 0 design, SQL inventory,
  equivalence bench, wbox) lives in the fork; tools that calibrate the future
  (module inventory, needs research) live here.
- `ROADMAP.md` is the reference for vision and decisions. Keep it current:
  date every decision, mark ideas "not decided" until the user settles them.
- Phase 0 work happens in the darktable fork (sibling checkout `../darktable`,
  branch `helios/phase0-catalog-sdk`), under that repository's `AGENTS.md`
  and its local `AGENTS.local.md` (build, bench and checkout state).
- License is GPLv3 (Helios links with darktable); ask before adding a
  dependency with an incompatible license.
- Commit and push freely in this repository (2026-10-11): it is a new,
  AI-assisted project. Keep one purpose per commit, every commit building
  and passing its tests, with a changelog fragment for user-visible changes.
  The darktable fork keeps its own rules (see its `AGENTS.md`).
- Every change follows `docs/next.md`: branch from `origin/next`, local
  fmt/check only, open a pull request into `next` whose `Tests:` manifest
  lists **only your own part** (`test-crate` / `egui-pop-test` on what you
  touched, one test name per filter, never `test-affected` or the whole
  suite), stop. Authors never merge and never wait for the box or CI; the
  tester does both.
- A change that adds or rewords an English string (a declaration's label,
  a `Message::new`) writes its French in `i18n/fr/` and runs `cargo xtask
  i18n extract`, then `cargo xtask i18n stamp fr` (`--all` after
  reviewing reworded keys): pr-lint fails a pull request that leaves new
  English untranslated (see `i18n/README.md`).
- The bench box is shared by several agents: follow "Rules for agents" in
  `docs/bench.md` (narrowest job first, deadlines in tests, one blocking
  wait per job, never `pgrep`/`pkill` waiters).
