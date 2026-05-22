param(
    [string]$RustToolchain = "",
    [string[]]$Only = @(),
    [string]$OutputPath = "",
    [switch]$Json,
    [switch]$List,
    [switch]$FailFast
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Root = Split-Path -Parent $PSScriptRoot
$RunNonce = ([guid]::NewGuid().ToString("N")).Substring(0, 8)
$RunId = "release-gate-$((Get-Date).ToUniversalTime().ToString("yyyyMMddTHHmmssZ"))-$RunNonce"
$LogDir = Join-Path $Root (Join-Path "target\release-gate" $RunId)

function New-ReleaseGateCheck {
    param(
        [string]$Id,
        [string]$Name,
        [string]$Executable,
        [string[]]$Arguments
    )

    [ordered]@{
        id = $Id
        name = $Name
        executable = $Executable
        arguments = $Arguments
    }
}

function Cargo-Args {
    param([string[]]$Arguments)

    if ([string]::IsNullOrWhiteSpace($RustToolchain)) {
        return $Arguments
    }
    return @("+$RustToolchain") + $Arguments
}

function Powershell-ScriptArgs {
    param(
        [string]$ScriptPath,
        [string[]]$Arguments = @()
    )

    @(
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
        $ScriptPath
    ) + $Arguments
}

function Normalize-Ids {
    param([string[]]$Ids)

    @($Ids | ForEach-Object {
        $_ -split ","
    } | ForEach-Object {
        $_.Trim()
    } | Where-Object {
        -not [string]::IsNullOrWhiteSpace($_)
    })
}

$Checks = @(
    (New-ReleaseGateCheck `
        -Id "rust-fmt" `
        -Name "Rust formatting" `
        -Executable "cargo" `
        -Arguments (Cargo-Args @("fmt", "--all", "--check"))),
    (New-ReleaseGateCheck `
        -Id "rust-clippy" `
        -Name "Rust clippy workspace" `
        -Executable "cargo" `
        -Arguments (Cargo-Args @("clippy", "--workspace", "--all-targets", "--", "-D", "warnings"))),
    (New-ReleaseGateCheck `
        -Id "rust-test-workspace" `
        -Name "Rust workspace tests" `
        -Executable "cargo" `
        -Arguments (Cargo-Args @("test", "--workspace"))),
    (New-ReleaseGateCheck `
        -Id "desktop-check" `
        -Name "Desktop crate check" `
        -Executable "cargo" `
        -Arguments (Cargo-Args @("check", "-p", "opend-desktop"))),
    (New-ReleaseGateCheck `
        -Id "desktop-ui-test" `
        -Name "Desktop UI tests" `
        -Executable "npm" `
        -Arguments @("run", "test", "--prefix", "apps/desktop-ui")),
    (New-ReleaseGateCheck `
        -Id "desktop-ui-build" `
        -Name "Desktop UI build" `
        -Executable "npm" `
        -Arguments @("run", "build", "--prefix", "apps/desktop-ui")),
    (New-ReleaseGateCheck `
        -Id "cli-smoke" `
        -Name "CLI smoke" `
        -Executable "powershell" `
        -Arguments (Powershell-ScriptArgs (Join-Path $PSScriptRoot "smoke-cli.ps1"))),
    (New-ReleaseGateCheck `
        -Id "trace-replay" `
        -Name "Incident trace replay suite" `
        -Executable "powershell" `
        -Arguments (Powershell-ScriptArgs (Join-Path $PSScriptRoot "run-trace-replay.ps1"))),
    (New-ReleaseGateCheck `
        -Id "u1-eval-dataset" `
        -Name "U1 eval dataset contract" `
        -Executable "powershell" `
        -Arguments (Powershell-ScriptArgs (Join-Path $PSScriptRoot "run-u1-eval.ps1") @("-Pretty"))),
    (New-ReleaseGateCheck `
        -Id "u-search1-eval-dataset" `
        -Name "Search eval dataset contract" `
        -Executable "powershell" `
        -Arguments (Powershell-ScriptArgs (Join-Path $PSScriptRoot "run-u1-eval.ps1") @("-DatasetPath", "docs\u_search1-eval-dataset.json", "-Pretty"))),
    (New-ReleaseGateCheck `
        -Id "u-search1-eval-fixture" `
        -Name "Search eval fixture thresholds" `
        -Executable "powershell" `
        -Arguments (Powershell-ScriptArgs (Join-Path $PSScriptRoot "run-u1-eval.ps1") @("-DatasetPath", "docs\u_search1-eval-dataset.json", "-ResultsPath", "docs\u_search1-eval-results.sample.json", "-Pretty"))),
    (New-ReleaseGateCheck `
        -Id "u-search1-smoke" `
        -Name "Search smoke eval" `
        -Executable "powershell" `
        -Arguments (Powershell-ScriptArgs (Join-Path $PSScriptRoot "run-u-search1-smoke.ps1") @("-Pretty")))
)

$Only = @(Normalize-Ids $Only)
if ($Only.Count -gt 0) {
    $knownIds = @($Checks | ForEach-Object { $_.id })
    $missing = @($Only | Where-Object { $_ -notin $knownIds })
    if ($missing.Count -gt 0) {
        throw "Unknown release gate check id(s): $($missing -join ', ')"
    }
    $Checks = @($Checks | Where-Object { $_.id -in $Only })
}

if ($List) {
    $output = [ordered]@{
        schema_version = 1
        checks = @($Checks | ForEach-Object {
            [ordered]@{
                id = $_.id
                name = $_.name
                command = (@($_.executable) + @($_.arguments)) -join " "
            }
        })
    }
    $output | ConvertTo-Json -Depth 20
    exit 0
}

New-Item -ItemType Directory -Force -Path $LogDir | Out-Null

$results = @()
foreach ($check in $Checks) {
    $started = Get-Date
    $logPath = Join-Path $LogDir "$($check.id).log"
    $commandText = (@($check.executable) + @($check.arguments)) -join " "
    if (-not $Json) {
        Write-Host "==> [$($check.id)] $($check.name)"
    }

    $exitCode = 0
    Push-Location $Root
    $previousErrorActionPreference = $ErrorActionPreference
    try {
        $ErrorActionPreference = "Continue"
        & $check.executable @($check.arguments) *> $logPath
        $exitCode = if ($null -eq $LASTEXITCODE) { 0 } else { [int]$LASTEXITCODE }
    } catch {
        $exitCode = 1
        Add-Content -LiteralPath $logPath -Value $_.Exception.ToString()
    } finally {
        $ErrorActionPreference = $previousErrorActionPreference
        Pop-Location
    }

    $finished = Get-Date
    $elapsedMs = [int][math]::Round(($finished - $started).TotalMilliseconds)
    $status = if ($exitCode -eq 0) { "passed" } else { "failed" }
    $results += [ordered]@{
        id = $check.id
        name = $check.name
        status = $status
        exit_code = $exitCode
        elapsed_ms = $elapsedMs
        command = $commandText
        log_path = $logPath
    }

    if ($exitCode -ne 0 -and $FailFast) {
        break
    }
}

$failed = @($results | Where-Object { $_.status -ne "passed" })
$skipped = @()
if ($results.Count -lt $Checks.Count) {
    $completedIds = @($results | ForEach-Object { $_.id })
    $skipped = @($Checks | Where-Object { $_.id -notin $completedIds } | ForEach-Object {
        [ordered]@{
            id = $_.id
            name = $_.name
            status = "skipped"
            exit_code = $null
            elapsed_ms = 0
            command = (@($_.executable) + @($_.arguments)) -join " "
            log_path = $null
        }
    })
}

$allResults = @($results) + @($skipped)
$status = if ($failed.Count -eq 0 -and $skipped.Count -eq 0) { "passed" } else { "failed" }
$summary = [ordered]@{
    schema_version = 1
    run_id = $RunId
    generated_at = (Get-Date).ToUniversalTime().ToString("o")
    root = $Root
    status = $status
    check_count = $Checks.Count
    passed_count = @($allResults | Where-Object { $_.status -eq "passed" }).Count
    failed_count = $failed.Count
    skipped_count = $skipped.Count
    log_dir = $LogDir
    checks = $allResults
}

$SummaryPath = if ([string]::IsNullOrWhiteSpace($OutputPath)) {
    Join-Path $LogDir "summary.json"
} else {
    $OutputPath
}
$summary | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath $SummaryPath -Encoding UTF8

if ($Json) {
    $summary | ConvertTo-Json -Depth 20
} else {
    Write-Host "Release gate ${status}: $($summary.passed_count)/$($summary.check_count) passed"
    Write-Host "Summary: $SummaryPath"
    foreach ($result in $allResults) {
        Write-Host "  $($result.status) $($result.id) ($($result.elapsed_ms)ms)"
    }
}

if ($failed.Count -gt 0 -or $skipped.Count -gt 0) {
    exit 1
}
