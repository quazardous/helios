kind: internal

The merge train no longer calls a red flaky when a bisect half never ran the failing test: every later round runs the red's failing tests (its whole target when the log names none), added to a half whose own filters skip them, so the half that holds a deterministic red is blamed.
