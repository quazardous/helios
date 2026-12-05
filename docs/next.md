# The `next` protocol

How every change reaches Helios, for people and agents alike. In every
repository (Helios, egui-pop, egui_stack, egui_fit, egui_hud) the author
merges into `next` after its own narrow box jobs pass.

> **Since 2026-11-13, evening:** authors test and merge their own pull
> requests again (owner: it worked better than one gate for every pull
> request). `cargo xtask gate` and a merger's brief ([tester.md](tester.md))
> stay for a backlog nobody merged.

Two branches, two writers:

| Branch | Who writes it | What it holds |
|---|---|---|
| `next` | each **author** (its own pull request, after its box jobs and its `pr-lint` check), a merger for a backlog (`cargo xtask gate`), and the promotion bot | what passed the box tests and the cheap checks; CI runs on each push |
| `main` | the promotion bot only | what passed `next`'s CI, with its releases |

A pull request is merged only when its tests passed on the box and its
`pr-lint` check is green, so "merged" always means "on `next`".

## For a change (an author's whole job)

1. **Branch from `origin/next`,** in a worktree of its own, building into
   its own `target/` (`env -u CARGO_TARGET_DIR`). Never from `main`; never
   `git stash`.
2. **Code with light local checks only:** `cargo fmt`, `cargo check --tests`
   on the crates touched (`CARGO_INCREMENTAL=0`), `typos`, and
   `cargo update -w --offline` (commit `Cargo.lock` if it changed).
   No local tests, no local clippy, no release build: a local hook refuses
   them. Changelog fragments: at most 600 characters, for user-visible
   changes only, with a `kind:` line and **no `release:` line** (the
   coordinator decides releases, below).
3. **Open a pull request into `next`** with a **test manifest** in its
   body: the narrow bench-box jobs that prove the change, and what they
   prove.

   ```text
   Tests:
   - test-crate crate=helios-gui test=library_filter
   - test-crate crate=helios-vault test=lib filter=albums_nest
   - i18n-extract
   Coverage: the drop rules on an album, a smart album and a set.
   ```

   - One job per line, as `cargo xtask bench-remote <job> …` takes it,
     without `branch=` (add it when you run them).
   - `filter=` names one test, or several joined with `+`
     (`filter=a+b`); a comma or a space between names is refused, and
     so is a filter that matches no test of the job's targets (read from
     the crate's sources): cargo would run nothing, and nextest exits 4.
     `cargo test -p <crate> -- --list` lists the test paths.
   - A `test=` target that builds only with a feature (a `[[test]]` with
     `required-features`, such as helios-node's `stability`) is refused
     unless the job turns the feature on: `test-crate` takes no
     `features=`, so run such a target in its own job (`stability`); a job
     that takes `features=` (`egui-pop-test`) lists them, `features=a+b`.
   - Never `test`, `test-affected` or `--affected`: the whole suite is
     `next`'s CI.
   - The suites that draw what you touched are part of it, not only the
     tests you wrote: `cargo xtask affected origin/next` prints them as
     manifest lines (a change to the Library's sources lists
     `control_names`, `library_filter`, `library_gallery` and
     `library_window`). A suite that went red on `next` because a
     manifest missed it gets its line in `GUI_SUITES`
     (`xtask/src/affected.rs`). The unit tests inside a crate that walk
     every command or verb are listed too (`UNIT_GUARDS`): a desktop
     source change lists `test-crate crate=helios-gui test=lib
     filter=plugins::tests`, a node verb change `test-crate
     crate=helios-node test=lib filter=commands::tests`.
   - A change with nothing to run says `Tests: none — <why>`.
   - **A change to a screen** (a widget, a colour, a font, a layout, a
     text) regenerates the reference images of every snapshot suite it
     touches on the box (`gui-snapshots` for helios-gui's,
     `snapshots-refresh` for every suite, with the images it rewrote under
     `out/snapshots/` at their paths), commits them, and lists those
     suites in its manifest (`test-crate crate=<suite>`), so the images it
     moves move in the same pull request. A suite missed here turns `next`'s
     `release` job red later; the release keeper's `snapshots-refresh`
     step catches it before the release, and names the pull request
     (docs/releases.md, "Snapshots before a release").
     helios-gui's suites cut their pictures to what they test (the
     dialog, the window, the workbench: `tests/it/shot.rs`), so a change
     to the shell's chrome (the title bar, the menu bar, the status bar)
     moves only the `chrome_snapshots` suite's pictures
     (`test=chrome_snapshots`). A new snapshot of the shell uses
     `shot::Shots`, never kittest's `snapshot`, which takes the whole
     window.
   - **A registry entry** (a setting, a vault namespace, a command, a bus
     point) runs that registry's guard test, which reads the whole list:
     a narrow filter skips it and `next` goes red. The guards and what
     triggers them are listed in `xtask/src/guards.rs` (`GUARDS`), for
     example `test-crate crate=helios-node-core test=lib filter=settings`
     for a `Setting { … }`, `test-crate crate=helios-vault test=lib
     filter=scope` for a `"library/…"` namespace or a `library_document(`
     call. A wider job (the whole crate, the whole target, a shorter
     filter) counts.
   - `cargo xtask manifest check <file>` (or the body on stdin) checks it,
     with the registry guards the diff from `origin/next` to `HEAD` calls
     for (`--base`, `--head` to change them): a missing guard fails, with
     the exact line to add.
