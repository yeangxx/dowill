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
$RunId = "trace-replay-$((Get-Date).ToUniversalTime().ToString("yyyyMMddTHHmmssZ"))-$RunNonce"
$LogDir = Join-Path $Root (Join-Path "target\trace-replay" $RunId)

function New-TraceCase {
    param(
        [string]$Id,
        [string]$Name,
        [string]$Category,
        [string]$Executable,
        [string[]]$Arguments
    )

    [ordered]@{
        id = $Id
        name = $Name
        category = $Category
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

$Cases = @(
    (New-TraceCase `
        -Id "model-empty-delta" `
        -Name "Model parser drops empty function argument deltas" `
        -Category "event_storm" `
        -Executable "cargo" `
        -Arguments (Cargo-Args @("test", "-p", "opend-model", "responses_stream_skips_empty_function_argument_delta", "--", "--nocapture"))),
    (New-TraceCase `
        -Id "core-empty-delta-storm" `
        -Name "Core runtime drops incident-scale empty tool-call delta storm" `
        -Category "event_storm" `
        -Executable "cargo" `
        -Arguments (Cargo-Args @("test", "-p", "opend-core", "run_agent_drops_incident_scale_empty_tool_call_delta_storm", "--", "--nocapture"))),
    (New-TraceCase `
        -Id "session-noop-compaction" `
        -Name "Session compaction prunes incident-scale no-op event storm" `
        -Category "session_maintenance" `
        -Executable "cargo" `
        -Arguments (Cargo-Args @("test", "-p", "opend-session", "noop_engine_call_delta_compaction_handles_incident_scale_event_storm", "--", "--nocapture"))),
    (New-TraceCase `
        -Id "session-dry-run-no-repair" `
        -Name "Session compaction dry-run reports corrupt logs without writing" `
        -Category "session_maintenance" `
        -Executable "cargo" `
        -Arguments (Cargo-Args @("test", "-p", "opend-session", "noop_compaction_dry_run_reports_corrupt_jsonl_without_writing", "--", "--nocapture"))),
    (New-TraceCase `
        -Id "provider-failure-no-fake-plan" `
        -Name "Provider failure interrupts plan run without fake plan" `
        -Category "truthful_failure" `
        -Executable "cargo" `
        -Arguments (Cargo-Args @("test", "-p", "opend-core", "plan_run_mode_fails_without_plan_when_model_request_fails", "--", "--nocapture"))),
    (New-TraceCase `
        -Id "control-model-provider-failure" `
        -Name "Intent compiler provider failure interrupts run without plan" `
        -Category "truthful_failure" `
        -Executable "cargo" `
        -Arguments (Cargo-Args @("test", "-p", "opend-core", "intent_compiler_provider_failure_interrupts_run_without_plan", "--", "--nocapture"))),
    (New-TraceCase `
        -Id "command-output-bounds" `
        -Name "Command output stays bounded while draining stdout and stderr" `
        -Category "bounded_data_plane" `
        -Executable "cargo" `
        -Arguments (Cargo-Args @("test", "-p", "opend-tools", "run_command_bounds_large_stdout_and_stderr", "--", "--nocapture"))),
    (New-TraceCase `
        -Id "tool-definition-conformance" `
        -Name "Public tool definitions declare owner, schemas, side effects, and capability tags" `
        -Category "capability_conformance" `
        -Executable "cargo" `
        -Arguments (Cargo-Args @("test", "-p", "opend-tools", "project_tool_registry_public_definitions_have_conformance_metadata", "--", "--nocapture"))),
    (New-TraceCase `
        -Id "artifact-ref-preview-bounds" `
        -Name "ArtifactRef previews and diagnostics stay bounded in runtime events" `
        -Category "bounded_data_plane" `
        -Executable "cargo" `
        -Arguments (Cargo-Args @("test", "-p", "opend-core", "event_budget_bounds_artifact_ref_previews_and_diagnostics", "--", "--nocapture"))),
    (New-TraceCase `
        -Id "orchestration-patch-proposal" `
        -Name "Orchestration patch proposal applies through main runtime" `
        -Category "orchestration" `
        -Executable "cargo" `
        -Arguments (Cargo-Args @("test", "-p", "opend-core", "run_agent_orchestration_applies_patch_proposal_through_main_runtime", "--", "--nocapture"))),
    (New-TraceCase `
        -Id "frontend-noisy-projection" `
        -Name "Frontend projection remains stable for noisy runtime events" `
        -Category "frontend_projection" `
        -Executable "npm" `
        -Arguments @("run", "test", "--prefix", "apps/desktop-ui", "--", "runtimeProjection.test.ts", "store.test.ts"))
)

$Only = @(Normalize-Ids $Only)
if ($Only.Count -gt 0) {
    $knownIds = @($Cases | ForEach-Object { $_.id })
    $missing = @($Only | Where-Object { $_ -notin $knownIds })
    if ($missing.Count -gt 0) {
        throw "Unknown trace replay case id(s): $($missing -join ', ')"
    }
    $Cases = @($Cases | Where-Object { $_.id -in $Only })
}

if ($List) {
    $output = [ordered]@{
        schema_version = 1
        cases = @($Cases | ForEach-Object {
            [ordered]@{
                id = $_.id
                name = $_.name
                category = $_.category
                command = (@($_.executable) + @($_.arguments)) -join " "
            }
        })
    }
    $output | ConvertTo-Json -Depth 20
    exit 0
}

New-Item -ItemType Directory -Force -Path $LogDir | Out-Null

$results = @()
foreach ($case in $Cases) {
    $started = Get-Date
    $logPath = Join-Path $LogDir "$($case.id).log"
    $commandText = (@($case.executable) + @($case.arguments)) -join " "
    if (-not $Json) {
        Write-Host "==> [$($case.id)] $($case.name)"
    }

    $exitCode = 0
    Push-Location $Root
    $previousErrorActionPreference = $ErrorActionPreference
    try {
        $ErrorActionPreference = "Continue"
        & $case.executable @($case.arguments) *> $logPath
        $exitCode = if ($null -eq $LASTEXITCODE) { 0 } else { [int]$LASTEXITCODE }
    } catch {
        $exitCode = 1
        Add-Content -LiteralPath $logPath -Value $_.Exception.ToString()
    } finally {
        $ErrorActionPreference = $previousErrorActionPreference
        Pop-Location
    }

    $finished = Get-Date
    $status = if ($exitCode -eq 0) { "passed" } else { "failed" }
    $results += [ordered]@{
        id = $case.id
        name = $case.name
        category = $case.category
        status = $status
        exit_code = $exitCode
        elapsed_ms = [int][math]::Round(($finished - $started).TotalMilliseconds)
        command = $commandText
        log_path = $logPath
    }

    if ($exitCode -ne 0 -and $FailFast) {
        break
    }
}

$failed = @($results | Where-Object { $_.status -ne "passed" })
$skipped = @()
if ($results.Count -lt $Cases.Count) {
    $completedIds = @($results | ForEach-Object { $_.id })
    $skipped = @($Cases | Where-Object { $_.id -notin $completedIds } | ForEach-Object {
        [ordered]@{
            id = $_.id
            name = $_.name
            category = $_.category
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
    case_count = $Cases.Count
    passed_count = @($allResults | Where-Object { $_.status -eq "passed" }).Count
    failed_count = $failed.Count
    skipped_count = $skipped.Count
    log_dir = $LogDir
    cases = $allResults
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
    Write-Host "Trace replay ${status}: $($summary.passed_count)/$($summary.case_count) passed"
    Write-Host "Summary: $SummaryPath"
    foreach ($result in $allResults) {
        Write-Host "  $($result.status) $($result.id) ($($result.elapsed_ms)ms)"
    }
}

if ($failed.Count -gt 0 -or $skipped.Count -gt 0) {
    exit 1
}
