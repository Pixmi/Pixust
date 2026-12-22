# Write the notes of a GitHub release to -Out.
#
# The notes are the version's section of CHANGELOG.md ("## [1.2.0] - ..." up
# to the next "## "). The first release, when no other v* tag exists, may
# have none: it gets .github/first-release.md instead. Any later release
# without a section fails, so that none goes out undescribed.
#
# Usage: pwsh scripts\release-notes.ps1 -Version 1.2.0 -Out notes.md
param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Out
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot

$section = @()
$inside = $false
foreach ($line in Get-Content (Join-Path $root 'CHANGELOG.md') -Encoding utf8) {
    if ($line -match '^## ') {
        if ($inside) { break }
        $inside = $line -match "^## \[$([regex]::Escape($Version))\]"
        continue
    }
    if ($inside) { $section += $line }
}
$notes = ($section -join "`n").Trim()

if (-not $notes) {
    $earlier = @(git -C $root tag --list 'v*' | Where-Object { $_ -ne "v$Version" })
    if ($LASTEXITCODE -ne 0) { throw 'git tag failed' }
    if ($earlier.Count -gt 0) {
        throw "CHANGELOG.md has no section for $Version. Describe the changes in '## [$Version] - <date>' before releasing."
    }
    $notes = (Get-Content (Join-Path $root '.github\first-release.md') -Raw -Encoding utf8).Trim()
}

$footer = @"

---

**Downloads**

- ``Pixust-$Version-setup-x64.exe``: installs for the current user, no administrator rights needed.
- ``Pixust-$Version-portable-x64.zip``: unzip anywhere and run ``pixust-daemon.exe``.
- ``SHA256SUMS.txt``: checksums of the files above.

Windows 10 or 11 (x64). The files are not code-signed, so Windows SmartScreen may warn before the first run.
"@
Set-Content -Path $Out -Value ($notes + "`n" + $footer) -Encoding utf8NoBOM
