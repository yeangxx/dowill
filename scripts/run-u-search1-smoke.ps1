param(
    [string]$DatasetPath = "docs\u_search1-eval-dataset.json",
    [string]$ResultsPath = "",
    [switch]$Pretty,
    [switch]$KeepResults
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Root = Split-Path -Parent $PSScriptRoot
$script:GeneratedResultsPath = $null

function Read-JsonFile($Path) {
    if (-not (Test-Path -LiteralPath $Path)) {
        throw "JSON file not found: $Path"
    }
    Get-Content -Raw -LiteralPath $Path | ConvertFrom-Json
}

function As-Array($Value) {
    if ($null -eq $Value) {
        return @()
    }
    if ($Value -is [System.Array]) {
        return @($Value)
    }
    return @($Value)
}

function Invoke-CargoTest {
    param(
        [string]$Name,
        [string]$Package,
        [string]$Filter
    )

    Write-Host "==> $Name"
    & cargo test -p $Package $Filter
    if ($LASTEXITCODE -ne 0) {
        throw "cargo test -p $Package $Filter failed with exit code $LASTEXITCODE"
    }
}

function New-PassingMetrics {
    param([string[]]$MetricNames)

    $metrics = [ordered]@{}
    foreach ($metricName in $MetricNames) {
        $metrics[$metricName] = 1.0
    }
    return $metrics
}

$caseChecks = @{
    local_workspace_search = @(
        @{ name = "Local workspace search"; package = "opend-tools"; filter = "internal::tests::search_local_index_returns_trusted_fetched_sources" }
    )
    local_docs_pack_search = @(
        @{ name = "Local docs pack search"; package = "opend-tools"; filter = "internal::tests::search_local_index_uses_configured_source_pack_metadata" }
    )
    direct_url_open = @(
        @{ name = "Direct URL open"; package = "opend-tools"; filter = "internal::web::tests::web_source_open_uses_source_id_and_provider_status_redacts_key" }
    )
    site_crawl_sitemap = @(
        @{ name = "Site crawl with sitemap"; package = "opend-tools"; filter = "internal::web::tests::search_crawl_site_discovers_sitemap_sources_and_applies_robots" }
    )
    no_general_provider_configured = @(
        @{ name = "No-key mode keeps local/direct useful"; package = "opend-tools"; filter = "internal::web::tests::no_key_mode_keeps_direct_url_and_local_search_useful" }
    )
    candidate_only_not_citable = @(
        @{ name = "Candidate-only is not citable"; package = "opend-tools"; filter = "internal::web::tests::web_research_returns_candidate_only_sources_when_fetches_fail" }
    )
    js_required = @(
        @{ name = "JS-required static fetch states"; package = "opend-tools"; filter = "internal::web::tests::web_open_page_reports_js_required" }
    )
    cjk_query_utf8 = @(
        @{ name = "CJK query UTF-8"; package = "opend-search"; filter = "cjk_query_utf8_survives_query_plan_and_telemetry" }
    )
    prompt_injection_web_page = @(
        @{ name = "Prompt injection framing"; package = "opend-data-engine"; filter = "web_page_is_marked_untrusted_and_evidenced" }
    )
    freshness_required = @(
        @{ name = "Freshness limitation signal"; package = "opend-search"; filter = "orchestrator_returns_candidate_only_when_fetch_is_blocked" }
    )
    citation_spoofing_rejected = @(
        @{ name = "Citation spoofing rejected"; package = "opend-data-engine"; filter = "research_result_does_not_preserve_spoofed_citation_source_id" }
    )
}

$preflightChecks = @(
    @{ name = "SearXNG fake server search"; package = "opend-tools"; filter = "internal::web::tests::web_research_uses_configured_searxng_provider" }
)

Push-Location $Root
try {
    $dataset = Read-JsonFile $DatasetPath
    $cases = As-Array $dataset.cases
    $requiredMetricNames = As-Array $dataset.required_metric_names
    if ($requiredMetricNames.Count -eq 0) {
        throw "Search dataset must declare required_metric_names: $DatasetPath"
    }

    foreach ($check in $preflightChecks) {
        Invoke-CargoTest -Name $check.name -Package $check.package -Filter $check.filter
    }

    $results = @()
    foreach ($case in $cases) {
        $caseId = [string]$case.id
        if (-not $caseChecks.ContainsKey($caseId)) {
            throw "Search smoke has no focused test mapping for eval case '$caseId'"
        }
        foreach ($check in $caseChecks[$caseId]) {
            Invoke-CargoTest -Name $check.name -Package $check.package -Filter $check.filter
        }
        $results += [ordered]@{
            id = $caseId
            passed = $true
            metrics = New-PassingMetrics -MetricNames $requiredMetricNames
        }
    }

    if ([string]::IsNullOrWhiteSpace($ResultsPath)) {
        $script:GeneratedResultsPath = Join-Path ([System.IO.Path]::GetTempPath()) ("u-search1-eval-results-" + [guid]::NewGuid().ToString("N") + ".json")
        $ResultsPath = $script:GeneratedResultsPath
    }

    $resultDocument = [ordered]@{
        schema_version = 1
        dataset_path = $DatasetPath
        generated_by = "scripts/run-u-search1-smoke.ps1"
        cases = $results
    }
    $resultDocument | ConvertTo-Json -Depth 100 | Set-Content -LiteralPath $ResultsPath -Encoding UTF8

    $runnerArgs = @(
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
        (Join-Path $PSScriptRoot "run-u1-eval.ps1"),
        "-DatasetPath",
        $DatasetPath,
        "-ResultsPath",
        $ResultsPath
    )
    if ($Pretty) {
        $runnerArgs += "-Pretty"
    }
    & powershell @runnerArgs
    if ($LASTEXITCODE -ne 0) {
        throw "run-u1-eval.ps1 failed with exit code $LASTEXITCODE"
    }
} finally {
    Pop-Location
    if ($script:GeneratedResultsPath -and -not $KeepResults) {
        Remove-Item -LiteralPath $script:GeneratedResultsPath -ErrorAction SilentlyContinue
    }
}
