kind: internal

`cargo xtask gate` with several pull requests is now a merge train: one box run of their manifests' union, and on red a bisection that merges every green part as soon as it is proven, reruns a lone red once to tell a flaky failure, and names the culprit with its failing job and tests. A conflicting pull request is dropped and the train goes on; a cross-cutting one runs its whole suites. `gate N` alone is unchanged.
