kind: internal

CI hygiene: the workflows use the Node 24 majors of GitHub's own actions (`checkout` v7, `upload-artifact` v7, `download-artifact` v8, `cache` v6), so the Node 20 deprecation notice goes; `pin-project-lite` moves off its yanked 0.2.17; `deny.toml` drops the git organisation allowance no dependency uses since the git pins went (its comment says how to put it back).
