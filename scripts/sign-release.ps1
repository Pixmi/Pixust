# Sign a drafted release's SHA256SUMS.txt and attach the signature.
#
# Downloads every file of the draft, checks each against SHA256SUMS.txt,
# signs that list with the offline key and uploads SHA256SUMS.txt.sig. An
# installed Pixust refuses an update whose list is not signed.
#
# Usage: pwsh scripts\sign-release.ps1 -Tag v0.2.0 -Key <path to key file>
# Needs the GitHub CLI (gh), signed in. Publish the draft afterwards.
param(
    [Parameter(Mandatory)] [string] $Tag,
    [Parameter(Mandatory)] [string] $Key
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
if (-not (Test-Path $Key -PathType Leaf)) { throw "No key file at $Key" }
$keyFull = (Resolve-Path $Key).Path
if ($keyFull.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)) {
    throw "The key is inside the repository ($keyFull); keep it outside, where it cannot be committed"
}
$work = Join-Path ([IO.Path]::GetTempPath()) "pixust-sign-$Tag-$([guid]::NewGuid().ToString('n'))"
New-Item -ItemType Directory $work | Out-Null
Push-Location $root
try {
    gh release download $Tag --dir $work --pattern '*.exe' --pattern '*.zip' --pattern 'SHA256SUMS.txt'
    if ($LASTEXITCODE -ne 0) { throw "gh release download failed" }
    $sums = Join-Path $work 'SHA256SUMS.txt'
    $listed = @{}
    foreach ($line in Get-Content $sums) {
        if ($line -match '^([0-9a-f]{64}) +\*?(.+)$') { $listed[$Matches[2]] = $Matches[1] }
    }
    $files = Get-ChildItem $work -File | Where-Object Name -ne 'SHA256SUMS.txt'
    if ($files.Count -eq 0 -or $files.Count -ne $listed.Count) { throw "SHA256SUMS.txt lists $($listed.Count) files; the release has $($files.Count)" }
    foreach ($f in $files) {
        $hash = (Get-FileHash $f.FullName -Algorithm SHA256).Hash.ToLower()
        if ($listed[$f.Name] -ne $hash) { throw "$($f.Name) does not match SHA256SUMS.txt" }
        "ok  $($f.Name)"
    }
    cargo run --quiet --release -p pixust-sign -- sign $keyFull $sums
    if ($LASTEXITCODE -ne 0) { throw "signing failed" }
    cargo run --quiet --release -p pixust-sign -- verify $sums
    if ($LASTEXITCODE -ne 0) { throw "the signature does not match the key built into Pixust" }
    gh release upload $Tag "$sums.sig" --clobber
    if ($LASTEXITCODE -ne 0) { throw "gh release upload failed" }
    "Signed $Tag. Review the draft and publish it."
} finally {
    Pop-Location
    Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}
