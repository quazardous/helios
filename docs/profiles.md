# Profiles

A profile is one switch that gives Helios a separate set of data: its own
settings, layout, caches, logs and library. Use it to try a development
build, a test or a demonstration without touching your real library and
settings.

```bash
helios-gui --profile test                         # everything apart, a library of its own
helios-gui --profile test --library-root ~/Photos # the real library, separate settings, layout and logs
HELIOS_PROFILE=test helios-gui                    # the same as --profile test
helios-gui                                        # the default profile: Helios as always
```

Not to be confused with a *layout profile* (darktable, Lightroom...: how the
interface behaves), which you choose in the settings and which is saved
inside a profile's configuration.

## Choosing a profile

- `--profile NAME`, else the `HELIOS_PROFILE` variable, else `default`.
- A name is 1 to 40 lowercase letters, digits, `-` or `_`, starting with a
  letter or a digit (`dev-home`, `test_2`). Anything else is refused
  (exit code 2) before anything opens: a mistyped name never falls back to
  the real data.
- `default` is Helios's usual folders, exactly as without the flag.
- Profiles work on Linux and the BSDs. Elsewhere a profile other than
  `default` is refused for now.

## Where a profile keeps its files

A profile moves Helios's four user folders (see
[file-layout.md](file-layout.md)) into `helios-profiles/NAME/` in each XDG
base directory:

| Kind | Default profile | Profile `NAME` |
|---|---|---|
| config | `~/.config/helios` | `~/.config/helios-profiles/NAME/helios` |
| data (the library) | `~/.local/share/helios` | `~/.local/share/helios-profiles/NAME/helios` |
| state (logs, crash reports) | `~/.local/state/helios` | `~/.local/state/helios-profiles/NAME/helios` |
| cache | `~/.cache/helios` | `~/.cache/helios-profiles/NAME/helios` |

Each base follows its `XDG_*_HOME` variable when it is set. Deleting a
profile is deleting its four `helios-profiles/NAME` folders.

Helios does this by setting the four `XDG_*_HOME` variables of its own
process as it starts, so every part of Helios that reads them follows; the
values they had are kept in `HELIOS_PROFILE_BASE_*`. A Helios started by
this one (a workspace's window, a restart) runs on the same profile.
Programs Helios starts in turn (a browser opened for a sign-in, a file
manager) inherit those variables too.

## The library

A profile other than `default` opens, in this order:

1. `--vault FILE`, or `--library-root DIR`, when given;
2. the library the profile remembers (one chosen in it before);
3. its own library, `library.db` in the profile's data folder, made there
   on the first launch.

`HELIOS_LIBRARY_ROOT` is not read in a profile other than `default`, so a
variable set for the real library never leaks into a test profile.

## Seeing the profile

A profile other than `default` shows its name in the window's title
(`Helios [test]`) and a symbol (◈, in the warning colour) at the start of
the status bar, whose tooltip names the profile and says it has its own
settings, layout, caches, logs and library.

## One Helios per profile

A second launch hands its files to the Helios already running on the
same profile. Two profiles run side by side: a `--profile test` launch
never hands over to the default profile's Helios.

## The command line

`helios-gui --help` prints the usage and `--version` the version; both
exit at once without opening a window or creating a folder. An unknown
option is refused with the usage and exit code 2. What the desktop passes
is accepted: files and `file://` URIs, `helios:` links, `--new-instance`.
After `--`, every argument is a file, even one starting with `-`.

## The development build

`cargo xtask install-dev --home` installs "Helios Dev (home)", which runs
on the `dev-home` profile. Its four folders are links to the folders the
home install used before profiles (`~/.local/share/helios-dev/home/config`,
`data`, `state`, `cache`), so the data already there stays in use and
nothing moves. An older build switched back to (`install-dev --home --use
VERSION`) that does not know `--profile` gets the `XDG_*` variables
pointing at the same folders instead.
