# Contributing to Helios

Helios is written in English: code, comments, docs, commit messages and
changelog. Everything in the repository must make sense to an outside
reader: no private paths, no links or ticket numbers they cannot follow.

## Build and test

```bash
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all --check
cargo xtask check
```

Working on several branches at once with `git worktree`? Point every
worktree at one build folder, so each does not grow its own `target/`:

```bash
export CARGO_TARGET_DIR="$HOME/.cache/helios-target"   # any one folder
```

Rust first (see ROADMAP.md, section 1): new code is Rust unless Rust is not
practical. Ask before adding a dependency whose license is not compatible
with the GPLv3.

Tests never sleep and never touch a real photo library: they wait on
events and run in their own directories (see docs/testing-strategy.md).

## Test times

CI runs the tests with [cargo-nextest](https://nexte.st/) (one process per
test, `cargo install --locked cargo-nextest`), and the doctests with
`cargo test --doc`, which nextest does not run:

```bash
cargo nextest run --workspace     # what CI runs, with --profile ci
cargo xtask test-times            # the same, timed and recorded
cargo xtask test-times --top 30 --profile ci
```

`cargo xtask test-times` keeps one line per run in
`target/test-times/history.jsonl` and prints the slowest tests, the time
per crate, and the tests that took more than 50 % and more than 0.5 s
longer than the median of their last five runs. CI writes the 15 slowest
tests to the job summary and keeps the JUnit report as an artifact.

nextest warns about a test still running after 10 s and stops it after
120 s (`.config/nextest.toml`). When the suite takes more than 3 minutes
locally, or one test more than 5 s, open an optimisation pass: find what
the slow tests wait for rather than raising a limit.

No `sleep` in a test, not even in a polling loop: wait on the event that
says the work is done (a channel, a condition variable, a bus event), with
a generous deadline that only a hang reaches. A sleep makes the test slow
when the machine is idle and flaky when it is loaded.

## Benches

```bash
cargo xtask bench masks                 # the mask stress network
cargo xtask bench masks --modules 4     # a longer chain
```

Each mode (full, tiled, proxy, edit) runs in its own release process and
prints one JSON line: time, peak memory, steps computed and shared, and
content keys planned. The lines are appended to
`target/bench/masks.jsonl` with the date and commit. See docs/masks.md.

## Bench box

Long jobs (the full build, the test suite, the timings, the tests on a
real GPU) also run on a shared bench box, on a pushed branch or on the
working tree as it is:

```bash
cargo xtask bench-remote test                  # the current branch, as GitHub has it
cargo xtask bench-remote test --push           # this working tree
cargo xtask bench-remote bench-masks branch=main
```

Exit 75 means the box could not serve the job (off, in maintenance, its
GPU gone), never a test failure. See docs/bench.md.

### A dev build on the desktop

`cargo xtask install-dev` installs "Helios Dev", the development
Flatpak `io.github.quazardous.Helios.Devel`, for the user, with no root:
the box's latest `flatpak-devel` bundle of `next` (`--branch B` for
another branch, `--bundle FILE` for a bundle file). The bundle is checked
against the SHA-256 the job wrote, then installed with `flatpak install
--user --reinstall` (Flathub is added as a user remote for the runtime
when missing). It sits beside the release Flatpak
(`io.github.quazardous.Helios`) with its own data in
`~/.var/app/io.github.quazardous.Helios.Devel`, and the same sandbox
permissions (docs/releases.md, "The Flatpak"). The `HELIOS_*` variables
of `~/.config/environment.d/helios.conf` (the Google OAuth client, see
docs/google-photos.md) are given to the app with `flatpak override --user
--env=…`; only their names are printed. When the box's bundle is not the
branch's head, it says so and how to queue a fresh one (`cargo xtask
bench-remote flatpak-devel branch=<B>`, about 40 minutes); `--list` says
what is installed, `--uninstall` removes the Flatpak (its data stays).

The home folder install, behind `--home`, needs no extra build:
`--home [--branch B]` installs the box's latest `build-gui`, `--local`
this checkout's own build, and `--from DIR` a folder of `build-gui`
outputs (the one `cargo xtask gate` brings back after a green round; the
tester installs it after every round that merged into `next`, see
docs/tester.md), in `${XDG_DATA_HOME:-~/.local/share}/helios-dev/<version>/`
(`<version>` is the program's own, commit included:
`0.79.1-dev.4+1a2b3c4d`), with the programs of the bundled plugins beside
`helios-gui`. A `current` link points at it, and the "Helios Dev (home)"
launcher (`io.github.quazardous.Helios.DevelHome.desktop`; an older one
under the Flatpak's file name is moved there as it is, so it does not
hide the Flatpak's), named with the version, starts `current/helios-gui`.
It never starts Helios itself.

- **Its own data.** The launcher starts the program through `env`, with
  `XDG_DATA_HOME`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME`, `XDG_STATE_HOME`
  and `XDG_PICTURES_DIR` pointing under `helios-dev/home/` (`data`,
  `config`, `cache`, `state`, `Pictures`): its library, settings, caches,
  logs and the place it offers for a new library are its own, and the real
  ones are never opened. It starts with `--new-instance`, so it does not
  hand over to a released Helios already running. On first start it has an
  empty library: open photos or pair a node in it once. The rest of the
  session's environment passes through as it is, the `HELIOS_*` variables
  of `~/.config/environment.d/helios.conf` (the Google OAuth client)
  included; the launcher holds none of their values.
