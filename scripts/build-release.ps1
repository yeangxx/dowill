param(
    [string]$RustToolchain = "stable",
    [switch]$SkipTests,
    [switch]$SkipDesktop
)

$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

function Invoke-Step {
    param(
        [string]$Name,
        [scriptblock]$Command
    )

    Write-Host "==> $Name"
    & $Command
}

Invoke-Step "Install desktop UI dependencies" {
    npm install --prefix apps/desktop-ui
}

Invoke-Step "Build desktop UI" {
    npm run build --prefix apps/desktop-ui
}

if (-not $SkipTests) {
    Invoke-Step "Run Rust tests" {
        cargo "+$RustToolchain" test --workspace
    }
}

Invoke-Step "Build CLI release binary" {
    cargo "+$RustToolchain" build -p opend-cli --release
}

if (-not $SkipDesktop) {
    Invoke-Step "Build desktop bundle" {
        Push-Location crates/opend-desktop
        try {
            $RunningOnWindows = if (Get-Variable -Name IsWindows -ErrorAction SilentlyContinue) {
                $IsWindows
            } else {
                $env:OS -eq "Windows_NT"
            }
            $TauriBin = if ($RunningOnWindows) {
                Join-Path $Root "apps/desktop-ui/node_modules/.bin/tauri.cmd"
            } else {
                Join-Path $Root "apps/desktop-ui/node_modules/.bin/tauri"
            }
            $TauriArgs = if ($RunningOnWindows) {
                @("build", "--bundles", "nsis", "--no-sign")
            } else {
                @("build")
            }
            & $TauriBin @TauriArgs
            if ($LASTEXITCODE -ne 0) {
                throw "tauri build failed with exit code $LASTEXITCODE"
            }
        } finally {
            Pop-Location
        }
    }
}

$Artifacts = @()
$CliExe = Join-Path $Root "target/release/opend.exe"
$CliBin = Join-Path $Root "target/release/opend"
if (Test-Path $CliExe) { $Artifacts += $CliExe }
if (Test-Path $CliBin) { $Artifacts += $CliBin }

$BundleRoot = Join-Path $Root "target/release/bundle"
if (Test-Path $BundleRoot) {
    $Artifacts += Get-ChildItem $BundleRoot -Recurse -File |
        Where-Object { $_.Extension -in ".exe", ".msi", ".dmg", ".appimage", ".deb", ".rpm" } |
        ForEach-Object { $_.FullName }
}

foreach ($Artifact in $Artifacts) {
    & (Join-Path $PSScriptRoot "sign-artifact.ps1") -ArtifactPath $Artifact
}

Write-Host "Release artifacts:"
$Artifacts | ForEach-Object { Write-Host "  $_" }
