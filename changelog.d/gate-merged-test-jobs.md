kind: internal

`cargo xtask gate` merges its batch's manifests before submitting: each job named by several pull requests runs once, the guard filters included, and a crate's `test-crate` lines run as one job per target kind with all their filters. The report says which pull request asked each filter, and a red job points at the pull request whose filter failed, or names every pull request of the job as a suspect when the log shows no failing test.
