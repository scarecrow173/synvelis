$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
Set-Location -LiteralPath $repoRoot
$checks = @(
    @{ Name = 'fmt'; Args = @('run', 'fmt-check') },
    @{ Name = 'fmt-package'; Args = @('exec', '--', 'cargo', 'fmt', '-p', 'synvelis-workspace', '-p', 'synvelis-project', '--', '--check') },
    @{ Name = 'check-workspace'; Args = @('run', 'check', 'synvelis-workspace') },
    @{ Name = 'lint-workspace'; Args = @('run', 'lint', 'synvelis-workspace') },
    @{ Name = 'test-workspace'; Args = @('run', 'test', 'synvelis-workspace') },
    @{ Name = 'test-vcs-write'; Args = @('run', 'test-vcs-write') },
    @{ Name = 'test-vcs-write-timeout'; Args = @('run', 'test-vcs-write-timeout') },
    @{ Name = 'merge-faults'; Args = @('run', 'test', 'synvelis-project', '--test', 'vcs_w06_merge_faults', '--', '--', '--nocapture') },
    @{ Name = 'process-recovery'; Args = @('run', 'test', 'synvelis-project', '--test', 'vcs_w06_process_recovery', '--', '--', '--nocapture') },
    @{ Name = 'session-merge'; Args = @('run', 'test', 'synvelis-workspace', '--test', 'vcs_w06_session_merge', '--', '--', '--nocapture') },
    @{ Name = 'composition'; Args = @('run', 'test', 'synvelis-workspace', '--test', 'vcs_w06_composition', '--', '--', '--nocapture') }
)
$results = @()
$sourceSha = (& git rev-parse HEAD).Trim()
foreach ($check in $checks) {
    $started = [DateTimeOffset]::UtcNow
    $raw = [System.IO.Path]::GetTempFileName()
    $log = Join-Path $PSScriptRoot ($check.Name + '.log')
    try {
        $arguments = $check.Args
        & mise @arguments *> $raw
        $code = $LASTEXITCODE
        $lines = @(Get-Content -LiteralPath $raw)
        [IO.File]::WriteAllText($log, (($lines -join "`n").TrimEnd() + "`n"))
    } finally {
        Remove-Item -LiteralPath $raw -ErrorAction SilentlyContinue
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
    ConvertTo-Json -InputObject @($results) -Depth 4 | Set-Content (Join-Path $PSScriptRoot 'checks.json') -Encoding utf8
    Write-Output "$($check.Name): exit=$code"
}
if ($results.Where({ $_.log -ne 'fmt.log' -and $_.exit_code -ne 0 }).Count -gt 0) { exit 1 }
if (($results | Where-Object { $_.log -eq 'fmt.log' }).exit_code -ne 1) { exit 1 }
