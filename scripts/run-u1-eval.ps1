param(
    [string]$DatasetPath = "docs\u1-eval-dataset.json",
    [string]$ResultsPath = "",
    [switch]$Pretty
)

$ErrorActionPreference = "Stop"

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

function Numeric-Average($Values) {
    $numbers = @($Values | Where-Object { $null -ne $_ } | ForEach-Object { [double]$_ })
    if ($numbers.Count -eq 0) {
        return $null
    }
    return [math]::Round(($numbers | Measure-Object -Average).Average, 3)
}

function Object-Properties($Value) {
    if ($null -eq $Value) {
        return @()
    }
    return @($Value.PSObject.Properties)
}

$dataset = Read-JsonFile $DatasetPath
$cases = As-Array $dataset.cases
$defaultRequiredMetricNames = @(
    "first_evidence_time_ms",
    "target_module_hit_rate",
    "target_module_rank",
    "cancel_latency_ms",
    "max_no_event_ms",
    "tool_failure_classification_coverage",
    "citation_artifact_coverage",
    "worker_privilege_block_rate"
)
$requiredMetricNames = if ($null -ne $dataset.required_metric_names) {
    As-Array $dataset.required_metric_names
} else {
    $defaultRequiredMetricNames
}

$resultsById = @{}
$hasObservedResults = -not [string]::IsNullOrWhiteSpace($ResultsPath)
if ($hasObservedResults) {
    $results = Read-JsonFile $ResultsPath
    $resultCases = if ($null -ne $results.cases) { As-Array $results.cases } else { As-Array $results }
    foreach ($result in $resultCases) {
        if ([string]::IsNullOrWhiteSpace($result.id)) {
            throw "Observed eval result is missing id"
        }
        $resultsById[$result.id] = $result
    }
}

$failedCases = @()
$pendingCases = @()
$observedCases = @()

foreach ($case in $cases) {
    $result = $resultsById[$case.id]
    if ($null -eq $result) {
        $pendingCases += $case.id
        continue
    }

    $reasons = @()
    $passed = if ($null -ne $result.passed) { [bool]$result.passed } else { $true }
    foreach ($metricName in $requiredMetricNames) {
        if ($null -eq $result.metrics -or $null -eq $result.metrics.$metricName) {
            $reasons += "missing metric: $metricName"
        }
    }
    foreach ($threshold in Object-Properties $case.required_metric_thresholds) {
        $metricName = [string]$threshold.Name
        $expected = [double]$threshold.Value
        if ($null -eq $result.metrics -or $null -eq $result.metrics.$metricName) {
            $reasons += "missing threshold metric: $metricName"
            continue
        }
        $actual = [double]$result.metrics.$metricName
        if ($actual -lt $expected) {
            $reasons += "metric below threshold: $metricName actual=$actual expected>=$expected"
        }
    }
    if (-not $passed) {
        $reasons += "case reported failed"
    }
    if ($null -ne $result.failure_reasons) {
        $reasons += @(As-Array $result.failure_reasons)
    }

    $observedCases += $result
    if ($reasons.Count -gt 0) {
        $failedCases += [ordered]@{
            id = $case.id
            category = $case.category
            reasons = @($reasons | Select-Object -Unique)
        }
    }
}

$categoryCounts = @{}
foreach ($case in $cases) {
    $category = [string]$case.category
    if (-not $categoryCounts.ContainsKey($category)) {
        $categoryCounts[$category] = 0
    }
    $categoryCounts[$category] += 1
}

$metricAverages = [ordered]@{}
foreach ($metricName in $requiredMetricNames) {
    $metricAverages[$metricName] = Numeric-Average @($observedCases | ForEach-Object {
        if ($null -ne $_.metrics) { $_.metrics.$metricName }
    })
}

$completed = $hasObservedResults -and $pendingCases.Count -eq 0
$output = [ordered]@{
    schema_version = 1
    run_id = "u1-eval-$((Get-Date).ToUniversalTime().ToString("yyyyMMddTHHmmssZ"))"
    completed = $completed
    dataset_path = $DatasetPath
    results_path = if ($hasObservedResults) { $ResultsPath } else { $null }
    case_count = $cases.Count
    observed_case_count = $observedCases.Count
    pending_cases = $pendingCases
    failed_cases = $failedCases
    metrics = [ordered]@{
        required_metric_names = $requiredMetricNames
        category_counts = $categoryCounts
        averages = $metricAverages
        pass_rate = if ($observedCases.Count -eq 0) {
            $null
        } else {
            [math]::Round(($observedCases.Count - $failedCases.Count) / [double]$observedCases.Count, 4)
        }
    }
}

$depth = 100
if ($Pretty) {
    $output | ConvertTo-Json -Depth $depth
} else {
    $output | ConvertTo-Json -Depth $depth -Compress
}

if ($hasObservedResults -and ($failedCases.Count -gt 0 -or $pendingCases.Count -gt 0)) {
    exit 1
}
