$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path

$caseChecks = @(
    @{ Name = 'vcs-write'; Args = @('run', 'test-vcs-write') },
    @{ Name = 'vcs-write-timeout'; Args = @('run', 'test-vcs-write-timeout') },
    @{ Name = 'stage'; Args = @('run', 'test', 'synvelis-library', '--test', 'vcs_w01_stage_apply', '--', '--', '--nocapture') },
    @{ Name = 'merge-faults'; Args = @('run', 'test', 'synvelis-project', '--test', 'vcs_w06_merge_faults', '--', '--', '--nocapture') },
    @{ Name = 'process-recovery'; Args = @('run', 'test', 'synvelis-project', '--test', 'vcs_w06_process_recovery', '--', '--', '--nocapture') },
    @{ Name = 'composition'; Args = @('run', 'test', 'synvelis-workspace', '--test', 'vcs_w06_composition', '--', '--', '--nocapture') },
    @{ Name = 'session-merge'; Args = @('run', 'test', 'synvelis-workspace', '--test', 'vcs_w06_session_merge', '--', '--', '--nocapture') },
    @{ Name = 'player-rt'; Args = @('run', 'test', 'synvelis-player', '--test', 'vcs_w06_rt', '--', '--', '--nocapture') },
    @{ Name = 'player-rt-split'; Args = @('run', 'test', 'synvelis-player', '--test', 'vcs_w06_rt_split', '--', '--', '--nocapture') },
    @{ Name = 'app-rt-split'; Args = @('run', 'test', 'synvelis-app', '--test', 'vcs_w06_app_rt_split', '--', '--', '--nocapture') },
    @{ Name = 'prod-headless'; Args = @('run', 'test', 'synvelis-app', '--test', 'vcs_w06_prod_headless_rt', '--', '--', '--nocapture') },
    @{ Name = 'commit-render'; Args = @('run', 'test', 'synvelis-workspace', '--test', 'vcs_w06_commit_render', '--', '--', '--nocapture') },
    @{ Name = 'input-prod-rt'; Args = @('run', 'test', 'synvelis-app', '--test', 'vcs_w06_input_prod_rt', '--', '--', '--nocapture') },
    @{ Name = 'test-rt'; Args = @('run', 'test-rt') }
)
$packages = @('synvelis-library', 'synvelis-project', 'synvelis-workspace', 'synvelis-player', 'synvelis-app', 'synvelis-cli')
$checks = @(@{ Name = 'fmt-check'; Args = @('run', 'fmt-check') }) + $caseChecks
foreach ($package in $packages) {
    $checks += @{ Name = "check-$package"; Args = @('run', 'check', $package) }
    $checks += @{ Name = "lint-$package"; Args = @('run', 'lint', $package) }
    $checks += @{ Name = "test-$package"; Args = @('run', 'test', $package) }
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
        Remove-Item -LiteralPath $raw -ErrorAction SilentlyContinue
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
if ($results.Where({ $_.exit_code -ne 0 }).Count -gt 0) { exit 1 }
