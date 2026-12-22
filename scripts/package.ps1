# Build the release files:
#   dist\Pixust\            portable folder
#   dist\pixust-setup.exe   installer for the current user (not signed)
# Usage: pwsh scripts\package.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Push-Location $root
try {
    cargo build --release -p pixust -p pixust-daemon
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    # The installer carries the two programs that were just built.
    $env:PIXUST_PAYLOAD = Join-Path $root 'target\release'
    cargo build --release -p pixust-setup
    if ($LASTEXITCODE -ne 0) { throw "cargo build of the installer failed" }
    $dist = Join-Path $root 'dist'
    $out = Join-Path $dist 'Pixust'
    New-Item -ItemType Directory -Force $out | Out-Null
    Copy-Item target\release\pixust.exe, target\release\pixust-daemon.exe $out -Force
    Copy-Item target\release\pixust-setup.exe $dist -Force
    Get-ChildItem $dist -Recurse -File | ForEach-Object { "{0,-20} {1,8:N1} MB" -f $_.Name, ($_.Length / 1MB) }
    "Done: $dist  (portable: run Pixust\pixust-daemon.exe; it starts in the tray)"
} finally {
    $env:PIXUST_PAYLOAD = $null
    Pop-Location
}
