param(
    [Parameter(Mandatory = $true)]
    [string]$ArtifactPath
)

$ErrorActionPreference = "Stop"

$Artifact = Resolve-Path -LiteralPath $ArtifactPath
$ArtifactValue = $Artifact.Path

if ($env:OPEND_SIGNING_COMMAND) {
    $Command = $env:OPEND_SIGNING_COMMAND.Replace("{artifact}", $ArtifactValue)
    Write-Host "Signing with OPEND_SIGNING_COMMAND: $ArtifactValue"
    $PowerShellExe = (Get-Process -Id $PID).Path
    & $PowerShellExe -NoProfile -ExecutionPolicy Bypass -Command $Command
    if ($LASTEXITCODE -ne 0) {
        throw "custom signing failed with exit code $LASTEXITCODE"
    }
    exit 0
}

$RunningOnWindows = if (Get-Variable -Name IsWindows -ErrorAction SilentlyContinue) {
    $IsWindows
} else {
    $env:OS -eq "Windows_NT"
}

if ($RunningOnWindows -and $env:OPEND_SIGNTOOL_THUMBPRINT) {
    $TimestampUrl = if ($env:OPEND_SIGNTOOL_TIMESTAMP_URL) {
        $env:OPEND_SIGNTOOL_TIMESTAMP_URL
    } else {
        "http://timestamp.digicert.com"
    }

    Write-Host "Signing with signtool: $ArtifactValue"
    signtool sign /fd SHA256 /td SHA256 /tr $TimestampUrl /sha1 $env:OPEND_SIGNTOOL_THUMBPRINT $ArtifactValue
    if ($LASTEXITCODE -ne 0) {
        throw "signtool failed with exit code $LASTEXITCODE"
    }
    exit 0
}

Write-Host "No signing configuration found; leaving unsigned: $ArtifactValue"
