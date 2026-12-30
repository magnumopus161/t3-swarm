param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "t3-swarm\bin"),
    [string]$Repo = "magnumopus161/t3-swarm",
    [switch]$SkipBuild,
    [switch]$AllowUnverified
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
        if (-not $Asset.browser_download_url -or -not $Asset.browser_download_url.StartsWith("https://")) {
            throw "Refusing to download release asset from non-HTTPS URL: $($Asset.browser_download_url)"
        }
        $ZipPath = Join-Path $TmpDir $Asset.name
        Invoke-WebRequest -Uri $Asset.browser_download_url -OutFile $ZipPath

        # Verify SHA-256 digest from GitHub release metadata or companion checksum asset.
        $ActualHash = (Get-FileHash -LiteralPath $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
        $ExpectedHash = $null
        if ($Asset.digest -and $Asset.digest -match '^sha256:([0-9a-fA-F]{64})$') {
            $ExpectedHash = $Matches[1].ToLowerInvariant()
        } else {
            $ChecksumAsset = $Release.assets | Where-Object {
                $_.name -eq "$($Asset.name).sha256" -or $_.name -eq "SHA256SUMS" -or $_.name -eq "checksums.txt"
            } | Select-Object -First 1
            if ($ChecksumAsset -and $ChecksumAsset.browser_download_url.StartsWith("https://")) {
                $RawSum = (Invoke-WebRequest -Uri $ChecksumAsset.browser_download_url -UseBasicParsing).Content
                $SumText = if ($RawSum -is [byte[]]) { [System.Text.Encoding]::UTF8.GetString($RawSum) } else { [string]$RawSum }
                foreach ($Line in ($SumText -split "`r?`n")) {
                    if ($Line -match '([0-9a-fA-F]{64})\s+\*?(.+)$') {
                        $CandHash = $Matches[1].ToLowerInvariant()
                        $CandName = $Matches[2].Trim()
                        if ($CandName -eq $Asset.name -or $ChecksumAsset.name -eq "$($Asset.name).sha256") {
                            $ExpectedHash = $CandHash
                            break
                        }
                    }
                }
            }
        }
        if ($ExpectedHash) {
            if ($ActualHash -ne $ExpectedHash) {
                throw "Release archive SHA-256 mismatch! Expected $ExpectedHash, got $ActualHash"
            }
            Write-Host "Verified SHA-256: $ActualHash" -ForegroundColor Green
        } elseif (-not $AllowUnverified) {
            throw "Release does not provide a SHA-256 digest or checksum file. Re-run with -AllowUnverified to bypass."
        } else {
            Write-Warning "Skipping SHA-256 verification because -AllowUnverified was supplied (SHA256=$ActualHash)."
        }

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
        $SwarmHome = if ($env:T3_SWARM_HOME -and $env:T3_SWARM_HOME.Trim()) { $env:T3_SWARM_HOME.Trim() } else { Join-Path $env:LOCALAPPDATA "t3-swarm" }
        $DaemonJson = Join-Path $SwarmHome "daemon.json"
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
            $Stopped = $false
            for ($i = 0; $i -lt 25; $i++) {
                if (-not (Get-Process -Id $OldPid -ErrorAction SilentlyContinue)) {
                    $Stopped = $true
                    break
                }
                Start-Sleep -Milliseconds 200
            }
            if (-not $Stopped) {
                throw "Existing daemon PID $OldPid did not exit within 5s."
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
        $PrevEap = $ErrorActionPreference
        $ErrorActionPreference = "Continue"
        try {
            $VerOut = & $TargetExe --version 2>&1
            $VerExit = $LASTEXITCODE
        } finally {
            $ErrorActionPreference = $PrevEap
        }
        if ($VerExit -ne 0) {
            throw "Installed binary smoke check failed (exit $VerExit): $VerOut"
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

if ($Backup) {
    Remove-Item -LiteralPath $Backup -Force -ErrorAction SilentlyContinue
}
Get-ChildItem -LiteralPath $InstallDir -Filter "t3-swarm.exe.old-*" -File -ErrorAction SilentlyContinue | ForEach-Object {
    Remove-Item -LiteralPath $_.FullName -Force -ErrorAction SilentlyContinue
}
Write-Host "Installed: $TargetExe" -ForegroundColor Green

# Ensure InstallDir is on the user's persistent PATH without flattening REG_EXPAND_SZ entries.
$NormInstallDir = $InstallDir.Trim().TrimEnd('\')
$EnvKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Environment", $true)
if (-not $EnvKey) {
    throw "Could not open HKCU\Environment registry key."
}
try {
    $RawUserPath = $EnvKey.GetValue("Path", "", [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    $ValueKind = if ($EnvKey.GetValueNames() -contains "Path") {
        $EnvKey.GetValueKind("Path")
    } else {
        [Microsoft.Win32.RegistryValueKind]::ExpandString
    }
    $PathEntries = @()
    if ($RawUserPath) {
        $PathEntries = $RawUserPath -split ';' | Where-Object { $_ -and $_.Trim() -ne '' }
    }
    $AlreadyOnPath = $PathEntries | Where-Object {
        [Environment]::ExpandEnvironmentVariables($_.Trim()).TrimEnd('\') -ieq $NormInstallDir
    }
    if (-not $AlreadyOnPath) {
        $NewUserPath = (@($PathEntries) + $NormInstallDir) -join ';'
        $EnvKey.SetValue("Path", $NewUserPath, $ValueKind)
        Write-Host "Added to User PATH: $NormInstallDir (open a new terminal to pick it up)" -ForegroundColor Green
    } else {
        Write-Host "Already in User PATH: $NormInstallDir" -ForegroundColor DarkGray
    }
} finally {
    $EnvKey.Close()
}
$SessionEntries = if ($env:Path) { $env:Path -split ';' | Where-Object { $_ -and $_.Trim() -ne '' } } else { @() }
if (-not ($SessionEntries | Where-Object { $_.Trim().TrimEnd('\') -ieq $NormInstallDir })) {
    $env:Path = (@($SessionEntries) + $NormInstallDir) -join ';'
}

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
