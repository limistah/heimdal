# Releasing heimdal

Work goes into `dev`. A release is `dev` merged into `master`, then a tag on `master`. Pushing the tag does the rest.

```
feature PRs → dev → PR "Release vX.Y.Z" → master → tag vX.Y.Z → published
```

## Version numbers

Semantic Versioning, starting from the last **published** version:

- **Patch** (3.5.0 → 3.5.1): only bug fixes
- **Minor** (3.5.0 → 3.6.0): new features
- **Major** (3.5.0 → 4.0.0): existing setups need changes to keep working

## Steps

### 1. Get everything into `dev`

Merging a PR only puts it in `dev` if its base **is** `dev`. A stacked PR merged into another feature branch goes no further. To check that nothing is missing:

```bash
gh pr list --state merged --limit 30 --json number,title,baseRefName \
  --jq '.[] | select(.baseRefName != "dev" and .baseRefName != "master")'
```

For anything listed, make sure its code is in `dev`.

### 2. Prepare the release on `dev`

In one PR into `dev`:

- Set `version` in `Cargo.toml`, then run `cargo check` to update `Cargo.lock`.
- In `CHANGELOG.md`, rename `[Unreleased]` to `[X.Y.Z] - YYYY-MM-DD` and add an empty `[Unreleased]` above it. Start with what users must know before upgrading.

### 3. Merge `dev` into `master`

Open a PR from `dev` to `master` titled "Release vX.Y.Z". Wait for CI, then use a **merge commit**. Squashing makes the two branches drift apart.

CI can show a macOS job as failed when it was only cancelled after waiting for a runner. Re-run it.

If packaging changed, run the "Build Packages" workflow by hand with the last released version; it builds the `.deb`, `.rpm` and `.apk` without publishing.

### 4. Tag

```bash
git fetch origin
git show origin/master:Cargo.toml | grep -m1 ^version   # must be X.Y.Z
git tag vX.Y.Z origin/master
git push origin vX.Y.Z
```

**This can't be undone:** a version on crates.io can be yanked but never replaced.

### 5. Check and announce

- The [Release workflow](https://github.com/limistah/heimdal/actions/workflows/release.yml) is green.
- `brew update && brew upgrade heimdal && heimdal --version`
- Publish the wiki changes for this version. The wiki has no pull requests and goes live on push, so they wait on a branch until now.
- Optionally, post in GitHub Discussions.

## What the tag does

`.github/workflows/release.yml` runs these in order, and stops if one fails:

1. Checks that the tag matches `Cargo.toml`
2. Lints and tests
3. Builds macOS (ARM, Intel) and static Linux (x86_64, ARM64) binaries
4. Creates the GitHub release with the binaries and `checksums.txt`
5. Then, independently of each other:
   - publishes to crates.io
   - updates the formula in [homebrew-tap](https://github.com/limistah/homebrew-tap)
   - builds the `.deb`, `.rpm` and `.apk` and adds them to the release

Nothing is published before step 4.

## When something fails

- **Before the GitHub release exists:** re-run the failed jobs. If the code needs a fix, delete the tag (`git push origin :vX.Y.Z`), fix it through `dev` and `master`, and tag again.
- **After it exists:** re-run only the failed job. If the code needs a fix, release the next patch version.

## Hotfixes

Branch from `master`, fix and set the patch version, open a PR into `master`, tag as above, then merge `master` back into `dev`.

## Secrets

In Settings → Secrets → Actions:

| Secret | For |
|---|---|
| `CARGO_REGISTRY_TOKEN` | Publishing to [crates.io](https://crates.io/settings/tokens) |
| `HOMEBREW_TAP_TOKEN` | Pushing to `limistah/homebrew-tap` |

## Where people get heimdal

| Channel | Updated by |
|---|---|
| GitHub releases and `install.sh` | The tag |
| Homebrew (macOS) | The tag |
| crates.io | The tag |
| `.deb`, `.rpm`, `.apk` on the GitHub release | The tag |
| [apt-repo](https://github.com/limistah/apt-repo), [apk-repo](https://github.com/limistah/apk-repo) | **Not maintained**: apt-repo is still at 3.0.1 |
