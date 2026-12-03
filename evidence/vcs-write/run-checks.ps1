param([string]$EvidenceDirectory = $PSScriptRoot)

$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
Set-Location -LiteralPath $repoRoot
$outputRoot = [System.IO.Directory]::CreateDirectory($EvidenceDirectory).FullName
$checks = @(
    @{ Name = 'fmt-check'; Args = @('run', 'fmt-check') },
    @{ Name = 'fmt-package'; Args = @('exec', '--', 'cargo', 'fmt', '-p', 'synvelis-library', '--', '--check') },
    @{ Name = 'check'; Args = @('run', 'check', 'synvelis-library') },
    @{ Name = 'lint'; Args = @('run', 'lint', 'synvelis-library') },
    @{ Name = 'test'; Args = @('run', 'test', 'synvelis-library') },
    @{ Name = 'vcs-write'; Args = @('run', 'test-vcs-write') },
    @{ Name = 'vcs-write-timeout'; Args = @('run', 'test-vcs-write-timeout') },
    @{ Name = 'prek'; Args = @('exec', '--', 'prek', 'run', '--all-files') }
)
$results = @()
$sourceSha = (& git rev-parse HEAD).Trim()
foreach ($check in $checks) {
    $started = [DateTimeOffset]::UtcNow
    $raw = [System.IO.Path]::GetTempFileName()
    $arguments = $check.Args
    & mise @arguments *> $raw
    $code = $LASTEXITCODE
    $tail = @(Get-Content -LiteralPath $raw | Select-Object -Last 60 | ForEach-Object {
        if ($_.Length -gt 1200) { $_.Substring(0, 1200) + ' [長い行を省略]' } else { $_ }
    })
    $log = Join-Path $outputRoot ($check.Name + '.log')
    @('ログ末尾 60 行。1200 文字を超える行は省略。') + $tail | Set-Content -LiteralPath $log -Encoding utf8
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
    ConvertTo-Json -InputObject @($results) -Depth 4 | Set-Content (Join-Path $outputRoot 'checks.json') -Encoding utf8
    Write-Output "$($check.Name): exit=$code"
}
if ($results.Where({ $_.exit_code -ne 0 }).Count -gt 0) { exit 1 }