4. **Prove it on the box yourself** (owner, 2026-11-13: the author who
   wrote the change runs its narrowest tests; it beat batching every pull
   request through one gate). The branch's `check`,
   `cargo xtask bench-remote check branch=<branch>` (clippy, every lint
   at once), and the manifest's jobs with `branch=<branch>`, in any
   order: test jobs no longer wait on a check first, and the manifest's
   tests of one crate go in one `test-crate` job (`test=a+b`, see
   bench.md, "Rules for agents"). Wait in the
   foreground with `jbx wait <id>`: a subagent's turn stays alive. Fix
   what is red on the branch and run that job again.
5. **Merge it yourself** when every job of the manifest is green on the
   box **and** the pull request's `pr-lint` check is green (since
   2026-11-15). `pr-lint` (`.github/workflows/pr-lint.yml`) is the one
   GitHub check our own pull requests run, on every push, in a few
   minutes: `cargo xtask lint` with every linter installed (rustfmt,
   clippy, deps-worlds, raw-egui, cargo-deny, cargo-machete, taplo, typos,
   shellcheck, ruff), `cargo doc` without a warning, `cargo xtask
   ui-index --check`, `cargo xtask i18n check`, `cargo xtask check
   --base origin/next` (a changelog fragment) and the English catalogue
   against the declarations. Its two jobs (`linters`, `catalogue`) run side by side and `pr-lint`
   sums them up. Look at it once, when the box jobs are
   done: `gh pr checks <n> --watch --fail-fast` (it returns when the
   check ends), or a single `gh pr checks <n>`; that is all the CI an
   author watches. Red: fix it on the branch, as for a box job. A pull
   request may not add raw egui widgets to helios-gui (`cargo xtask
   raw-egui`; after removing some, `--update` lowers the baseline).
   On a pull request the guards with a backlog (`raw-egui`, `bus`) run
   in their delta mode (`--base origin/next`): they check the merge base
   too and fail only on what the pull request adds, each finding known
   by its file and code, not its line, and print what went down as
   progress ("raw egui calls: 300 → 297 (−3)"); a push to `next` runs
   them in full. Run it locally with `cargo xtask raw-egui --check
   --base origin/next` or `cargo xtask bus --check --base origin/next`.
   The idea comes from darktable's `dt-lockcheck` diff mode
   ([darktable#23056](https://github.com/darktable-org/darktable/pull/23056)). The
   box's `lint` job runs a part of it before a push (clippy,
   `cargo xtask check`, `cargo xtask i18n check`); the linters, the
   documentation and the generated files are checked by `pr-lint` alone. Then
   merge the pull request
   into `next` (`gh pr merge <n> --merge --delete-branch`). If `next`
   moved meanwhile, merge `origin/next` into the branch, check it again
   locally, and merge. Post the step on the ticket. Delete the worktree
   and its `target/`.
6. `next`'s full CI runs after the merge. A red run there gets a fixer at
   once, ahead of everything (below). `cargo xtask gate` stays for a
   backlog of pull requests nobody merged, run by a merger.

Sizing: one author, one pull request, one small slice, under an hour.

## A merger (for a backlog)

When pull requests pile up unmerged, a merger agent, with a standing
brief ([tester.md](tester.md)), takes them into `next` in order (first
in, first out):

1. Picks a batch of one to three that do not touch the same files.
2. Runs `cargo xtask gate <n>…`. The gate merges in a worktree of its
   own, `target/gate`; one a killed gate left stale (its folder gone
   while git still lists it, or a folder that is no worktree) is removed
   and pruned at start, so no `git worktree prune` is needed by hand.
   First a pull request whose `pr-lint`
   jobs are not all green on GitHub (one failed or still runs) is left out,
   its jobs named (`catalogue`, `linters`). Then each pull request's own `check`
   (clippy, every lint at once) runs on its own branch, side by side; one
   that fails is left out of the batch with its lints, so it cannot turn
   the batch red. The others are merged on a temporary branch `gate/<n>-…`
   made from `next`, and the union of their manifests runs on the bench
   box on that branch (one build, the jobs side by side; the box runs
   `check` and clippy first). The union is deduplicated: a job named by
   several manifests (`i18n-extract`, a guard filter such as
   `plugins::tests`) runs once, and the `test-crate` lines of one crate
   become at most two runs, the targets asked whole and the filtered
   targets with all their filters. The report names, for each run, the
   pull requests that asked for each filter; a red run points at those
   whose filters select the failing tests, or marks every pull request of
   the run as a suspect when the log names no failing test. Each
   manifest is read against its own branch's Benchfile (a pull request
   may add the job it asks for); the `check` and `build-gui` a manifest
   lists are dropped, the gate runs both anyway; and a registry guard a
   pull request's diff calls for but its manifest misses is added to its
   jobs, the report saying so.
