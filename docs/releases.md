# Releases

A release is a "Release X.Y.Z" commit on `main` (or, for a patch made
while `next` is on a minor hold, on a hotfix branch: see "Hotfix branch"),
its tag `vX.Y.Z` and a
GitHub Release of the same name on the
[Releases page](https://github.com/quazardous/helios/releases). The version
moves only when a release is made, and every release is published.

## Releases: asked for by a fragment

Every change reaches `next` through the tester's gate (docs/next.md). When
a **full** CI run passes on a commit of `next`,
the promotion workflow (`.github/workflows/promote.yml`, running
`cargo xtask promote`) moves `main` forward:

- **Only a run of the whole suite promotes**: the nightly run, a manual
  run (`workflow_dispatch` of ci.yml), or a push to `next` that ran every
  test (its selection was everything, or a pushed commit carries the
  trailer `CI: full`). A push to `next` usually runs the CI broker's
  selection of tests (docs/ci-broker.md, "On next"): green, it promotes
  nothing, neither `main` nor a release, since a test it skipped may be
  broken. The next full run promotes `next`'s head, which holds it, so
  `main` trails `next` by a day at most. The run's `ci-run` artifact says
  its mode; `cargo xtask promote <SHA> --run full|select` holds the rule
  (`run_promotes`, with its unit test).
- **It works on the exact commit CI validated**, the `commit` of the run's
  `ci-run` artifact (a nightly run tests `next`, its own head is `main`'s),
  never on whatever `next` points to when the promotion runs. A commit CI
  did not test never reaches `main`.
- When a fragment in `changelog.d/` asks for a release (a line
  `release: patch`, `minor` or `major` under its `kind:`), it commits
  "Release X.Y.Z" on top of that commit, as the bot: the CHANGELOG.md
  section of every pending fragment, the version (the strongest of what
  their kinds call for and what is asked; CONTRIBUTING.md, "Versions and
  releases"), the in-tree plugins' Helios range, the `AppStream` metadata
  and Cargo.lock. Fragments that ask for none wait: the commit alone is
  promoted.
- **The fallback:** a user-facing fragment that has waited 7 days (from
  the commit that added it to the commit promoted) is released anyway, by
  the next promotion, so a fix never waits for a feature.
- **The minor hold** (below, "Hotfix branch"): while `changelog.d/.hold`
  is on `next`, the promotion makes no release, the fallback included;
  `main` still fast-forwards.
- The release commit is refused unless it is the validated commit plus a
  version bump and nothing else; in Cargo.lock only the workspace's own
  versions may move. The survival scenarios are not run again: the full
  run ran them on the validated commit, and the bump changes no code.
- `main` fast-forwards to the release commit. `next` does too, in the same
  atomic push, if it still points at the validated commit. If `next` has
  moved, `main` still gets the release (the validated tree plus the bump)
  and the release is merged into `next` by a merge commit, so nothing
  pushed is rewritten and both carry the same version. The promotion of the
  newer commit then starts from that merge.
- The workflow pushes with its own token, which starts no workflow: the
  release commit and the merge do not rerun CI (they change versions
  only); the next push to `next` tests them with whatever it brings, and
  the next nightly run tests everything again.
- A branch started before a bump still carries the old version where it
  adds or moves a plugin: `cargo xtask check`, in CI on every pull
  request, fails when an in-tree plugin's Helios range is not the one the
  bump writes, or when Cargo.lock holds a workspace member at another
  version than its manifest. Its message says what to write; for the lock,
  `cargo update --workspace`. The branch's own CI fails, not `next`.

## Publishing: tagged by the promotion

The promotion that makes a release tags it `vX.Y.Z` and starts the release
workflow (`.github/workflows/release.yml`) with `publish` on: a tag pushed
with the workflow's token starts no workflow, a dispatch does. Nobody tags
by hand. Who decides is the coordinator, on the advice of the **release
keeper**, a merger agent kept for the release cycle (owner, 2026-11-13):
when `next`'s CI turns green with fragments waiting in `changelog.d/`, it
pins published egui-pop and egui_hud versions first (below, "egui-pop
and egui_hud: next follows next"), brings the snapshot images up to date
(below, "Snapshots before a release"), then runs the box's `release` job on `next` (`cargo xtask release`, checked
and the whole suite tested), says what a user would notice since the last
release and recommends none, a patch or a minor one. A "yes" is a
one-line fragment `kind: internal` with `release: patch` (or `minor`) in
a pull request the keeper merges once that job is green; it then follows
the promotion to the tag and the published release. It also debugs a red CI on
`next` first, before anything else (docs/next.md). Between releases the
keeper merges any backlog of pull requests nobody merged
(docs/next.md). Authors put no `release:` line in their own fragments.

## Hotfix branch

When `next` holds work that must ship together in the next minor version
(say 0.100), its releases are put on hold, and the patches of the current
minor version (0.99.x) come from a hotfix branch.

**The hotfix branch** `release-X.Y` starts at the tag `vX.Y.0`. A fix
lands on `next` first, through the gate, then is cherry-picked onto the
branch (`git cherry-pick -x`), its fragment given `release: patch`. The
promotion never runs there: the release is prepared on the box,
`cargo xtask bench-remote release branch=release-X.Y` (the survival
scenarios, the CHANGELOG.md section, the bump and Cargo.lock, then the
whole suite), its `out/release.patch` is applied on the branch and
committed "Release X.Y.Z". The owner tags `vX.Y.Z` on that commit and
pushes the tag, which starts the release workflow.

**The release workflow** publishes a tag that is on `main` or on the
hotfix branch of its own minor version (`release-0.99` for `v0.99.1`), and
refuses any other. A release is marked as the latest GitHub Release, and
the node image tagged `latest`, only when no newer version is out: a 0.99
patch made after 0.100.0 is not.

**The minor hold** is the file `changelog.d/.hold` on `next` (its name
starts with a dot, so it is no fragment):

```text
# comments and blank lines are ignored
reason: 0.100 ships the window-network overhaul as one release
lifted-by: the overhaul's last change, which removes this file
```

Both keys are required; `cargo xtask check` refuses a file without them.
While the file is there:

- `cargo xtask promote` makes no release, minor, major or patch, and the
  7-day fallback is suspended: `main` still fast-forwards to each commit a
  full run validated, and the fragments wait;
- a fragment that asks for a release is refused: by `cargo xtask check`,
  on every pull request, a `release: patch` with a pointer to the hotfix
  branch, a `minor` or `major` one until the hold is lifted; the promotion
  names it too and still makes no release;
- `cargo xtask release` refuses to run.

The change that removes the file lifts the hold, and the next promotion
releases every fragment that waited (those older than 7 days at once, by
the fallback). Before that, it deletes from `next` the fragments of fixes
already released from the hotfix branch, so the minor release does not
list them twice.

## egui-pop and egui_hud: next follows next

Helios's two libraries move with it (owner, 2026-11-15):

- **On `next`, Helios builds on egui-pop's `next` and egui_hud's `next`**,
  each by one git revision, in the root `Cargo.toml`'s one
  `[patch.crates-io]` table: every crate of a repository from the same
  commit, so the graph holds one egui-pop. `cargo xtask check` refuses
  two revisions of one repository; `cargo xtask deps-worlds` refuses an
  egui-family crate held twice, a git and a crates.io copy of one version
  included. `deny.toml` allows git sources from the quazardous
  organisation only.
- **A bump is a command, not a hand-written pull request:** `cargo xtask
  pin-bump --pr` moves every pin to the head of each `next` once every
  workflow run on that commit has completed with success (`ci.yml`,
  `Platforms` and any other; or to `egui-pop=REV egui_hud=REV`). While
  one still runs it says "not ready", exits with code 2 and opens
  nothing; a failed one is an error. It lets cargo move
  Cargo.lock for those crates only, checks the graph still holds one of
  each, and opens `chore/pin-bump-<revs>` into `next` with its test
  manifest (`lint`, helios-gui's whole `lib` and `it` suites, which
  compare every snapshot, and `journey`; `gui-snapshots` is no test, it
  rewrites the pictures and passes, so the body says how to refresh one a
  new revision changes on purpose); a branch already pushed for those
  revisions means nothing to do. Without `--pr` it changes the checkout
  and prints the body. The coordinator runs it when its watch sees
  egui-pop's or egui_hud's `next` turn green, and the pull request is
  merged like any other. No workflow polls the other repositories: that
  would cost GitHub Actions runs for nothing, and the watch already
  follows those `next`s.
- **A release builds on published crates only.** `cargo xtask pins
  --release` fails while any crate of the organisation comes from git;
  `cargo xtask release` (the box's `release` job) and the release
  workflow run it, and the promotion keeps a release asked for waiting
  (the commit alone moves to `main`, the fragments stay) until it passes.
  So the **release keeper cuts egui-pop's and egui_hud's releases
  first** (egui-pop, then egui_hud on that egui-pop), then lands one pull
  request into `next` that asks for those versions in Cargo.toml and
  removes their lines from `[patch.crates-io]`, and only then refreshes
  the snapshots and runs the `release` job below. From that pull request
  to the published tag the coordinator runs no `pin-bump`; once Helios's
  release is out, the next one puts the git pins back.

## Snapshots before a release

The snapshot tests compare screens with reference images committed under
each crate's `tests/snapshots/` (helios-gui, helios-controls-gallery).
Each pull request regenerates the images of the suites it touches
(docs/next.md), but a change to a shared piece (a widget, a colour, a
font) also moves images of suites it did not run: each pull request is
green alone and `next`'s `release` job turns red after the merges. So
before every release, the **release keeper** brings the images up to date
on `next`, each change explained, and only then runs the `release` job:

1. `cargo xtask bench-remote snapshots-refresh branch=next`. The box runs
   every snapshot suite (`cargo xtask snapshots filter`) with
   `UPDATE_SNAPSHOTS=1` in a **workspace** build, the features CI and the
   release build with (a crate drawn differently alone than in the
   workspace cannot hide here; `cargo xtask deps-worlds` refuses such a
   crate too), then `cargo xtask snapshots
   report`. Its `out/` holds `snapshots.md`: each image that changed, its
   pixels changed and its **likely cause**, the pull requests merged into
   `next` since the last tag (`since=REF` for another base) that touched
   what draws its suite (the suite's crate, the workspace crates it
   depends on, the data they read, Cargo.lock, the toolchain,
   kittest.toml); beside it `snapshots.json`, and under `snapshots/` the
   new images with their former versions (`.old.png`) and kittest's
   diffs (`.diff.png`).
2. **No image changed** (green, `No image changed.`): run the `release`
   job.
3. **Every image explained** (green): look at the diffs against the pull
   requests named, then `cargo xtask snapshots apply
   target/bench-remote/<id>/out`. It makes the branch
   `chore/snapshots-<version>` from the commit the job tested, in a
   worktree of its own, commits the images with a `kind: internal`
   fragment, pushes it and opens the pull request into `next` with the
   list as its body and a test manifest (`test-crate crate=<suite>` per
   suite). The keeper runs those jobs and merges it like any pull
   request, then runs the `release` job.
4. **An image unexplained** (red, exit 1): no pull request merged since
   the last tag touched what draws it, so regenerating it would hide a
   regression, and `apply` refuses the report. The release waits. Open its
   `.diff.png` and `.old.png`: find the change that moved it (a
   dependency, the box's image, a test that is not deterministic), file a
   ticket and fix the cause in the code; run the job again once the fix is
   on `next`. An image may be accepted unexplained only on the
   coordinator's word, by regenerating it in the fixing pull request with
   the reason in its body.

Only images past kittest's thresholds (`kittest.toml`: 400 pixels on
Linux) are rewritten, as a test run would fail on them; a smaller drift
stays in the committed image and in no report.

The likely cause is a best effort, by suite and not by image: a pull
request that touched any crate a suite draws with explains every image of
that suite. It catches a change that comes from outside the code (the
lock, the box, a flaky render) and names who to ask, not more.

## The release workflow

The release workflow checks the tag against the workspace version, then:

1. builds `helios`, `helios-node`, `helios-mcp`, `helios-gui` and the
   programs of the plugins Helios ships (`helios-darktable-library`) in
   release, on Ubuntu 22.04, so they need glibc 2.35 or newer;
2. packages them (`packaging/linux/release.sh`): a tarball that runs in
   place, an AppImage, and `SHA256SUMS`. Both carry `COPYING` (the GPLv3)
   and `THIRD-PARTY-LICENSES.txt` (the crates built in, by license, from
   `cargo deny list`). The AppImage tools (appimagetool and its static
   runtime) come from their GitHub releases, pinned by version and
   SHA-256; then three package pairs, .deb and .rpm (see "The .deb and
   the .rpm" below): the command line alone, `helios-cli_X.Y.Z_amd64.deb`
   and `helios-cli-X.Y.Z-1.x86_64.rpm` (`packaging/cli/packages.sh`,
   `SHA256SUMS-cli`); the desktop's `helios_X.Y.Z_amd64.deb` and
   `helios-X.Y.Z-1.x86_64.rpm` from the tarball
   (`packaging/linux/packages.sh`, `SHA256SUMS-packages`); and the
   headless node's `helios-node-X.Y.Z-1.x86_64.rpm` and
   `helios-node_X.Y.Z_amd64.deb` for a NAS (`packaging/node/release.sh`,
   `SHA256SUMS-node`; see [nas.md](nas.md)). All are built by nfpm,
   downloaded once (`packaging/linux/nfpm.sh`, pinned by version and
   SHA-256), with the same glibc floor of 2.35, the runner's;
3. tests them (`packaging/linux/smoke.sh`): in a bare Ubuntu 22.04
   container, with no Vulkan loader and no GPU, the tarball's `helios`
   says its version, imports a picture into a new vault and exports it as
   a JPEG through a network on the CPU; the AppImage starts and says its
   version; the packages, put in a local repository in clean containers,
   install by name with the distribution's apt or dnf, which must resolve
   the declared dependencies, `helios-cli` included
   (`packaging/linux/smoke-containers.sh`, `smoke-install.sh`): the three
   together on Fedora 44 and Debian 13, the desktop alone on Ubuntu 22.04
   and 24.04 and Rocky Linux 10, the node alone on Debian 12, Fedora 42
   and Rocky Linux 10, `helios-node` 0.94.0 upgraded on Debian 12 and
   Fedora 42; the desktop runs the tarball's smoke test from
   `/opt/helios` (`smoke-desktop.sh`), the node imports a folder
   (`packaging/node/smoke-node.sh`), and every package is removed with
   nothing left behind; Rocky Linux 9 refuses them all;
4. builds the same programs for Windows x86_64 (MSVC, `windows-latest`)
   and packages them (`packaging/windows/release.ps1`):
   `helios-X.Y.Z-windows-x86_64.zip`, a folder that runs where it is
   unpacked, with `COPYING`, `THIRD-PARTY-LICENSES.txt` and `README.md`,
   and `helios-X.Y.Z-windows-x86_64-setup.exe`, an installer of the same
   folder (see "The Windows installer" below);
6. tests the zip (`packaging/windows/smoke.ps1`) on a Windows runner,
   which has no GPU: `helios.exe` and `helios-gui.exe` say their version,
   `helios.exe` imports a picture into a new vault and exports it as a
   JPEG on the CPU; then the installer
   (`packaging/windows/smoke-installer.ps1`): a silent install into a
   temporary folder, the same tests from the installed folder, a silent
   uninstall, and a check that the files, the Start menu entry and the
   entry in Settings are gone;
7. builds the Flatpak (`packaging/flatpak/build.sh`) from the same
   source, as a single-file bundle
   `io.github.quazardous.Helios-X.Y.Z-x86_64.flatpak`, and tests it in
   the same job (`packaging/flatpak/smoke.sh`), with no GPU and no
   display: installed for the user, the command line in the sandbox says
   its version, imports a picture and exports it on the CPU, the window's
   program says its version (see "The Flatpak" below). The job runs in
   Flathub's builder image (`ghcr.io/flathub-infra/flatpak-github-actions`,
   the tag of the manifest's runtime), which brings flatpak-builder and
   everything the script needs, so it installs nothing from Ubuntu's
   archive. Its Flathub fetches (adding the remote, installing the
   runtime, the SDK and its Rust extension, installing the bundle with its
   runtime) are tried up to 3 times, 30 then 60 seconds apart; from the
   second try, `flatpak install` and `update` skip static deltas
   (`--no-static-deltas`), so a delta Flathub serves broken (a 503 on its
   superblock) is replaced by the objects themselves;
7. builds the headless node alone (`helios-node` and `helios`) static,
   for `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`
   (job `node-musl`), with [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild)
   (MIT or Apache-2.0) and [zig](https://ziglang.org) (MIT) as the C
   compiler and linker: build tools, nothing of theirs is linked in. It
   packages them (`packaging/node/tarball.sh`) as
   `helios-node-X.Y.Z-linux-{x86_64,aarch64}-musl.tar.gz` and tests them
   (`packaging/node/smoke-musl.sh`) in an Alpine container (no glibc) and
   a Debian 10 one (glibc 2.28), the aarch64 build under QEMU: both
   programs say their version, `--print-config` runs, three pictures are
   imported;
8. publishes the release, then attaches each bundle by its own job (see
   "Publishing: the release, then its bundles" below);
9. builds the node's image for linux/amd64 and linux/arm64 from the
   static tarballs (`packaging/node/Dockerfile`, job `node-image`), and,
   once the Release is out, pushes it as
   `ghcr.io/quazardous/helios-node:X.Y.Z` and `:latest` (tried twice, a
   minute apart); a dry run builds it without pushing;
10. opens the winget-pkgs pull request for the new installer once it is
    attached (see "winget" below), when the `WINGET_TOKEN` secret is set.

Nothing else is needed at run time: the catalogues, templates, module
declarations and the shipped plugins' manifests are compiled into the
programs. The plugins' programs sit beside `helios-gui`, which writes their
folders into its cache on first use. Vulkan comes from the system: without
a loader or a driver, Helios processes on the CPU.

The workflow also runs by hand (Actions, "release", "Run workflow"), with
a tag and `publish`. With `publish` off, the default, it is a dry run: it
builds, packages and tests, and keeps the files as the run's artefacts,
without creating a Release. With `publish` on, it builds the tag given,
which must exist and match the workspace version. A dry run from the
command line, of the branch it is started on:

```bash
gh workflow run release.yml -R quazardous/helios --ref next -f tag=v0.0.0-dry
```

Each package's files, the Flatpak bundle among them (artefact
`helios-X.Y.Z-flatpak-x86_64`) and the .deb and .rpm packages (in
artefact `helios-X.Y.Z-linux-x86_64`), are then the run's artefacts.

## Publishing: the release, then its bundles

Decided 2026-12-04, after 0.99's publish was skipped twice because
Flathub's CDN failed the Flatpak job while every other job was green:
the release and its bundles are published apart, so one bundle that
fails holds nothing else back.

**The release** (job `publish`) is the tag's GitHub Release, titled
"Helios X.Y.Z", with the version's CHANGELOG.md section as its notes and
GitHub's source archives. It attaches no file. It goes out once **the
release is good**, which is: the Linux build (`build-linux`: the tag
matches the workspace version, the release guard found published crates
only, the CHANGELOG section exists, everything builds and packages) and
its smoke tests (`smoke-linux`: the tarball, the AppImage and the .deb
and .rpm packages work as users get them). Linux is the reference
platform; Windows, macOS, the static node and the Flatpak are bundles.
Run again, `publish` leaves a Release already out as it is.

**The bundles** are each attached by a job of their own, which needs
`publish` and the bundle's own build and smoke test, and runs
`packaging/release/attach.sh`:

| Bundle | Attach job | Needs | Files |
|---|---|---|---|
| `linux` | `attach-linux` | `publish` | the tarball and the AppImage |
| `packages` | `attach-packages` | `publish` | the .deb and .rpm of helios-cli, helios and helios-node |
| `windows` | `attach-windows` | `build-windows`, `smoke-windows` | the zip and the installer |
| `macos` | `attach-macos` | `macos` | the disk image |
| `musl` | `attach-musl` | `node-musl` | the static node's tarballs |
| `flatpak` | `attach-flatpak` | `flatpak` | the Flatpak bundle |

Two more jobs follow without attaching files: `node-image` (needs
`node-musl` and `publish`) pushes the node's image, and `winget` (needs
`attach-windows`) opens the winget-pkgs pull request from the attached
installer.

Each attach job checks its files against its build's checksums, uploads
them, then the bundle's checksum part `SHA256SUMS-BUNDLE`, replacing what
an earlier attempt left; each call to GitHub is tried 3 times. It then
rewrites the Release's `SHA256SUMS` as all the parts' lines, and removes
its bundle from the notes' **Still coming** list, which `publish` writes
with one line per bundle (the whole list goes once it is empty). Attach
jobs run in parallel and may rewrite at the same moment, so each repeats
the rewrite until two looks in a row find nothing to change (GitHub's
`concurrency` cannot serialise them: it keeps one pending job per group
and cancels the others). A bundle that never lands stays listed as
coming.

**Rerunning a bundle.** A bundle job that failed (a Flathub outage for
the Flatpak, say) is rerun alone once the cause is gone; rerunning its
build job reruns its attach job after it, and nothing else. An attach
job can also be rerun alone, any number of times:

```bash
gh run view RUN -R quazardous/helios --json jobs \
  -q '.jobs[] | "\(.databaseId) \(.name) \(.conclusion)"'
gh run rerun RUN -R quazardous/helios --job JOB
```

| Bundle that failed | Rerun the job |
|---|---|
| Linux tarball, AppImage | `attach-linux` |
| .deb and .rpm | `attach-packages` |
| Windows | `build-windows` (or `smoke-windows`, or `attach-windows` when only the upload failed) |
| macOS | `macos` (or `attach-macos`) |
| static node | `node-musl` (or `attach-musl`); `node-image` follows |
| Flatpak | `flatpak` (or `attach-flatpak`) |
| node image | `node-image` |
| winget | `winget` |

A red `build-linux` or `smoke-linux` means no release: fix and rerun
them, and `publish` and every attach job follow.

**Which code is built.** Dispatched by hand with `publish` on, the
workflow file comes from the ref it is started on, but every build job
checks out the tag (`ref: TAG`), so the tag's code is built, with the
tag's packaging scripts; `build-linux` also refuses a tag that does not
match its workspace version. Only the attach jobs take
`packaging/release/attach.sh` from the workflow's own commit, so a tag
older than the script is attached the same way. A fix to a packaging
script (the Flathub retries, say) therefore reaches a release only
through a tag that carries it.

## When GitHub's CI is down

The bench box prepares a release instead (`cargo xtask bench-remote
release branch=next`): survival, the CHANGELOG section, the bump and
Cargo.lock, tested, as `out/release.patch`, which is committed as
"Release X.Y.Z" on a branch from `next` and merged into it. The release
workflow can also run by hand, as above, once Actions is back.

## The .deb and the .rpm

Linux packages come in three, built by
[nfpm](https://nfpm.goreleaser.com), each as a .deb (Debian, Ubuntu) and
an .rpm (Fedora, RHEL and its rebuilds), with no conflict between them:

| Package | Ships | Requires |
|---|---|---|
| `helios-cli` (`packaging/cli/nfpm.yaml`) | `/usr/bin/helios`, the command line | nothing of Helios |
| `helios`, the desktop (`packaging/linux/nfpm.yaml`) | the tarball's folder, the window, its desktop entry | `helios-cli`, same version |
| `helios-node` (`packaging/node/nfpm.yaml`, see [nas.md](nas.md)) | the headless node, its service and config | `helios-cli`, same version |

The desktop's `helios_X.Y.Z_amd64.deb` and `helios-X.Y.Z-1.x86_64.rpm`
hold the tarball's folder as it is:

- `/opt/helios`: the programs in `bin/`, `COPYING`,
  `THIRD-PARTY-LICENSES.txt`, `README.md`;
- `/usr/bin/helios-gui`: a link to the window's program;
- `/usr/share/applications`, `/usr/share/icons/hicolor` and
  `/usr/share/metainfo`: the desktop entry, the icons and the AppStream
  metainfo.

It installs beside the Flatpak and the AppImage. Helios links no library
of darktable's, so nothing clashes with the distribution's darktable.

0.94.0's `helios-node` shipped `/usr/bin/helios` itself. The
`helios-cli` .deb replaces and breaks `helios-node` before 0.95, so apt
hands the file over on upgrade; in the .rpm, the new `helios-node` no
longer owns it, and dnf moves it within the upgrade's transaction. The
smoke test upgrades 0.94.0 both ways.

The programs link only the C library and libgcc_s; the window's program
loads the rest when it starts: the Vulkan and EGL loaders, the Wayland and
X11 client libraries, xkbcommon. The packages require them, by package
name in the .deb, by soname in the .rpm (the same on Fedora and RHEL), and
require glibc 2.35, the node's floor: Fedora 36+, RHEL / Rocky / Alma
10, Debian 12, Ubuntu 22.04. The .rpm requires it by the glibc package's
version as well as by the soname, as RHEL 9's glibc 2.34 exports
backported 2.35 symbols: Rocky Linux 9 refuses the package, which the
smoke test checks. `packages.sh` refuses programs that need a newer
glibc (`packaging/node/glibc-floor.sh`). They recommend
`xdg-desktop-portal` (the file dialogs) and `mesa-vulkan-drivers`. The smoke test checks each library is
present once the package is installed in a clean container.

There is no apt or dnf repository yet: a version is installed by
downloading it, with `helios-cli` of the same version in the same
command (`sudo apt install ./helios_X.Y.Z_amd64.deb
./helios-cli_X.Y.Z_amd64.deb`, `sudo dnf install
./helios-X.Y.Z-1.x86_64.rpm ./helios-cli-X.Y.Z-1.x86_64.rpm`).

## The Windows installer

`helios-X.Y.Z-windows-x86_64-setup.exe` is built with
[Inno Setup](https://jrsoftware.org/isinfo.php) 6 from
`packaging/windows/helios.iss`. Inno Setup was chosen because it makes a
per-user installer (no administrator, no UAC prompt) with a Start menu
entry and an uninstaller from one short script, runs on GitHub's Windows
runners (installed with Chocolatey when the image lacks it) and needs no
.NET or WiX toolchain; it is a build tool only, nothing of it is linked
into Helios.

The installer:

- installs for the current user into `%LOCALAPPDATA%\Programs\Helios`
  (the folder can be changed), with the same files as the zip;
- adds a "Helios" Start menu entry, and a desktop one if asked;
- registers an uninstaller, listed in Settings, Apps; uninstalling
  removes the programs and the entries, and leaves the libraries,
  settings and caches in the user's folders alone;
- installs over an earlier version (the same `AppId`), closing a running
  Helios first.

It runs silently for scripted installs:

```powershell
.\helios-X.Y.Z-windows-x86_64-setup.exe /VERYSILENT /SUPPRESSMSGBOXES [/DIR="C:\path\Helios"]
& "$env:LOCALAPPDATA\Programs\Helios\unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES
```

`helios-gui.exe` is a window program: started from the Start menu or
Explorer, no console opens beside it; started from a terminal, it prints
to that terminal (`--version`), though the prompt does not wait for it.
Its icon, version information and manifest (per-monitor DPI awareness,
paths longer than 260 characters) are embedded at build time
(`crates/helios-gui/build.rs`). Neither the installer nor the programs
are signed yet, so SmartScreen warns on first start.

## winget

Helios is published on the Windows Package Manager as `Quazardous.Helios`,
from the installer above (unsigned, decided 2026-11-12: no code signing
for now, winget only):

```powershell
winget install Quazardous.Helios
```

The manifests live in
[microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs), under
`manifests/q/Quazardous/Helios/X.Y.Z/`. `packaging/winget/` holds the
first set, for 0.77.0, in that same layout (schema 1.9.0): the version,
the default locale (en-US) and the installer manifest. The installer
manifest says what the Inno Setup script makes: `InstallerType: inno`,
`Scope: user` (per-user, no elevation), silent switches
`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-` (`/SILENT …` with
progress), the `ProductCode` `{833F5226-CF08-47A0-BF08-0B2A9389FFC3}_is1`
(the script's `AppId` plus `_is1`, the key Inno Setup registers the
uninstaller under), and the setup.exe URL and SHA-256 from the release's
`SHA256SUMS`.

Each tagged release then updates it on its own: the release workflow's
`winget` job, after `publish`, runs
[winget-releaser](https://github.com/vedantmgoyal9/winget-releaser)
(pinned by commit), which takes the manifests of the previous version in
winget-pkgs, swaps in the new setup.exe, its SHA-256 and the release notes
link, and opens the pull request on microsoft/winget-pkgs from the
`quazardous` fork. Microsoft's validation pipeline and moderators then
merge it, usually within a few days. Without the `WINGET_TOKEN` secret the
job leaves a notice in the run and does nothing, and likewise while
`Quazardous.Helios` is not in winget-pkgs yet (the first submission, made
by hand, still waiting to be merged: there are no previous manifests to
update); it never fails the
release (the Release is already published when it runs). Its version of
winget-releaser is bumped by hand, to a reviewed commit.

### Setting it up (once, by the owner)

1. Fork [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs)
   under the `quazardous` account (the job opens its pull requests from
   that fork).
2. Create a **classic** personal access token (fine-grained tokens are not
   supported by winget-releaser) with the `public_repo` scope. Adding the
   `workflow` scope lets it sync the fork when winget-pkgs changes its own
   workflows; without it, a sync that fails is done by hand from the
   fork's page ("Sync fork"), then the job rerun.
3. Store it as the repository secret `WINGET_TOKEN` (Settings, Secrets and
   variables, Actions).

### The first submission

winget-releaser updates a package; it cannot create one. The first version
is a manual pull request to microsoft/winget-pkgs adding
`packaging/winget/manifests/q/Quazardous/Helios/0.77.0/` at the same path,
opened by the coordinator once the owner agrees. Until it is merged, the
`winget` job of a new release fails (no previous version to start from);
until then the job leaves a notice and ends without failing.

The `winget manifest` workflow (`.github/workflows/winget-manifest.yml`)
checks them on a Windows runner whenever they change (and by hand):
`winget validate`, then the manifest's installer, hash-checked and run with
the manifest's silent switches, then its uninstall entry.
`winget install --manifest` itself hangs on the hosted runner, so that
step stays a manual one on Windows. By hand on Windows (once, as
administrator: `winget settings --enable LocalManifestFiles`):

```powershell
winget validate --manifest packaging\winget\manifests\q\Quazardous\Helios\0.77.0
winget install --manifest packaging\winget\manifests\q\Quazardous\Helios\0.77.0
```

## The Flatpak

`io.github.quazardous.Helios-X.Y.Z-x86_64.flatpak` is built by
`packaging/flatpak/build.sh` from the manifest
`packaging/flatpak/io.github.quazardous.Helios.yml`:

- on the freedesktop runtime 26.08, with the SDK's Rust extension
  (`rust-stable`, a Rust at least as new as `rust-toolchain.toml`'s);
- from source, with no network during the build, as Flathub requires: the
  crates are listed with their checksums in `cargo-sources.json`, which
  the script generates from `Cargo.lock` with flatpak-builder-tools' cargo
  generator (pinned by commit and SHA-256) and does not commit, so it
  never drifts from the lock file. Repackaging the release tarball's
  programs would be quicker to build, but Flathub accepts prebuilt
  binaries only for programs whose source is not available, so the
  bundle is built the way Flathub will build it;
- with the desktop entry, the icons and the AppStream metadata
  (`packaging/linux/io.github.quazardous.Helios.metainfo.xml`, also in the
  tarball; `cargo xtask release` adds each release to it).

Install and run it:

```bash
flatpak install --user io.github.quazardous.Helios-X.Y.Z-x86_64.flatpak
flatpak run io.github.quazardous.Helios                     # the window
flatpak run --command=helios io.github.quazardous.Helios --help   # the command line
```

The runtime comes from Flathub (the bundle points to it); add Flathub
first if it is not there:
`flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo`.

What the sandbox lets Helios do, and why:

| Permission | Why |
|---|---|
| `--socket=wayland`, `--socket=fallback-x11`, `--share=ipc` | the window, on Wayland or, without it, X11 |
| `--device=dri` | the GPU, for the window and Vulkan processing |
| `--share=network` | the AI model providers: Ollama on this machine or the network, online APIs. Helios works without them |
| `--filesystem=xdg-pictures`, `/run/media`, `/media` | the photos: the Pictures folder and removable media (cards, disks), read and written (imports, exports, backups) |
| `--filesystem=xdg-config/darktable:ro` and darktable's Flatpak settings, read only | importing a darktable library |
| `--talk-name=org.freedesktop.Notifications` | the desktop's notifications |

Helios picks folders with its own picker, not the desktop's file chooser
portal, so a folder outside these is not seen until it is granted:

```bash
flatpak override --user --filesystem=/path/to/photos io.github.quazardous.Helios
```

Known gaps of the sandbox: the darktable import cannot tell whether a
darktable outside the sandbox still runs (its process is not visible), so
close darktable before importing; a local program set as an AI provider
(segmentation) and the Ollama setup run inside the sandbox, where the
host's programs are not; a library or vault outside the folders above
needs an override. Helios is not on Flathub: Flathub's policy refuses
AI-assisted manifests and agent-made submissions, so the bundle on each
release is the Flatpak channel (see the ROADMAP's "Distribution").

**The development app** (2026-11-15). "Helios Dev" on the maintainers'
desktops is the same Flatpak built from any branch under its own id,
`io.github.quazardous.Helios.Devel`: `HELIOS_FLATPAK_DEVEL=1
packaging/flatpak/build.sh build VERSION …` generates its manifest from
the release one (its id, its version `X.Y.Z-dev.N+<commit>` given to the
build, its desktop entry, metainfo and icons renamed to that id, named
"Helios Dev", opening no file types). The bench box's `flatpak-devel` job
builds it and `cargo xtask install-dev` installs it with `flatpak install
--user` (CONTRIBUTING.md, "A dev build on the desktop"); it installs
beside the release app, with its own data in `~/.var/app/<id>`. Its
permissions are the release app's, unchanged, so what maintainers run
daily is what the release ships; it needs none more:

- the node: helios-gui starts helios-node inside the same sandbox, and
  their socket is in the sandbox's own `$XDG_RUNTIME_DIR`;
- Google's sign-in: the loopback the browser returns to is a port on
  127.0.0.1 (`--share=network`), and the browser opens through the
  desktop portal, open to every Flatpak; the OAuth client comes from
  `flatpak override --user --env=…`, which `install-dev` sets from
  `~/.config/environment.d/helios.conf`;
- photo folders: `xdg-pictures`, `/run/media` and `/media`, as above;
  other folders take an override (`--filesystem=PATH
  io.github.quazardous.Helios.Devel`).

The box's `flatpak-devel-gui` job runs the bundle in a headless
compositor with only these permissions: it starts, opens a library, the
import window lists a folder of `~/Pictures`, and importing it goes
through helios-node.

## macOS

The workflow also builds Helios for macOS on Apple silicon (arm64), in
its `macos` job on GitHub's `macos-15` runner. A red `macos` job does not
hold the Release back: the Release then ships without the disk image.

- It builds the same programs as on Linux and Windows for
  `aarch64-apple-darwin`. Helios links no C library of darktable's (its
  processing is ported to Rust), and the C its crates carry (the bundled
  SQLite and the like) builds with the runner's Xcode command line tools:
  no Homebrew package is needed. The programs link only system libraries
  and frameworks; `release.sh` would copy any other library into
  `Contents/Frameworks` and repoint the programs at it. The GPU goes
  through wgpu's Metal backend; without a usable GPU Helios processes on
  the CPU.
- `packaging/macos/release.sh` builds `Helios.app`: `Info.plist`
  (`packaging/macos/Info.plist`, bundle id `io.github.quazardous.Helios`,
  the workspace version), an `.icns` icon made from the Linux icon set,
  every program side by side in `Contents/MacOS` (`helios-gui` is the
  app's executable; Helios finds its other programs and bundled plugins
  beside it), the licences in `Contents/Resources`. It wraps the app in
  `helios-X.Y.Z-macos-arm64.dmg` (with a link to Applications, `COPYING`,
  `THIRD-PARTY-LICENSES.txt` and `README.md`) and writes
  `SHA256SUMS-macos`, which `publish` adds to `SHA256SUMS`.
- `packaging/macos/smoke.sh` mounts the image read-only, checks the app's
  `Info.plist`, icon and signature, then runs from the mounted app, with
  no display session: both programs say their version, `helios` imports a
  picture into a new vault and exports it as a JPEG.

### Signing and notarisation

Without secrets the programs and the app are signed ad hoc only (Apple
silicon runs nothing unsigned): Gatekeeper refuses the first start until
the user confirms it (README.md, "Download"). The job signs with a
Developer ID and notarises when these repository secrets are set; each is
checked, and the step is skipped with a notice when it is missing:

| Secret | What |
| --- | --- |
| `MACOS_CERTIFICATE_P12` | the Developer ID Application certificate and its private key, exported as `.p12`, base64-encoded |
| `MACOS_CERTIFICATE_PASSWORD` | the `.p12`'s password |
| `APPLE_NOTARY_KEY_P8` | an App Store Connect API key (`.p8`), base64-encoded, for `notarytool` |
| `APPLE_NOTARY_KEY_ID` | that key's id |
| `APPLE_NOTARY_ISSUER_ID` | that key's issuer id |
| `APPLE_ID`, `APPLE_APP_PASSWORD`, `APPLE_TEAM_ID` | instead of the API key: an Apple ID, an app-specific password and the team id |

With the certificate, the code is signed with the hardened runtime and a
secure timestamp; with notary credentials too, the disk image is
submitted to Apple's notary service and the ticket stapled to it. That
path has not run yet (no Developer account): expect a first fix when the
secrets arrive.

The window behaviour follows macOS: the global menu bar, and the app
staying open with no window (docs/design/windows.md).

## Checking a download

Download `SHA256SUMS` beside the files (each bundle's lines are also in
its own `SHA256SUMS-BUNDLE`), then:

```bash
sha256sum --ignore-missing -c SHA256SUMS
```

On Windows, in PowerShell, compare the line of `SHA256SUMS` for the zip
or the installer with:

```powershell
(Get-FileHash helios-X.Y.Z-windows-x86_64-setup.exe).Hash.ToLower()
```

Each file downloaded should say `OK` (or match): it is the file the release workflow
built and attached.
