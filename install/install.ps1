<#
.SYNOPSIS
  One-line standalone installer for VOS (Windows x86_64).
.EXAMPLE
  irm https://raw.githubusercontent.com/GLK-Dev/VOS/main/install/install.ps1 | iex
#>
param(
    [string]$Repo = "GLK-Dev/VOS",
    [string]$Version = "latest",
    [string]$InstallDir = "$HOME\.vos\bin"
)

$ErrorActionPreference = "Stop"
$Target = "x86_64-pc-windows-msvc"

Write-Host "==> Installing VOS ($Version) for $Target..." -ForegroundColor Cyan
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

try {
    $apiUrl = if ($Version -eq "latest") {
        "https://api.github.com/repos/$Repo/releases/latest"
    } else {
        "https://api.github.com/repos/$Repo/releases/tags/$Version"
    }
    $release = Invoke-RestMethod -Uri $apiUrl -Headers @{ "User-Agent" = "vos-installer" }
    $tag = $release.tag_name
    $assetName = "vos-$tag-$Target.zip"
    $asset = $release.assets | Where-Object { $_.name -eq $assetName } | Select-Object -First 1
    if (-not $asset) {
        throw "Release asset $assetName not found on $tag."
    }

    $tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("vos-install-" + [guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null
    $zipPath = Join-Path $tmpDir $assetName
    Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $zipPath

    $sumsAsset = $release.assets | Where-Object { $_.name -eq "SHA256SUMS.txt" } | Select-Object -First 1
    if ($sumsAsset) {
        $sumsText = (Invoke-WebRequest -Uri $sumsAsset.browser_download_url -UseBasicParsing).Content
        foreach ($line in ($sumsText -split "`r?`n")) {
            if ($line -match "^([0-9a-fA-F]{64})\s+\*?$([regex]::Escape($assetName))$") {
                $expected = $Matches[1].ToLowerInvariant()
                $actual = (Get-FileHash -Algorithm SHA256 -Path $zipPath).Hash.ToLowerInvariant()
                if ($expected -ne $actual) {
                    throw "SHA-256 mismatch for $assetName (expected $expected, got $actual)."
                }
                Write-Host "    Verified SHA-256 checksum ($actual)" -ForegroundColor DarkGray
            }
        }
    }

    Expand-Archive -Path $zipPath -DestinationPath $tmpDir -Force
    $exe = Get-ChildItem -Path $tmpDir -Filter "vos.exe" -Recurse | Select-Object -First 1
    if (-not $exe) {
        throw "vos.exe not found inside archive."
    }
    Copy-Item -Path $exe.FullName -Destination (Join-Path $InstallDir "vos.exe") -Force
    Remove-Item -Recurse -Force $tmpDir -ErrorAction SilentlyContinue
}
catch {
    Write-Warning "Prebuilt release download unavailable ($($_.Exception.Message)). Falling back to cargo install..."
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw "Neither a prebuilt GitHub release nor `cargo` is available. Install Rust from https://rustup.rs first."
    }
    cargo install --git "https://github.com/$Repo.git" vos-cli --locked --force
    Write-Host "==> Installed vos via cargo." -ForegroundColor Green
    return
}

$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if ($userPath -notlike "*$InstallDir*") {
    [Environment]::SetEnvironmentVariable("Path", "$InstallDir;$userPath", "User")
    $env:Path = "$InstallDir;$env:Path"
    Write-Host "    Added $InstallDir to user PATH." -ForegroundColor Green
}

Write-Host "==> VOS installed to $(Join-Path $InstallDir 'vos.exe')" -ForegroundColor Green
& (Join-Path $InstallDir "vos.exe") --version