- **The last N.** The five latest installs stay (`--keep N` on an install,
  or `HELIOS_DEV_KEEP=N` in the environment, sets another count); the
  current one always stays. `--list` shows them, `*` marking the current
  one.
- **Going back.** `--home --use VERSION` points `current` and the launcher
  at a kept install, named in full or by a part only it has (its commit).
  The next install points them at the new one again. An older build may not
  read data a newer one has migrated: it is dev data, so deleting
  `helios-dev/home/` starts afresh.
- `--uninstall --home` removes the installs and the launcher; the data in
  `helios-dev/home/` stays (delete the folder to start afresh).

## Linters and formatters

```bash
cargo xtask lint          # every check below
cargo xtask lint --fix    # apply the formatters first, then check
```

`cargo xtask lint` runs rustfmt and clippy, then each of these tools that
is installed, and names the missing ones (CI installs them all and runs
`cargo xtask lint --require-all`):

| Tool | Checks | Config | Install |
|------|--------|--------|---------|
| cargo-deny | licenses, RustSec advisories, sources | `deny.toml` | `cargo install --locked cargo-deny` |
| cargo-machete | unused dependencies | | `cargo install --locked cargo-machete` |
| taplo | TOML formatting | `taplo.toml` | `cargo install --locked taplo-cli` |
| typos | spelling | `_typos.toml` | `cargo install --locked typos-cli` |
| shellcheck | shell scripts | | your distribution's package |
| ruff | Python lint and format | `ruff.toml` | `pip install ruff` |

Clippy runs with the `pedantic` group on every crate (`[workspace.lints]`
in Cargo.toml, with the lints allowed workspace-wide and why); a lint
allowed in one place says why in a `reason`. Unsafe code is denied. A word
typos flags that is right (darktable or vkdt jargon) goes in `_typos.toml`.
A license cargo-deny rejects needs a decision before it goes in
`deny.toml`.

Each workspace crate belongs to a world (docs/design/ui-responsibilities.md,
section 9), and `cargo xtask deps-worlds` (part of `cargo xtask lint`)
refuses a dependency outside it: modules, plugins and the engine never
depend on egui or egui-pop's widgets; forms go through `helios-ui`, visual
modules through `helios-rack` and egui_hud's logic (never its `render`
feature); only the frameworks, `helios-gui` and the tools reach egui-pop.
It also refuses a `Cargo.lock` holding two versions of egui or of an
egui-pop-family crate. The worlds are declared in
`xtask/src/deps_worlds.rs` (a crate under `crates/` is engine unless
named there); the edges that still break them are listed, each with its
reason, in `xtask/allow/deps-worlds.toml`, a list that only shrinks.

Only the vault's SQLite driver (`helios-vault-sqlite`) and the node
(`helios-node-core`) open the vault file or a raw SQLite connection;
everything else reaches the data through the node. `cargo xtask check`
refuses `SqliteStore::open`, `rusqlite::Connection` and `Connection::open*`
elsewhere, test code excepted. The files that still do it are listed, each
with its reason, in `xtask/allow/vault-access.toml`; the list only shrinks
(an entry that no longer matches is reported).

An optional pre-commit hook runs the fast checks (rustfmt and
`cargo xtask check`) before each commit:

```bash
ln -s ../../tools/pre-commit .git/hooks/pre-commit
```

## Commits

One purpose per commit, and every commit builds and passes its tests. The
message says what changes and why, in plain sentences.

Before pushing a series of commits, agents included, check each one:

```bash
cargo xtask check-commits                 # @{upstream}..HEAD, else origin/main..HEAD
cargo xtask check-commits HEAD~3..HEAD    # a given range
cargo xtask check-commits --full          # every fast test on every commit
```

Every commit of the range but the last (run the full gate on that one)
is checked out in a temporary worktree under `target/` and goes through
`cargo build --workspace --all-targets`, clippy with `-D warnings`, the
tests that commit touches and `cargo xtask check`. The tests are chosen
as `cargo xtask affected` chooses them, from the commit's own diff
against its parent: the fast tests (nextest without the parity tests,
the headless GUI tests and the masks stress test) of the crates it
changes and of their dependents, plus the critical set. A commit that
changes `Cargo.lock`, xtask, CI or another path that runs everything
runs every fast test and the critical set; `--full` runs every fast test
on every commit. The walk stops at the first broken commit and names it,
and the report says, per commit, what ran and why. It is capped at the
20 newest commits; the older ones are listed as skipped. CI runs the
same walk on each push and pull request.