3. **Green:** `next` fast-forwards to the tested commit (only pull
   requests whose `pr-lint` was green are in it), GitHub marks the
   pull requests merged, their branches and the temporary one are deleted;
   the tester posts the result on each ticket. Beside the tests the box
   builds the tested commit for the desktop (`build-gui`, red if it fails),
   and the gate brings its programs back: it prints the
   `cargo xtask install-dev --home --from <dir>` that installs them on a
   workstation at once, and the tester runs it on the owner's desktop
   ("Helios Dev (home)", with its own data).
4. **Mechanical red** (clippy, fmt, an i18n stamp or extract, a missing
   command icon, an empty filter): fixes it on the pull request's own
   branch and gates the batch again.
5. **Real red** (a test failing on what the change does): `next` has not
   moved and the temporary branch is gone; the tester sends the pull
   request back to its author (or a fixer) with the log, and gates the
   others again without it.
6. After a green batch, says what reached `next` that a user would notice
   since the last release, and recommends: no release, a patch or a minor
   one. **The coordinator decides**; a release is a one-line fragment
   (`kind: internal` and `release: patch|minor`) through the same gate,
   and the promotion of `next` tags and publishes it (docs/releases.md).

### A merge train

With three or more pull requests queued, `cargo xtask gate N M K…` (or
`cargo xtask gate --train N,M,K`) gates them as a train; `gate N` alone
is the single gate above, unchanged.

1. **Preflight**, per pull request, as above (`pr-lint` green, a valid
   manifest, its own `check`), and GitHub must not call it conflicting
   with `next`. One that fails is dropped with its reason; the rest go on.
2. **Train branch:** `gate/train-<stamp>` is `next` with each pull request
   merged in order. One that conflicts with those ahead of it is dropped
   (it needs a rebase) and the train goes on.
3. **One run:** the union of the manifests, deduplicated as above: the
   same job with the same parameters runs once, a crate's filters merge
   into one run per kind of target, and jobs whose parameters cannot merge
   run side by side. A pull request whose body has a line starting
   `Cross-cutting:` has its `test-crate` filters dropped, so the whole
   suites it names run, and every other filter on those targets rides in
   them: a cross-cutting pull request can ride a train.
