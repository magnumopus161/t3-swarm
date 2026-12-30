param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "t3-swarm\bin"),
    [string]$Repo = "magnumopus161/t3-swarm",
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"

$TargetExe = Join-Path $InstallDir "t3-swarm.exe"
$SourceRoot = Split-Path -Parent $PSScriptRoot
$CargoToml = Join-Path $SourceRoot "Cargo.toml"
$UiDir = Join-Path $SourceRoot "ui"
$ReleaseExe = Join-Path $SourceRoot "target\release\t3-swarm.exe"
$DownloadedExe = $null

if (-not (Test-Path $InstallDir)) {
    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
}

if ((Test-Path -LiteralPath $CargoToml) -and (-not $SkipBuild)) {
    Write-Host "Building UI assets..." -ForegroundColor Cyan
    $PrevNodeOptions = $env:NODE_OPTIONS
    Push-Location -LiteralPath $UiDir
    try {
        $env:NODE_OPTIONS = "--max-old-space-size=1024"
        pnpm install --frozen-lockfile
        if ($LASTEXITCODE -ne 0) { throw "pnpm install failed" }
        pnpm run build
        if ($LASTEXITCODE -ne 0) { throw "UI build failed" }
    } finally {
        if ($null -eq $PrevNodeOptions) {
            Remove-Item Env:NODE_OPTIONS -ErrorAction SilentlyContinue
        } else {
            $env:NODE_OPTIONS = $PrevNodeOptions
        }
        Pop-Location
    }

    Write-Host "Building t3-swarm release binary..." -ForegroundColor Cyan
    Push-Location -LiteralPath $SourceRoot
    try {
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }
    } finally {
        Pop-Location
    }
    $SourceExe = $ReleaseExe
} elseif (Test-Path -LiteralPath $ReleaseExe) {
    $SourceExe = $ReleaseExe
} else {
    Write-Host "Downloading latest Windows release from $Repo..." -ForegroundColor Cyan
    $ApiUrl = "https://api.github.com/repos/$Repo/releases/latest"
    $Release = Invoke-RestMethod -Uri $ApiUrl -Headers @{ "User-Agent" = "t3-swarm-installer" }
    $Asset = $Release.assets | Where-Object { $_.name -like "*windows*.zip" } | Select-Object -First 1
    if (-not $Asset) {
        throw "No Windows release asset found at $ApiUrl. Clone the repo and run this script from source."
    }
    $TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("t3-swarm-install-" + [Guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Path $TmpDir -Force | Out-Null
    try {
        $ZipPath = Join-Path $TmpDir $Asset.name
        Invoke-WebRequest -Uri $Asset.browser_download_url -OutFile $ZipPath
        Expand-Archive -LiteralPath $ZipPath -DestinationPath $TmpDir -Force
        $Found = Get-ChildItem -LiteralPath $TmpDir -Recurse -Filter "t3-swarm.exe" | Select-Object -First 1
        if (-not $Found) { throw "t3-swarm.exe not found inside release archive" }
        $DownloadedExe = Join-Path $env:TEMP ("t3-swarm-dl-" + [Guid]::NewGuid().ToString("N") + ".exe")
        Copy-Item -LiteralPath $Found.FullName -Destination $DownloadedExe -Force
        $SourceExe = $DownloadedExe
    } finally {
        Remove-Item -LiteralPath $TmpDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

# Stage the full binary on the destination volume before touching the live one.
$StagedExe = Join-Path $InstallDir ("t3-swarm.stage-" + [Guid]::NewGuid().ToString("N") + ".exe")
$Backup = $null
try {
    Copy-Item -LiteralPath $SourceExe -Destination $StagedExe
    if ((Get-Item -LiteralPath $StagedExe).Length -eq 0) { throw "Replacement binary is empty." }

    if (Test-Path -LiteralPath $TargetExe) {
        $OldPid = $null
        $DaemonJson = Join-Path $env:LOCALAPPDATA "t3-swarm\daemon.json"
        if (Test-Path -LiteralPath $DaemonJson) {
            try {
                $OldPid = (Get-Content -LiteralPath $DaemonJson -Raw | ConvertFrom-Json).pid
            } catch {
                $OldPid = $null
            }
        }
        & $TargetExe stop | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "Could not stop the existing daemon (exit $LASTEXITCODE)." }
        if ($OldPid) {
            for ($i = 0; $i -lt 25; $i++) {
                if (-not (Get-Process -Id $OldPid -ErrorAction SilentlyContinue)) { break }
                Start-Sleep -Milliseconds 200
            }
        }
        $Backup = "$TargetExe.old-" + (Get-Date -Format "yyyyMMddHHmmssfff") + "-" + [Guid]::NewGuid().ToString("N")
        $Renamed = $false
        for ($i = 0; $i -lt 10; $i++) {
            try {
                Rename-Item -LiteralPath $TargetExe -NewName (Split-Path -Leaf $Backup)
                $Renamed = $true
                break
            } catch {
                if ($i -eq 9) { throw }
                Start-Sleep -Milliseconds 200
            }
        }
        if (-not $Renamed) { throw "Failed to move existing binary aside." }
    }

    try {
        Rename-Item -LiteralPath $StagedExe -NewName (Split-Path -Leaf $TargetExe)
        $VerOut = & $TargetExe --version 2>&1
        if ($LASTEXITCODE -ne 0) {
            throw "Installed binary smoke check failed (exit $LASTEXITCODE): $VerOut"
        }
    } catch {
        $InstallErr = $_
        if (Test-Path -LiteralPath $TargetExe) {
            Remove-Item -LiteralPath $TargetExe -Force -ErrorAction SilentlyContinue
        }
        if ($Backup -and (Test-Path -LiteralPath $Backup)) {
            try {
                Rename-Item -LiteralPath $Backup -NewName (Split-Path -Leaf $TargetExe)
            } catch {
                throw "Could not install the replacement or restore the old binary. Backup: $Backup. Install error: $InstallErr. Restore error: $_"
            }
        }
        throw $InstallErr
    }
} finally {
    if (Test-Path -LiteralPath $StagedExe) {
        Remove-Item -LiteralPath $StagedExe -ErrorAction SilentlyContinue
    }
    if ($DownloadedExe -and (Test-Path -LiteralPath $DownloadedExe)) {
        Remove-Item -LiteralPath $DownloadedExe -ErrorAction SilentlyContinue
    }
}

if ($Backup) { Write-Host "Backed up previous binary to $Backup" }
Write-Host "Installed: $TargetExe" -ForegroundColor Green

# Sync SKILL.md using the embedded command (fallback to copying file from repo)
$SkillFallback = Join-Path $SourceRoot "skill\SKILL.md"
$InstalledViaCli = $false
try {
    & $TargetExe install-skill --force | Out-Host
    if ($LASTEXITCODE -eq 0) { $InstalledViaCli = $true }
} catch {
    $InstalledViaCli = $false
}

if (-not $InstalledViaCli) {
    if (-not (Test-Path -LiteralPath $SkillFallback)) {
        Write-Error "Failed to install SKILL.md via CLI and fallback file was not found at $SkillFallback."
        exit 1
    }
    try {
        foreach ($Sub in @(".claude\skills\t3-swarm", ".codex\skills\t3-swarm", ".agents\skills\t3-swarm")) {
            $Dir = Join-Path $env:USERPROFILE $Sub
            New-Item -ItemType Directory -Path $Dir -Force | Out-Null
            Copy-Item -LiteralPath $SkillFallback -Destination (Join-Path $Dir "SKILL.md") -Force
            Write-Host "Installed skill: $(Join-Path $Dir 'SKILL.md')"
        }
    } catch {
        Write-Error "Failed to install SKILL.md via CLI and fallback copy failed: $_"
        exit 1
    }
}

Write-Host ""
Write-Host "Register t3-swarm in T3 Code using t3_mcp_server_update:" -ForegroundColor Yellow
Write-Host (@{
    name = "t3-swarm"
    enabled = $true
    command = $TargetExe
    args = @("mcp")
} | ConvertTo-Json -Depth 3)
