kind: internal

A minor hold (`changelog.d/.hold`) stops releases from `next`, the 7-day fallback included, while `main` still fast-forwards; a fragment asking for a release is refused, a patch pointed to the hotfix branch `release-X.Y`. The release workflow publishes a tag that lives on main or on its hotfix branch, and marks it latest only when no newer version is out.
