# Releasing heimdal

```
pull requests → dev → master → PR "Release vX.Y.Z" → release → published
```

- `dev`: where work lands.
- `master`: tested and ready to be released.
- `release`: what is published. It only accepts pull requests from `master`, and **merging one is the release**.

Nobody pushes tags. The release workflow creates the tag, and a tag pushed by hand starts nothing. [Branch rules](BRANCH_PROTECTION.md) has the settings behind this.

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
- In `CHANGELOG.md`, rename `[Unreleased]` to `[X.Y.Z] - YYYY-MM-DD` and add an empty `[Unreleased]` above it. This section becomes the release notes, so start with what users must know before upgrading.

### 3. Merge `dev` into `master`

Open a PR from `dev` to `master`. Wait for CI, then use a **merge commit**. Squashing makes the two branches drift apart. This publishes nothing yet.

CI can show a macOS job as failed when it was only cancelled after waiting for a runner. Re-run it.

If packaging changed, run the "Build Packages" workflow by hand with the last released version; it builds the `.deb`, `.rpm` and `.apk` without publishing.

### 4. Release

Open a PR from `master` to `release` titled "Release vX.Y.Z". The check named "Check the release" shows the version and its release notes. It fails if the PR isn't from `master`, the version is already out, or `CHANGELOG.md` has no section for it.

Merging the PR publishes the version. **This can't be undone:** a version on crates.io can be yanked but never replaced.

### 5. Check and announce

- The [Release workflow](https://github.com/limistah/heimdal/actions/workflows/release.yml) is green.
- `brew update && brew upgrade heimdal && heimdal --version`
- Publish the wiki changes for this version. The wiki has no pull requests and goes live on push, so they wait on a branch until now.
- Optionally, post in GitHub Discussions.

## What merging into `release` does

`.github/workflows/release.yml` runs these in order, and stops if one fails:

1. Checks the version and takes its notes from `CHANGELOG.md`
2. Lints and tests
3. Builds macOS (ARM, Intel) and static Linux (x86_64, ARM64) binaries
4. Creates the tag, and the GitHub release with the notes, the merged pull requests, the binaries and `checksums.txt`
5. Then, independently of each other:
   - publishes to crates.io
   - updates the formula in [homebrew-tap](https://github.com/limistah/homebrew-tap)
   - builds the `.deb`, `.rpm` and `.apk` and adds them to the release

Nothing is published before step 4.

## When something fails

- **Before the GitHub release exists:** re-run the failed jobs. If the code needs a fix, bring it through `dev` and `master` and open another PR into `release` with the same version.
- **After it exists:** re-run only the failed job. If the code needs a fix, release the next patch version.

## Hotfixes

Branch from `master`, fix and set the patch version, open a PR into `master`, release as above, then merge `master` back into `dev`.

## Where people get heimdal

| Channel | Updated by |
|---|---|
| GitHub releases and `install.sh` | The release workflow |
| Homebrew (macOS) | The release workflow |
| crates.io | The release workflow |
| `.deb`, `.rpm`, `.apk` on the GitHub release | The release workflow |
| [apt-repo](https://github.com/limistah/apt-repo), [apk-repo](https://github.com/limistah/apk-repo) | **Not maintained**: apt-repo is still at 3.0.1 |
