kind: internal

The bench box's scenarios start where a set-up user does: the first-run setup wizard is given a throwaway library folder and finished over the agent socket before each scenario, and the import window scenario waits for the import's own end (`helios.library.imported`), the window's import being the node's promise, not a job.