4. **Green:** `next` fast-forwards to the tested commit, which holds one
   `Merge pull request #N` commit per pull request, in order. The box
   proved that combination, so nothing runs again.
5. **Red: next first.** Before blaming anyone, the train asks what `next`
   itself gave on each red job: a failure of that job recorded on this
   machine (`bench-remote` keeps them) whose log checked out `next`'s
   current head, else the newest finished run of that job with
   `branch=next` in the box's `list` (a green run of the whole suite also
   clears a filtered one). Red on `next` too: the train stops with "next
   is red on <job>: fix next first", blames no pull request, lands
   nothing more and cleans up; the remaining pull requests stay pending
   for the next train once `next` is fixed. Green on `next`, or no result
   of `next` to compare with (the report says so): it bisects.
6. **Red: bisect.** The train splits in halves (the extra one left), and
   each half is gated in turn on `next`, recursively. A green half merges
   at once, so the next half is tested on top of it; when a red part's left
   half is green, its right half is known red and split without a run of
   its own. A single pull request red is gated again with the same commits
   (`--reruns`, 1 by default, at most 3): green on a rerun is a flaky
   failure, noted and not blamed; red every time is the culprit. A red the
   halves never reproduce is noted as flaky too.
   **Owner first.** Before splitting, the train reads the red round's
   failing tests from its logs and finds each one's source file (the
   deepest module file of its path, down to `src/lib.rs` or the test
   target's root). When every red run names its failing tests and every
   one of those files is changed by exactly one pull request of the round,
   the same one for all, that pull request is the culprit at once, with no
   bisect and no rerun of it alone, and the rest of the round is gated
   again (it runs the failing tests too, see below). A red that names no
   test (a build error, the desktop build, a lint), a file two pull
   requests change, or one none changes is bisected as above.
   `--rerun` turns this off and always bisects and reruns.
   **A filter that matches no test.** A `test-crate` run whose log says
   "no tests to run" (nextest exits 4) ran nothing: every pull request that
   asked something of it is the culprit at once, with the job named, and
   the rest of the round is gated again. It is never rerun whole and called
   flaky, as the gate did before 2026-12-05.
   **Each half runs the failing test.** A half's own manifests may skip
   it: a narrow filter, or no job on that crate (on 2026-12-02 a pull
   request filtered to its own tests broke one only another's whole run
   selected; its half went green and the red was called flaky). So the
   train reads each red run's failing tests from its log and every later
   round runs them: a half whose union does not select one (same crate,
   target and checkout, a filter that matches its name) gets a
   `test-crate crate=<crate> test=<target> filter=<test name>` job, asked
   by each of its pull requests, and the round's report says `added …`.
   A red there blames the half as any red does; "flaky" then means the
   test ran everywhere and passed. When the log names no failing test (a
   build error, a crash before the summary) the red run's targets run
   whole instead, and the report says so. Another red job (`lint`,
   `journey`…) is added as it ran to the halves that lack it.
