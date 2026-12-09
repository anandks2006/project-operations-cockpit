$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $repoRoot 'target\release\poc.exe'
$url = 'http://127.0.0.1:8787'
$healthUrl = "$url/api/health"

if (-not (Test-Path -LiteralPath $exe)) {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw 'Rust/Cargo is required for the first launch. Install Rust, then double-click start.bat again.'
    }

    Write-Host 'Building Project Operations Cockpit for the first launch...'
    Push-Location $repoRoot
    try {
        & cargo build --release --package poc-app
        if ($LASTEXITCODE -ne 0) {
            throw "The release build failed with exit code $LASTEXITCODE."
        }
    }
    finally {
        Pop-Location
    }
}

function Test-CockpitServer {
    try {
        $response = Invoke-WebRequest -UseBasicParsing -Uri $healthUrl -TimeoutSec 2
        return $response.StatusCode -ge 200 -and $response.StatusCode -lt 300
    }
    catch {
        return $false
    }
}

if (-not (Test-CockpitServer)) {
    Start-Process -FilePath $exe `
        -ArgumentList @('serve', '--host', '127.0.0.1', '--port', '8787') `
        -WorkingDirectory $repoRoot `
        -WindowStyle Minimized | Out-Null

    $ready = $false
    for ($attempt = 0; $attempt -lt 60; $attempt++) {
        Start-Sleep -Milliseconds 500
        if (Test-CockpitServer) {
            $ready = $true
            break
        }
    }

    if (-not $ready) {
        throw 'The local server did not become ready within 30 seconds. Check whether port 8787 is available.'
    }
}

Start-Process $url
Write-Host "Project Operations Cockpit is open at $url"
