$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
$checks = @(
    @{ Name = 'fmt'; Args = @('run', 'fmt-check') },
    @{ Name = 'fmt-package'; Args = @('exec', '--', 'cargo', 'fmt', '-p', 'synvelis-app', '--', '--check') },
    @{ Name = 'check-app'; Args = @('run', 'check', 'synvelis-app') },
    @{ Name = 'lint-app'; Args = @('run', 'lint', 'synvelis-app') },
    @{ Name = 'test-app'; Args = @('run', 'test', 'synvelis-app') },
    @{ Name = 'prod-headless'; Args = @('run', 'test', 'synvelis-app', '--test', 'vcs_w06_prod_headless_rt', '--', '--', '--nocapture') },
    @{ Name = 'app-rt-split'; Args = @('run', 'test', 'synvelis-app', '--test', 'vcs_w06_app_rt_split', '--', '--', '--nocapture') },
    @{ Name = 'sf03-session-engine'; Args = @('run', 'test', 'synvelis-app', '--test', 'sf03_session_engine', '--', '--', '--nocapture') },
    @{ Name = 'player-rt-split'; Args = @('run', 'test', 'synvelis-player', '--test', 'vcs_w06_rt_split', '--', '--', '--nocapture') },
    @{ Name = 'player-rt'; Args = @('run', 'test', 'synvelis-player', '--test', 'vcs_w06_rt', '--', '--', '--nocapture') },
    @{ Name = 'workspace-session-merge'; Args = @('run', 'test', 'synvelis-workspace', '--test', 'vcs_w06_session_merge', '--', '--', '--nocapture') },
    @{ Name = 'workspace-composition'; Args = @('run', 'test', 'synvelis-workspace', '--test', 'vcs_w06_composition', '--', '--', '--nocapture') },
    @{ Name = 'test-rt'; Args = @('run', 'test-rt') },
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
