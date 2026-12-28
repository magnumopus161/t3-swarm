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

if (-not (Test-Path $InstallDir)) {
    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
}

if ((Test-Path $CargoToml) -and (-not $SkipBuild)) {
    Write-Host "Building UI assets..." -ForegroundColor Cyan
    Push-Location $UiDir
    try {
        $env:NODE_OPTIONS = "--max-old-space-size=1024"
        pnpm install --frozen-lockfile
        if ($LASTEXITCODE -ne 0) { throw "pnpm install failed" }
        pnpm run build
        if ($LASTEXITCODE -ne 0) { throw "UI build failed" }
    } finally {
        Pop-Location
    }

    Write-Host "Building t3-swarm release binary..." -ForegroundColor Cyan
    Push-Location $SourceRoot
    try {
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }
    } finally {
        Pop-Location
    }
    $SourceExe = $ReleaseExe
} elseif (Test-Path $ReleaseExe) {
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
        Expand-Archive -Path $ZipPath -DestinationPath $TmpDir -Force
        $Found = Get-ChildItem -Path $TmpDir -Recurse -Filter "t3-swarm.exe" | Select-Object -First 1
        if (-not $Found) { throw "t3-swarm.exe not found inside release archive" }
        $SourceExe = $Found.FullName
        Copy-Item -Path $SourceExe -Destination (Join-Path $env:TEMP "t3-swarm-dl.exe") -Force
        $SourceExe = Join-Path $env:TEMP "t3-swarm-dl.exe"
    } finally {
        Remove-Item -Path $TmpDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

# Stop existing daemon gracefully if present
if (Test-Path $TargetExe) {
    try {
        & $TargetExe stop | Out-Null
    } catch {
        Write-Warning "Could not stop existing daemon cleanly: $_"
    }
    $Backup = "$TargetExe.old-" + (Get-Date -Format "yyyyMMddHHmmss")
    Rename-Item -Path $TargetExe -NewName (Split-Path -Leaf $Backup) -Force
    Write-Host "Backed up previous binary to $Backup"
}

Copy-Item -Path $SourceExe -Destination $TargetExe -Force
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

if (-not $InstalledViaCli -and (Test-Path $SkillFallback)) {
    foreach ($Sub in @(".claude\skills\t3-swarm", ".codex\skills\t3-swarm", ".agents\skills\t3-swarm")) {
        $Dir = Join-Path $env:USERPROFILE $Sub
        New-Item -ItemType Directory -Path $Dir -Force | Out-Null
        Copy-Item -Path $SkillFallback -Destination (Join-Path $Dir "SKILL.md") -Force
        Write-Host "Installed skill: $(Join-Path $Dir 'SKILL.md')"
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