## Changelog

The changelog is not a commit log: it tells a user what changed for them
and why it matters. It is written as **fragments**, one file per
user-visible change in `changelog.d/`, added in the same commit as the
change:

```text
kind: fixed

Exports to a full disk now stop with a clear message instead of leaving a
half-written file.
```

- `kind` is one of `breaking`, `added`, `changed`, `deprecated`, `removed`,
  `fixed`, `security`, or `internal` for a change with nothing to tell a
  user (it satisfies the check and never reaches the changelog).
- An optional second line `release: patch`, `minor` or `major` asks for a
  release (`release: false`, the default, asks for none). Authors leave it
  out: after each green batch the tester recommends whether what reached
  `next` is worth a release, and the coordinator decides, with a one-line
  fragment `kind: internal` and `release: patch` (or more) through the
  same gate (docs/next.md). It cannot be lower than the kind calls for
  (`added` with `release: patch` is refused).
- One to three sentences, in plain language: the effect for a user, not the
  implementation. No file names, no private paths, no ticket numbers; a
  public link is fine.
- Name the file after the change (`full-disk-export.md`); sections list
  fragments in file name order.

Good: "A wait that times out now says which events happened instead."
Not a changelog entry: "Refactor engine.rs to use a HashMap" (that is a
commit message), "Fix #42" (a reader cannot follow it).

`cargo xtask changelog` previews the next release. `cargo xtask check`
validates the fragments; with `--base origin/main` it also reports code
changes that come without a fragment.

## Versions and releases

One version for the whole workspace (`workspace.package.version` in
Cargo.toml), following Semantic Versioning, and derived from the
fragments: `breaking` bumps the major version (the minor one before 1.0),
`added`, `changed`, `deprecated` and `removed` bump the minor version,
`fixed` and `security` alone bump the patch version.

**Only next's CI counts (decided 2026-11-12).** A pull request from a
branch of this repository runs no CI: the tester's gate runs its test
manifest on the bench box and merges it into `next` (docs/next.md), and the
run on `next` decides. A red `next` is fixed by a
follow-up pull request. A contributor's pull request from a fork runs the
full CI, as before.

**Releases are asked for by a fragment (decided 2026-11-13).** No release
is prepared by hand and there is no release pull request; the version moves
only when a release is made:

1. Everything reaches `next` through the tester's gate. When CI passes on a
   commit of `next`,
   `promote.yml` runs `cargo xtask promote` on that exact commit (never on
   whatever `next` points to by then).
2. When a fragment in `changelog.d/` asks for a release (`release:`), or a
   user-facing one has waited 7 days, it writes the release of every
   pending fragment on top of that commit: the CHANGELOG.md section, the
   version (the strongest of what the kinds call for and what is asked;
   before 1.0 `major` bumps the minor), the in-tree plugins' Helios range,
   the `AppStream` metadata and Cargo.lock, and commits "Release X.Y.Z" as
   the bot, then tags it `vX.Y.Z` and starts the release workflow, which
   publishes it. Otherwise there is no bump: the commit alone is promoted
   and the fragments wait.
3. `main` fast-forwards to the release commit, and `next` with it, so both
   carry the same version. If `next` moved meanwhile, the release is merged
   into it by a merge commit (nothing pushed is rewritten).
4. **Tags by judgment.** Not every version is a public release: the
   coordinator tags `vX.Y.Z` on its "Release X.Y.Z" commit on `main` when
   `main` holds a real feature or a serious bug fix (a patch version can be
   tagged), and pushes the tag. The tag starts the release workflow, which
   builds and publishes (docs/releases.md). No workflow tags anything.

The promotion does not run the survival scenarios (`cargo survival`: the
desktop and a node quit or killed with `kill -9`, then reopened, keep every
edit step, rating and label saved; see docs/persistence.md) again: CI ran
them on the very commit the release is made on, and the release commit is
refused unless it differs from that commit by a version bump only
(versions, CHANGELOG.md, the metainfo, fragments removed, and in Cargo.lock
nothing but the workspace's own versions). A stale Cargo.lock therefore
stops the promotion: refresh it in a commit of its own, which CI tests.

**The bench box is the fallback**, for when GitHub's CI is down:
`cargo xtask bench-remote release branch=next` runs `cargo xtask release`
(survival first, then the same release), refreshes Cargo.lock, runs the
suite and returns the change as `out/release.patch`. Apply it on a branch
from `origin/next`, commit "Release X.Y.Z" and merge it into `next`; run by
hand, `cargo xtask release` does not commit or tag either.

**A minor hold** (`changelog.d/.hold` on `next`) stops every release from
`next` while work that must ship together is under way; `main` still
fast-forwards. Patches of the current minor version then come from its
hotfix branch `release-X.Y`, cut at `vX.Y.0` (docs/releases.md, "Hotfix
branch").
