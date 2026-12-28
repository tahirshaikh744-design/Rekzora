<#
.SYNOPSIS
  Rekzora Tauri v2 release build script (Windows - Setup + Portable).
  Generates clean release deliverables in dist\:
    - dist\Rekzora-Setup-<version>.exe     (NSIS per-user installer)
    - dist\Rekzora-Portable-<version>.exe  (standalone single-file executable)
    - dist\SHA256SUMS.txt                  (SHA-256 checksums for all artifacts)

.PARAMETER Target
  Which artifact(s) to build: "all" (default), "setup", or "portable".

.PARAMETER SkipTests
  Skip `cargo test` before building.

.PARAMETER Clean
  Run `cargo clean` and wipe `dist\` before building (fresh clean build).

.PARAMETER CleanTarget
  Run `cargo clean` on `src-tauri\target` AFTER copying release artifacts to `dist\`,
  leaving the repository clean for GitHub release / source archiving.

.PARAMETER StopRunning
  Stop any running `rekzora.exe` instance before linking so Windows does not lock the binary.
#>
param(
  [ValidateSet("all", "setup", "portable")]
  [string]$Target = "all",
  [switch]$SkipTests,
  [switch]$Clean,
  [switch]$CleanTarget,
  [switch]$StopRunning
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    Write-Host "================ Rekzora Tauri v2 Build (NEURON TS LABS) ================" -ForegroundColor Cyan

    $verMatch = Select-String -Path "src-tauri\Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"'
    if (-not $verMatch) { throw "Could not determine version from src-tauri\Cargo.toml" }
    $ver = $verMatch.Matches[0].Groups[1].Value
    Write-Host "Target version: v$ver | Build target: $Target"

    $running = Get-Process -Name "rekzora" -ErrorAction SilentlyContinue
    if ($running) {
        if ($StopRunning) {
            Write-Host "Stopping running rekzora.exe process..." -ForegroundColor Yellow
            $running | Stop-Process -Force
            Start-Sleep -Milliseconds 500
        } else {
            throw "rekzora.exe is currently running (PID: $($running.Id -join ', ')). Close it or re-run with -StopRunning."
        }
    }

    if ($Clean) {
        Write-Host "[Clean] Removing dist\ and running cargo clean..."
        if (Test-Path "$root\dist") { Remove-Item -Recurse -Force "$root\dist" }
        cargo clean --manifest-path src-tauri\Cargo.toml
        if ($LASTEXITCODE -ne 0) { throw "cargo clean failed" }
    }

    if (-not $SkipTests) {
        Write-Host "[1/4] Running Rust unit & security tests..."
        cargo test --manifest-path src-tauri\Cargo.toml
        if ($LASTEXITCODE -ne 0) { throw "cargo test failed" }
    } else {
        Write-Host "[1/4] Skipping unit tests (-SkipTests)" -ForegroundColor Yellow
    }

    New-Item -ItemType Directory -Force -Path "$root\dist" | Out-Null
    $needSetup = ($Target -eq "all" -or $Target -eq "setup")
    $needPortable = ($Target -eq "all" -or $Target -eq "portable")

    if ($needSetup) {
        $hasTauriCli = $false
        $oldErr = $ErrorActionPreference
        $ErrorActionPreference = "SilentlyContinue"
        $null = cargo tauri --version 2>$null
        if ($LASTEXITCODE -eq 0) { $hasTauriCli = $true }
        $ErrorActionPreference = $oldErr

        if (-not $hasTauriCli) {
            Write-Host "[2/4] tauri-cli not found - installing tauri-cli v2..." -ForegroundColor Yellow
            cargo install tauri-cli --version "^2.0" --locked
            if ($LASTEXITCODE -ne 0) { throw "Failed to install tauri-cli v2" }
        }

        Write-Host "[2/4] Building Windows release binary & NSIS Setup installer..."
        Push-Location "$root\src-tauri"
        try {
            cargo tauri build --bundles nsis
            if ($LASTEXITCODE -ne 0) { throw "cargo tauri build --bundles nsis failed" }
        } finally {
            Pop-Location
        }
    } elseif ($needPortable) {
        Write-Host "[2/4] Building standalone release binary..."
        cargo build --release --manifest-path src-tauri\Cargo.toml
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }
    }

    Write-Host "[3/4] Collecting artifacts into dist\..."
    $produced = @()

    if ($needPortable) {
        $exeSrc = Join-Path $root "src-tauri\target\release\rekzora.exe"
        if (-not (Test-Path $exeSrc)) { throw "Expected portable binary missing at $exeSrc" }
        $portableDst = Join-Path $root "dist\Rekzora-Portable-$ver.exe"
        Copy-Item $exeSrc $portableDst -Force
        $produced += (Get-Item $portableDst)
    }

    if ($needSetup) {
        $nsisDir = Join-Path $root "src-tauri\target\release\bundle\nsis"
        $setupSrc = Get-ChildItem -Path $nsisDir -Filter "*setup*.exe" -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTime -Descending |
            Select-Object -First 1
        if (-not $setupSrc) { throw "Expected NSIS setup installer missing in $nsisDir" }
        $setupDst = Join-Path $root "dist\Rekzora-Setup-$ver.exe"
        Copy-Item $setupSrc.FullName $setupDst -Force
        $produced += (Get-Item $setupDst)
    }

    Write-Host "[4/4] Generating dist\SHA256SUMS.txt..."
    $sumLines = @()
    foreach ($item in ($produced | Sort-Object Name)) {
        $hash = (Get-FileHash -Path $item.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        $sumLines += "$hash  $($item.Name)"
        $mb = [math]::Round($item.Length / 1MB, 2)
        Write-Host ("  OK  {0} ({1} MB)  {2}" -f $item.Name, $mb, $hash) -ForegroundColor Green
    }
    $sumPath = Join-Path $root "dist\SHA256SUMS.txt"
    [System.IO.File]::WriteAllText($sumPath, ($sumLines -join "`r`n") + "`r`n", [System.Text.Encoding]::ASCII)

    if ($CleanTarget) {
        Write-Host "[CleanTarget] Cleaning intermediate Rust build cache (src-tauri\target)..."
        cargo clean --manifest-path src-tauri\Cargo.toml
        if ($LASTEXITCODE -ne 0) { throw "cargo clean failed" }
    }

    Write-Host "Build complete. Release files ready in dist\." -ForegroundColor Green
} finally {
    Pop-Location
}
