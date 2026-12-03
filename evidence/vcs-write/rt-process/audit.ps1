$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
$checks = @(Get-Content (Join-Path $PSScriptRoot 'checks.json') -Raw | ConvertFrom-Json)
if ($checks.Count -ne 13 -or $checks.command -notcontains 'mise run test-rt') { throw '正規 runner の完了記録が揃っていない' }
$validatedSha = $checks[0].sha
if ($checks.Where({ $_.sha -ne $validatedSha }).Count -ne 0) { throw '検証 SHA が混在している' }
& git diff --exit-code $validatedSha -- crates Cargo.toml Cargo.lock mise.toml
if ($LASTEXITCODE -ne 0) { throw '検証後にコードまたは依存設定が変わっている' }
$recovery = Get-Content (Join-Path $PSScriptRoot 'process-recovery.log') -Raw
$rt = Get-Content (Join-Path $PSScriptRoot 'rt-process.log') -Raw
foreach ($pattern in @('before_apply=true killed=true', 'before_apply=false killed=true', 'replay=2 undo=0')) {
    if (-not $recovery.Contains($pattern)) { throw "回復観測行がない: $pattern" }
}
if (-not $rt.Contains('held=true blocks=64 frames=8192 pcm=direct-input-oracle alloc=0 realloc=0 dealloc=0')) { throw 'RT 観測行がない' }
foreach ($check in $checks) {
    if (-not (Test-Path (Join-Path $PSScriptRoot $check.log))) { throw "ログがない: $($check.log)" }
}
$files = @(
    'crates/synvelis-project/tests/vcs_w06_process_recovery.rs',
    'crates/synvelis-player/tests/vcs_w06_rt.rs',
    'crates/synvelis-project/tests/fixtures/vcs-w06/mod.rs',
    'Cargo.lock'
)
$hashes = @($files | ForEach-Object { [ordered]@{ path = $_; sha256 = (Get-FileHash $_ -Algorithm SHA256).Hash } })
$result = [ordered]@{
    validated_sha = $validatedSha
    audited_head = (& git rev-parse HEAD).Trim()
    utc = [DateTimeOffset]::UtcNow.ToString('o')
    code_and_dependency_diff = 'empty'
    observations_present = $true
    files = $hashes
    failed_checks = @($checks | Where-Object exit_code -NE 0 | Select-Object command, exit_code, log)
}
$result | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $PSScriptRoot 'audit.json') -Encoding utf8
Write-Output 'コード・依存設定の不変と観測行を確認。個別検証の Fail は audit.json に保持。'
