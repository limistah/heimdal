# Branch rules

| Branch | Takes | Enforced |
|---|---|---|
| `dev` (default) | Pull requests | Pull request with a review (admins can override); no force pushes, no deletion |
| `master` | Pull requests from `dev`, and hotfixes | The same |
| `release` | Pull requests from `master` only | Pull request that passes "Check the release"; merge commits only; no pushes, force pushes or deletion. Applies to admins too |
| Tags `v*` | Created by the release workflow | Can't be moved or deleted |

Merging into `release` publishes a version: see [Releasing heimdal](RELEASE_STRATEGY.md).

## Why publishing hangs on a branch and not on a tag

GitHub runs a workflow as it is in the commit that was pushed. With releases started by tags, anyone able to push a tag could put it on any commit, with any workflow in it, and publish with this repository's secrets. So:

- No workflow starts on a tag.
- What publishing to crates.io and Homebrew needs is only available to the `release` branch, through the `release` [environment](https://github.com/limistah/heimdal/settings/environments). Workflows on a tag or another branch can't use it, not even old versions of the release workflow.
- There is no crates.io token. crates.io accepts only `release.yml` running in that environment, and gives it a token that lasts minutes.

What this doesn't cover: GitHub lets anyone with write access to the repository create a release page by hand and attach files to it, and `install.sh` downloads from there. So give write access only to people you'd let publish heimdal.

## Setting it up

Done on 2026-12-28, and kept here to check or restore it. The rules for `release` and the tags are in [`rulesets`](rulesets). With an admin's `gh`:

```bash
repo=repos/limistah/heimdal

# The branch, starting at the last release
gh api $repo/git/refs -f ref=refs/heads/release -f sha=$(git rev-parse 'v3.4.1^{commit}')

# Rules for the branch and for tags
gh api $repo/rulesets --input .github/rulesets/release-branch.json
gh api $repo/rulesets --input .github/rulesets/release-tags.json

# The environment, for the release branch only
gh api -X PUT $repo/environments/release --input - <<< \
  '{"deployment_branch_policy": {"protected_branches": false, "custom_branch_policies": true}}'
gh api $repo/environments/release/deployment-branch-policies -f name=release -f type=branch
```

- **crates.io:** in the crate's [settings](https://crates.io/crates/heimdal/settings), add a trusted publisher for GitHub: owner `limistah`, repository `heimdal`, workflow `release.yml`, environment `release`.
- **Homebrew:** `HOMEBREW_TAP_TOKEN` is a secret of the `release` environment, not of the repository. Use a fine-grained token that can only write the contents of `limistah/homebrew-tap`.
- **No repository secrets for publishing.** Any workflow on any branch or tag can read those, so a token kept there undoes all of this.

A branch named `release` can't exist next to branches named `release/…`, so use another prefix for those.
