kind: internal

The "Helios Dev (home)" desktop build runs on its own data, settings, caches and logs (under `helios-dev/home/`), never the real library, and does not hand over to a released Helios already running; the five latest installs stay (`--keep N`, `HELIOS_DEV_KEEP`), `install-dev --home --use VERSION` switches back to one, and the tester installs `next`'s build after every green round.
