$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
$checks = @(
    @{ Name = 'torn-write'; Args = @('run', 'test', 'synvelis-project', '--test', 'vcs_w06_torn_write', '--', '--', '--nocapture') },
    @{ Name = 'merge-faults'; Args = @('run', 'test', 'synvelis-project', '--test', 'vcs_w06_merge_faults', '--', '--', '--nocapture') },
    @{ Name = 'process-recovery'; Args = @('run', 'test', 'synvelis-project', '--test', 'vcs_w06_process_recovery', '--', '--', '--nocapture') },
    @{ Name = 'real-fs'; Args = @('run', 'test-project-real-fs') },
    @{ Name = 'fmt'; Args = @('run', 'fmt-check') },
    @{ Name = 'fmt-package'; Args = @('exec', '--', 'cargo', 'fmt', '-p', 'synvelis-project', '--', '--check') },
    @{ Name = 'check-project'; Args = @('run', 'check', 'synvelis-project') },
    @{ Name = 'lint-project'; Args = @('run', 'lint', 'synvelis-project') },
    @{ Name = 'test-project'; Args = @('run', 'test', 'synvelis-project') },
    @{ Name = 'prek'; Args = @('exec', '--', 'prek', 'run', '--all-files') }
)
$sourceSha = (& git rev-parse HEAD).Trim()
$results = @()
foreach ($check in $checks) {
    $started = [DateTimeOffset]::UtcNow
    $raw = [IO.Path]::GetTempFileName()
    try {
        $arguments = $check.Args
        & mise @arguments *> $raw
        $code = $LASTEXITCODE
        $lines = @(Get-Content -LiteralPath $raw)
        $content = ($lines -join "`n").TrimEnd()
        if ($content.Length -gt 0) { $content += "`n" }
        [IO.File]::WriteAllText((Join-Path $PSScriptRoot ($check.Name + '.log')), $content)
    } finally {
        Remove-Item -LiteralPath $raw
    }
    $results += [ordered]@{
        command = 'mise ' + ($arguments -join ' ')
        sha = $sourceSha
        os = [Environment]::OSVersion.VersionString
        arch = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        started_utc = $started.ToString('o')
        ended_utc = [DateTimeOffset]::UtcNow.ToString('o')
        exit_code = $code
        log = $check.Name + '.log'
    }
    ConvertTo-Json -InputObject @($results) -Depth 4 | Set-Content (Join-Path $PSScriptRoot 'checks.json') -Encoding utf8
    Write-Output "$($check.Name): exit=$code"
}
if ($results.Where({ $_.log -ne 'fmt.log' -and $_.exit_code -ne 0 }).Count -gt 0) { exit 1 }
$fmtResult = $results | Where-Object { $_.log -eq 'fmt.log' }
if ($fmtResult.exit_code -ne 0) {
    $fmtLog = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'fmt.log') -Raw
    if ($fmtResult.exit_code -ne 1 -or $fmtLog -notmatch 'os error 206') { exit 1 }
}
