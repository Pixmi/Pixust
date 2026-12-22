---
name: release
description: Release a new Pixust version - changelog, version bump, tag, wait for CI, have the maintainer sign the draft, verify the signature, publish. Run only when the maintainer asks for a release.
argument-hint: <version, e.g. 0.2.0>
disable-model-invocation: true
---

# Release Pixust $ARGUMENTS

Do every step in order and stop at the first failure: never publish a
release that skipped a step. Report progress in short lines while CI runs.

## The signing key never passes through you

The maintainer signs each release with an offline Ed25519 key; its public
half is `PUBLIC_KEY` in `crates/pixust-win/src/update.rs`. Never read, copy,
print or move the key file, never run `pixust-sign keygen` or `sign`, and
never put a key or its path into the repository, a secret or a workflow.
Signing is the maintainer's own step (6 below). If the signature cannot be
verified, do not publish.

## 1. Check

- `$ARGUMENTS` is `major.minor.patch` and newer than the latest `v*` tag
  (`git tag --list 'v*' --sort=-v:refname | head -1`). If no version was
  given, propose the next one from the changelog (Added: minor, else patch)
  and ask.
- On `main`, working tree clean, `git fetch` shows main level with
  `origin/main`. `gh auth status` works.
- `CHANGELOG.md` has entries under `## [Unreleased]`. If it is empty, stop
  and ask what changed: every release after the first needs a section, and
  the workflow fails without one.

## 2. Prepare the commit

`main` takes changes only through pull requests, so work on a branch:
`git switch -c release-v$ARGUMENTS`.

- In `CHANGELOG.md`, rename `## [Unreleased]` to `## [$ARGUMENTS] - <today, YYYY-MM-DD>`
  and add a new empty `## [Unreleased]` above it.
- Set `version = "$ARGUMENTS"` under `[workspace.package]` in `Cargo.toml`,
  then `cargo update --workspace` so `Cargo.lock` follows.
- `cargo test --workspace --release` and
  `pwsh scripts/release-notes.ps1 -Version $ARGUMENTS -Out <scratch>/notes.md`
  (the workflow runs both; failing here is quicker). Run independent checks
  in parallel.
- Show the maintainer the version's changelog section, then commit
  `Release v$ARGUMENTS`.

## 3. Merge and tag

```
git push -u origin release-v$ARGUMENTS
gh pr create --base main --title "Release v$ARGUMENTS" --body "<the changelog section>"
```

Give the maintainer the PR link and ask whether to merge it. Once they agree
(or have merged it themselves):

```
gh pr merge release-v$ARGUMENTS --squash --delete-branch --author-email "$(git config user.email)"
git switch main && git pull --ff-only
git tag v$ARGUMENTS
git push origin v$ARGUMENTS
```

Tag only the merged commit on `main`, never the branch's own. Never turn off
or bypass the branch protection to get a release out.

## 4. Wait for CI

Find the run (`gh run list --workflow release.yml --limit 1`) and wait with
`gh run watch <id> --exit-status` in the background; do not poll. On failure,
show the failing step's log (`gh run view <id> --log-failed`), and ask before
deleting the tag or the draft or pushing a fix.

## 5. Review the draft

`gh release view v$ARGUMENTS --json isDraft,assets,body`: it must be a draft
holding `Pixust-$ARGUMENTS-setup-x64.exe`, `Pixust-$ARGUMENTS-portable-x64.zip`
and `SHA256SUMS.txt`, with this version's changelog section as its notes.

## 6. The maintainer signs

Ask the maintainer to run, in this session, with the path to their key
(ask for it if you do not know it; it is not kept in the repository):

```
! pwsh scripts/sign-release.ps1 -Tag v$ARGUMENTS -Key "<path to their key file>"
```

It checks the draft's files against `SHA256SUMS.txt`, signs that list,
checks the signature and uploads `SHA256SUMS.txt.sig`. Wait for them.

## 7. Verify, then publish

In a new, empty scratch folder:

```
gh release download v$ARGUMENTS --dir <folder> -p 'SHA256SUMS.txt*'
cargo run -q --release -p pixust-sign -- verify <folder>/SHA256SUMS.txt
```

Only if it prints `OK`:

```
gh release edit v$ARGUMENTS --draft=false
```

Then check that `https://api.github.com/repos/Pixmi/Pixust/releases/latest`
answers `"tag_name": "v$ARGUMENTS"` (installed copies update from it), and
report the release URL.

## 8. Update winget

The package is `Pixmi.Pixust` in `microsoft/winget-pkgs`, under
`manifests/p/Pixmi/Pixust/<version>/`. Look up where it stands first:

```
gh pr list --repo microsoft/winget-pkgs --author Pixmi --state open --search Pixmi.Pixust
gh api repos/microsoft/winget-pkgs/contents/manifests/p/Pixmi/Pixust --jq '.[].name'
```

- **A PR is still open:** move that PR to the new version instead of opening
  a second one, which would lose its place in the review queue. Start from
  the manifests on its branch, and update its title and description too.
- **None is open:** start from the newest version's manifests upstream, on a
  new branch of the maintainer's fork made from upstream's default branch.

Then:

- Set the version, release date, installer URL, release notes URL and
  `InstallerSha256` (from the `SHA256SUMS.txt` verified in step 7). Check
  that the other fields still match what `crates/pixust-setup` and
  `crates/pixust-win/src/install.rs` do.
- Use the manifest schema that the repository's PR template asks for.
  `winget validate --manifest <folder>` must pass.
- Commit through the GitHub API; the repository is too large to clone.
- Follow the PR template for the title and checklist, and tick only what was
  really done.
- Report the PR link and the state of its checks.
