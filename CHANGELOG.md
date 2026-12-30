# Changelog

User-visible changes to Pixust, newest first, in the style of [Keep a Changelog](https://keepachangelog.com). Version numbers follow [Semantic Versioning](https://semver.org).

Add each change under **Unreleased** when it is made, grouped as Added, Changed, Fixed or Removed. To release:

1. Rename **Unreleased** to the new version and date, for example `## [0.2.0] - 2027-01-15`, and start a new empty **Unreleased** above it.
2. Set the same version in `Cargo.toml` (`[workspace.package] version`), and merge both through a pull request: `main` takes no direct pushes.
3. Tag the merged commit on `main` with that version: `git tag v0.2.0 && git push origin v0.2.0`.

The release workflow then tests and builds Pixust and drafts a GitHub release with the installer, the portable zip and this version's section as its notes. Every release after the first needs a section here, or the workflow stops.

4. Sign the draft with the offline key: `pwsh scripts\sign-release.ps1 -Tag v0.2.0 -Key <key file>`. It checks the draft's files against `SHA256SUMS.txt`, signs that list and attaches `SHA256SUMS.txt.sig`. An installed Pixust refuses an update without it.
5. Review the draft and publish it.

The key is made once with `cargo run -p pixust-sign -- keygen <key file>`, kept outside the repository with an offline copy; its public half is `PUBLIC_KEY` in `crates/pixust-win/src/update.rs`.

## [Unreleased]

## [0.1.1] - 2026-12-30

### Fixed

- Screenshots of a monitor in HDR mode now use that monitor's own colours. Where Windows first hands over an empty picture, Pixust fell back to the ordinary capture, which can lose colour, without saying so.
