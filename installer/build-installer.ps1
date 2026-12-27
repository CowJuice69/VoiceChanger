<#
.SYNOPSIS
    Compila o VoiceChanger em release e gera o instalador com o Inno Setup 6.

.DESCRIPTION
    Requer o Inno Setup 6 (ISCC.exe). Se não estiver instalado:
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
    Write-Host "Compilando voicechanger.exe (release)..."
    Push-Location $root
    try {
        cargo build -p vc-app --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build falhou (exit $LASTEXITCODE)" }
    }
    finally {
        Pop-Location
    }
}

$exe = Join-Path $root "target\release\voicechanger.exe"
if (-not (Test-Path $exe)) {
    throw "Binário não encontrado: $exe (rode sem -SkipBuild primeiro)."
}

$isccCandidates = @()
$isccCmd = Get-Command iscc.exe -ErrorAction SilentlyContinue
if ($isccCmd) { $isccCandidates += $isccCmd.Source }
if (${env:ProgramFiles(x86)}) { $isccCandidates += (Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe") }
if ($env:ProgramFiles) { $isccCandidates += (Join-Path $env:ProgramFiles "Inno Setup 6\ISCC.exe") }
if ($env:LOCALAPPDATA) { $isccCandidates += (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe") }

$iscc = $isccCandidates | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $iscc) {
    Write-Host "ISCC.exe (Inno Setup 6) não encontrado." -ForegroundColor Yellow
    Write-Host "Instale com:  winget install --id JRSoftware.InnoSetup -e"
    Write-Host "Depois rode este script novamente."
    exit 1
}

$script = Join-Path $PSScriptRoot "VoiceChanger.iss"
Write-Host "Gerando instalador com $iscc ..."
& $iscc $script
if ($LASTEXITCODE -ne 0) { throw "ISCC falhou (exit $LASTEXITCODE)" }

Write-Host "Pronto! Instalador em $(Join-Path $root 'dist')" -ForegroundColor Green