7. **Report:** one line per pull request: merged (with `next`'s head),
   dropped (with why), culprit (with its failing job and tests), or
   pending (the train stopped, for example because `next` moved under it),
   then each round with its verdict. It is the tester's handover as it
   stands. Every round uses the one train branch, so the box keeps one
   warm target; the branch, its Benchfile and its box storage are removed
   at the end (the box names a branch's storage with each `/` as `_`:
   `storage rm target/gate_train-<stamp>`; a single gate removes its
   `target/gate_<N>` the same way).

A train of four with one bad pull request costs five rounds (the train,
its green half, the bad one and its rerun, the last one) where gating
them one by one costs four; with all green it costs one.

Every failed box job gets its reason at once:
`bench-remote why <id> "<cause, and what is done about it>"`.

## What tests run where

| Where | What | When |
|---|---|---|
| Local | fmt, check, typos | while coding |
| Bench box, narrow | the branch's `check` (clippy) and the manifests' jobs | the author, per pull request; a merger, per batch on a `gate/…` branch |
| The pull request's `pr-lint` | the cheap checks, no test but the English catalogue's: every linter, `cargo doc` without a warning, the UI index, the catalogues, the changelog fragment | every push of our own pull request into `next` |
| `next`'s CI, per push | the CI broker's selection of tests since the previous commit of `next` ([ci-broker.md](ci-broker.md), "On next"; every test when the broker selects everything or a commit carries the trailer `CI: full`), survival on a full run (the smoke set holds it otherwise), the commits walk (each merge of `next`, `--first-parent`: a pull request's own fix-up commits are not walked one by one; owner, 2026-11-13), lint, the Windows build | every push of `next` |
| `next`'s CI, nightly | the whole suite, survival, on `next`'s head; the run that promotes `main` and releases | nightly (01:15 UTC) when `next` moved since the last nightly run, and on manual dispatch of ci.yml |
| `windows-tests` workflow | the workspace's tests on Windows | nightly on `next` (02:30 UTC) when `next` moved since the last nightly run, and on manual dispatch |
| `ci-history` workflow | no test: the JUnit reports of `next`'s runs folded into the per-test history, the `ci-history` branch ([ci-broker.md](ci-broker.md)) | nightly (03:45 UTC) when a run of `next` is left to ingest, and on manual dispatch |
| Bench box, wide | `test-affected`, `test`, GPU, timing, `stability` | daily, before a release, on demand |
| Bench box, `journey` | the first-user journey: a fresh profile's "Where is your library?" (a new library, Helios started again on it) and wizard, a card imported, the Library's count, the import session, the health fixes, Settings › Storage, quit and restart, a photo opened in the darkroom and exported, headless ([bench.md](bench.md)) | every push of `next` (queued by the watcher of `next`), and before a release |

CI looks for regressions and backward-compatibility breaks. Load, soak and
stress runs (`stability`) never go into CI.

## What happens on `next`

- Every push runs CI, its tests chosen by the CI broker (docs/ci-broker.md,
  "On next"); the whole suite runs nightly, on demand (a manual run of
  ci.yml), and on a push whose commits carry the trailer `CI: full`. Runs
  are not cancelled: the newest push waits behind the run going.
- When a **full** run passes, `promote.yml` promotes that exact commit:
  when a fragment asks for a release (or one has waited 7 days) it commits
  "Release X.Y.Z" on top of it (version, CHANGELOG, Cargo.lock), tags and
  publishes it; then it fast-forwards `main`, and `next` if it has not
  moved. A selective green run promotes nothing: `main` and releases rest
  on full runs only (docs/releases.md). A release wanted today without
  waiting for the night: a manual run of ci.yml on `next`.
- **One watcher** (the coordinating agent) follows CI on `next`: a
  standing watch wakes it on every finished run, so a red run is seen
  within minutes, never hours. **A red `next` comes before everything**
  (owner, 2026-11-13). The merger (the release keeper, docs/releases.md)
  debugs it, as the one who knows what just reached `next` (owner, same
  day); a separate fixing agent starts only if the merger is already on
  another red. Whoever takes it drops everything else; it reproduces the
  failure, adds the test that would have caught
  it, fixes it, runs its box jobs with `--priority high` (one at a time:
  the box keeps one high-priority job waiting per project), and opens its
  pull request into `next` like any change. That pull request is gated
  **alone and first**; no other batch is gated while `next` is red, unless
  it carries the fix. A green `next` is what releases. A bug the owner reports is
  handled the same way: agents reproduce and validate it themselves and
  never ask the owner to test.
- Helios `next` builds on egui-pop's and egui_hud's `next` by git
  revision. When either turns green, the coordinator runs `cargo xtask
  pin-bump --pr`, which opens the one pull request moving the pins; nobody
  writes pin pull requests by hand, and no slice waits for an egui-pop
  release. A release takes their published versions instead: the release
  keeper cuts them first ([releases.md](releases.md), "egui-pop and
  egui_hud: next follows next").
- External contributors' pull requests (from forks) target `next` and run
  the full CI as usual.

See also [bench.md](bench.md) for the box's jobs and its rules, and
[releases.md](releases.md) for promotion and tags.
