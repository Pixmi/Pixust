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

Pixust is in winget as `Pixmi.Pixust` (manifests under
`manifests/p/Pixmi/Pixust/<version>/` in `microsoft/winget-pkgs`; the
maintainer's fork is `Pixmi/winget-pkgs`). After publishing, open a PR there
for the new version:

- Check first that no open PR for `Pixmi.Pixust` exists, and that the last
  version's PR was merged (`gh search prs --repo microsoft/winget-pkgs Pixmi.Pixust`).
  If an earlier one is still open, ask before adding another.
- Copy the latest version's four manifests from `microsoft/winget-pkgs`
  `master`, then change `PackageVersion`, `ReleaseDate`, `InstallerUrl`,
  `ReleaseNotesUrl` and `InstallerSha256` (upper case, from the published
  `SHA256SUMS.txt`, which step 7 verified). Keep `ManifestVersion` at the
  schema the PR template names, and bump it if that has moved.
- `winget validate --manifest <folder>` must pass.
- Sync the fork (`gh repo sync Pixmi/winget-pkgs --branch master`), make a
  branch `Pixmi.Pixust-$ARGUMENTS` from upstream `master`, and commit the
  four files with the Git data API (no clone: the repository is huge).
- `gh pr create --repo microsoft/winget-pkgs --head Pixmi:Pixmi.Pixust-$ARGUMENTS`
  titled `Update: Pixmi.Pixust to $ARGUMENTS`, with the repository's PR
  template filled in truthfully (leave `winget install --manifest` unchecked
  unless it was really run).
- Report the PR link. Microsoft reviews it within days; tell the maintainer
  to forward any review comments.

The READMEs give `winget install Pixmi.Pixust` only once the first PR
(microsoft/winget-pkgs#513831) was merged. If they lack it, check whether
`manifests/p/Pixmi/Pixust` exists on upstream `master`; if so, open
a PR from the local branch `readme-winget` (or add the line by hand in all
three languages) before step 2.
