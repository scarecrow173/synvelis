param([switch]$Focused)
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
$checks = @(
    @{ Name = 'process-recovery'; Args = @('run', 'test', 'synvelis-project', '--test', 'vcs_w06_process_recovery', '--', '--', '--nocapture') },
    @{ Name = 'rt-process'; Args = @('run', 'test', 'synvelis-player', '--test', 'vcs_w06_rt', '--', '--', '--nocapture') }
)
if (-not $Focused) {
    $checks += @(
        @{ Name = 'fmt'; Args = @('run', 'fmt-check') },
        @{ Name = 'fmt-package'; Args = @('exec', '--', 'cargo', 'fmt', '-p', 'synvelis-project', '-p', 'synvelis-player', '--', '--check') },
        @{ Name = 'check-library'; Args = @('run', 'check', 'synvelis-library') },
        @{ Name = 'check-project'; Args = @('run', 'check', 'synvelis-project') },
        @{ Name = 'check-player'; Args = @('run', 'check', 'synvelis-player') },
        @{ Name = 'lint-library'; Args = @('run', 'lint', 'synvelis-library') },
        @{ Name = 'lint-recovery'; Args = @('run', 'lint', 'synvelis-project', '--test', 'vcs_w06_process_recovery') },
        @{ Name = 'lint-rt'; Args = @('run', 'lint', 'synvelis-player', '--test', 'vcs_w06_rt') },
        @{ Name = 'test-library'; Args = @('run', 'test', 'synvelis-library') },
        @{ Name = 'test-merge'; Args = @('run', 'test', 'synvelis-project', '--test', 'vcs_w06_merge_faults') },
        @{ Name = 'test-rt'; Args = @('run', 'test-rt') }
    )
}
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
    $manifest = if ($Focused) { 'focused-checks.json' } else { 'checks.json' }
    ConvertTo-Json -InputObject @($results) -Depth 4 | Set-Content (Join-Path $PSScriptRoot $manifest) -Encoding utf8
    Write-Output "$($check.Name): exit=$code"
}
if ($results.Where({ $_.exit_code -ne 0 }).Count -gt 0) { exit 1 }
