kind: added

`helios-gui --profile NAME` (or `HELIOS_PROFILE=NAME`) runs Helios on a separate set of settings, layout, caches, logs and library in one switch, combined with `--library-root` to use the real library with separate settings; a profile other than the default shows its name in the title bar and the status bar. `--help` and `--version` print and exit without opening a window, and an unknown option is refused with the usage instead of opening Helios on the real data. The "Helios Dev (home)" build now runs on the `dev-home` profile, its earlier data kept.
