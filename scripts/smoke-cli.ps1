param(
    [string]$RustToolchain = "",
    [switch]$KeepTemp
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Root = Split-Path -Parent $PSScriptRoot
$TempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("opend-cli-smoke-" + [guid]::NewGuid().ToString("N"))
$TempHome = Join-Path $TempRoot "home"
$Project = Join-Path $TempRoot "project"
$Bundle = Join-Path $TempRoot "session.json"

function Invoke-Step {
    param(
        [string]$Name,
        [scriptblock]$Command
    )
    Write-Host "==> $Name"
    & $Command
}

function Assert-Contains {
    param(
        [string]$Text,
        [string]$Expected,
        [string]$Context
    )
    if (-not $Text.Contains($Expected)) {
        throw "Expected '$Expected' in $Context. Output:`n$Text"
    }
}

function Invoke-Opend {
    param([Parameter(ValueFromRemainingArguments = $true)][string[]]$Arguments)
    $Output = & $script:OpendExe @Arguments 2>&1
    $Text = ($Output | Out-String).Trim()
    if ($LASTEXITCODE -ne 0) {
        throw "opend $($Arguments -join ' ') failed with exit code $LASTEXITCODE`n$Text"
    }
    return $Text
}

Push-Location $Root
try {
    $CargoArgs = @("build", "-p", "opend-cli")
    if ($RustToolchain) {
        $CargoArgs = @("+$RustToolchain") + $CargoArgs
    }
    Invoke-Step "Build CLI debug binary" {
        & cargo @CargoArgs
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed with exit code $LASTEXITCODE"
        }
    }

    $script:OpendExe = Join-Path $Root "target/debug/opend.exe"
    if (-not (Test-Path $script:OpendExe)) {
        $script:OpendExe = Join-Path $Root "target/debug/opend"
    }
    if (-not (Test-Path $script:OpendExe)) {
        throw "opend debug binary not found under target/debug"
    }

    New-Item -ItemType Directory -Path $TempHome, $Project | Out-Null
    $OldUserProfile = $env:USERPROFILE
    $OldHome = $env:HOME
    $OldOpenAiKey = $env:OPENAI_API_KEY
    $OldOpendApiKey = $env:OPEND_MODEL__API_KEY
    try {
        $env:USERPROFILE = $TempHome
        $env:HOME = $TempHome
        $env:OPENAI_API_KEY = $null
        $env:OPEND_MODEL__API_KEY = $null

        Invoke-Step "Version command" {
            $Output = Invoke-Opend --project $Project version
            Assert-Contains $Output "opend" "version"
        }

        Invoke-Step "Doctor without credentials" {
            $Output = Invoke-Opend --project $Project doctor
            Assert-Contains $Output "session_store=ok" "doctor"
            Assert-Contains $Output "credential.openai-responses=" "doctor"

            $JsonOutput = Invoke-Opend --json --project $Project doctor
            $Doctor = $JsonOutput | ConvertFrom-Json
            if ($Doctor.session.store.status -ne "ok") {
                throw "doctor --json did not report an ok session store. Output:`n$JsonOutput"
            }
            if (-not $Doctor.model.default) {
                throw "doctor --json did not include model.default. Output:`n$JsonOutput"
            }
        }

        Invoke-Step "Config get" {
            $Output = Invoke-Opend --project $Project config get model.active_model
            Assert-Contains $Output "model.active_model=" "config get"
        }

        Invoke-Step "Credential status" {
            $Output = Invoke-Opend --project $Project credentials status openai-compatible
            Assert-Contains $Output "credential.openai-compatible=" "credentials status"

            $JsonOutput = Invoke-Opend --json --project $Project credentials status openai-compatible
            $Credential = $JsonOutput | ConvertFrom-Json
            if ($Credential.provider -ne "openai-compatible") {
                throw "credentials status --json did not include provider. Output:`n$JsonOutput"
            }
        }

        Invoke-Step "Plan lifecycle" {
            $Output = Invoke-Opend --project $Project plan create "smoke goal"
            Assert-Contains $Output "goal=smoke goal" "plan create"
            $SessionId = (($Output -split "`r?`n") | Where-Object { $_ -like "session=*" } | Select-Object -First 1) -replace "^session=", ""
            if (-not $SessionId) {
                throw "plan create did not print session id. Output:`n$Output"
            }
            $script:SmokeSessionId = $SessionId

            $Output = Invoke-Opend --project $Project plan show --session $SessionId
            Assert-Contains $Output "goal=smoke goal" "plan show"

            $Output = Invoke-Opend --project $Project plan update --session $SessionId --step 1 --status done
            Assert-Contains $Output "Done: smoke goal" "plan update"
        }

        Invoke-Step "Sessions list" {
            $Output = Invoke-Opend --project $Project sessions --limit 5
            Assert-Contains $Output $script:SmokeSessionId "sessions"

            $JsonOutput = Invoke-Opend --json --project $Project sessions --limit 5
            $Sessions = $JsonOutput | ConvertFrom-Json
            if (-not ($Sessions.sessions | Where-Object { $_.id -eq $script:SmokeSessionId })) {
                throw "sessions --json did not include the smoke session. Output:`n$JsonOutput"
            }
        }

        Invoke-Step "Checkpoint and history" {
            $Output = Invoke-Opend --project $Project checkpoint --session $script:SmokeSessionId --label smoke
            if (-not $Output) {
                throw "checkpoint did not print an id"
            }

            $Output = Invoke-Opend --project $Project history --session $script:SmokeSessionId --events 5
            Assert-Contains $Output "checkpoints=" "history"
        }

        Invoke-Step "Logs tolerate empty event log" {
            $Output = Invoke-Opend --project $Project logs --session $script:SmokeSessionId --tail 5
            Assert-Contains $Output "event log" "logs"
        }

        Invoke-Step "Session bundle export/import" {
            $Output = Invoke-Opend --project $Project export-session --session $script:SmokeSessionId --output $Bundle
            Assert-Contains $Output "exported session" "export-session"
            if (-not (Test-Path $Bundle)) {
                throw "session bundle was not written: $Bundle"
            }

            $Output = Invoke-Opend --project $Project import-session --input $Bundle --overwrite
            Assert-Contains $Output "imported session" "import-session"
        }
    } finally {
        $env:USERPROFILE = $OldUserProfile
        $env:HOME = $OldHome
        $env:OPENAI_API_KEY = $OldOpenAiKey
        $env:OPEND_MODEL__API_KEY = $OldOpendApiKey
    }

    Write-Host "CLI smoke passed"
} finally {
    Pop-Location
    if (-not $KeepTemp -and (Test-Path $TempRoot)) {
        Remove-Item -LiteralPath $TempRoot -Recurse -Force
    } elseif ($KeepTemp) {
        Write-Host "Temp root kept: $TempRoot"
    }
}
