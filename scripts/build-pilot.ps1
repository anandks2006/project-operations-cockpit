# Builds the pilot binaries and places the WebView2 helper next to the cockpit
# executable, which is where poc-app looks for it at runtime.
#
# Usage: powershell -ExecutionPolicy Bypass -File scripts/build-pilot.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$release = Join-Path $root 'target\release'
$dist = Join-Path $root 'dist\pilot'

Push-Location $root
try {
    cargo build --release --workspace --locked
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }

    New-Item -ItemType Directory -Force -Path $dist | Out-Null
    $suffix = if ([System.Environment]::OSVersion.Platform -eq [System.PlatformID]::Win32NT) { '.exe' } else { '' }
    foreach ($binary in @('poc', 'poc-browser', 'poc-broker')) {
        $source = Join-Path $release "$binary$suffix"
        if (-not (Test-Path $source)) { throw "missing build output: $source" }
        Copy-Item -LiteralPath $source -Destination (Join-Path $dist "$binary$suffix") -Force
    }
    foreach ($doc in @('BROWSER_PROFILES.md', 'BROKER_BACKUP_RECOVERY.md', 'GITHUB_APP_DEVICE_FLOW.md', 'RIVET_REVISION_2_PLAN.md')) {
        Copy-Item -LiteralPath (Join-Path $root "docs\$doc") -Destination (Join-Path $dist $doc) -Force
    }

    $helper = Join-Path $dist "poc-browser$suffix"
    Write-Host "Pilot binaries: $dist"
    Write-Host "WebView2 helper: $helper"
    Write-Host 'Keep poc-browser beside poc.exe; Rivet will not find it if it is moved.'
}
finally {
    Pop-Location
}
