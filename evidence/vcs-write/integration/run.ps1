$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
Set-Location -LiteralPath $repoRoot
$checks = @(
    @{ Name = 'stage'; Args = @('run', 'test', 'synvelis-library', '--test', 'vcs_w01_stage_apply', '--', '--', '--nocapture') },
    @{ Name = 'merge'; Args = @('run', 'test', 'synvelis-project', '--test', 'vcs_w06_merge_faults', '--', '--', '--nocapture') },
    @{ Name = 'composition'; Args = @('run', 'test', 'synvelis-workspace', '--test', 'vcs_w06_composition', '--', '--', '--nocapture') }
)
$results = @()
$sourceSha = (& git rev-parse HEAD).Trim()
foreach ($check in $checks) {
    $started = [DateTimeOffset]::UtcNow
    $raw = [System.IO.Path]::GetTempFileName()
    try {
        $arguments = $check.Args
        & mise @arguments *> $raw
        $code = $LASTEXITCODE
        $log = Join-Path $PSScriptRoot ($check.Name + '.log')
        $lines = @(Get-Content -LiteralPath $raw)
        [IO.File]::WriteAllText($log, (($lines -join "`n").TrimEnd() + "`n"))
    } finally {
        Remove-Item -LiteralPath $raw
    }
    $results += [ordered]@{
        command = 'mise ' + ($arguments -join ' ')
        sha = $sourceSha
        os = [System.Environment]::OSVersion.VersionString
        arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        started_utc = $started.ToString('o')
        ended_utc = [DateTimeOffset]::UtcNow.ToString('o')
        exit_code = $code
        log = [System.IO.Path]::GetFileName($log)
    }
    ConvertTo-Json -InputObject @($results) -Depth 4 | Set-Content (Join-Path $PSScriptRoot 'integration-checks.json') -Encoding utf8
    Write-Output "$($check.Name): exit=$code"
}
if ($results.Where({ $_.exit_code -ne 0 }).Count -gt 0) { exit 1 }
