<#
.SYNOPSIS
    Builds VoiceChanger in release mode and generates the installer with Inno Setup 6.

.DESCRIPTION
    Requires Inno Setup 6 (ISCC.exe). If it is not installed:
        winget install --id JRSoftware.InnoSetup -e

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1
    powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1 -SkipBuild
#>
param(
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot

if (-not $SkipBuild) {
    Write-Host "Building voicechanger.exe (release)..."
    Push-Location $root
    try {
        cargo build -p vc-app --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed (exit $LASTEXITCODE)" }
    }
    finally {
        Pop-Location
    }
}

$exe = Join-Path $root "target\release\voicechanger.exe"
if (-not (Test-Path $exe)) {
    throw "Binary not found: $exe (run without -SkipBuild first)."
}

$isccCandidates = @()
$isccCmd = Get-Command iscc.exe -ErrorAction SilentlyContinue
if ($isccCmd) { $isccCandidates += $isccCmd.Source }
if (${env:ProgramFiles(x86)}) { $isccCandidates += (Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe") }
if ($env:ProgramFiles) { $isccCandidates += (Join-Path $env:ProgramFiles "Inno Setup 6\ISCC.exe") }
if ($env:LOCALAPPDATA) { $isccCandidates += (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe") }

$iscc = $isccCandidates | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $iscc) {
    Write-Host "ISCC.exe (Inno Setup 6) not found." -ForegroundColor Yellow
    Write-Host "Install it with:  winget install --id JRSoftware.InnoSetup -e"
    Write-Host "Then run this script again."
    exit 1
}

$script = Join-Path $PSScriptRoot "VoiceChanger.iss"
Write-Host "Generating installer with $iscc ..."
& $iscc $script
if ($LASTEXITCODE -ne 0) { throw "ISCC failed (exit $LASTEXITCODE)" }

Write-Host "Done! Installer in $(Join-Path $root 'dist')" -ForegroundColor Green
