$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
Set-Location -LiteralPath $repoRoot
$checks = @(Get-Content (Join-Path $PSScriptRoot 'checks.json') -Raw | ConvertFrom-Json)
$integration = @(Get-Content (Join-Path $PSScriptRoot 'integration-checks.json') -Raw | ConvertFrom-Json)
if ($checks.Count -ne 8 -or $integration.Count -ne 3) { throw '検証記録が不足している' }
$sourceSha = $checks[0].sha
if (@(($checks + $integration) | Where-Object { $_.sha -ne $sourceSha }).Count) {
    throw '検証 SHA が混在している'
}
& git diff --exit-code $sourceSha -- crates Cargo.toml Cargo.lock mise.toml
if ($LASTEXITCODE -ne 0) { throw '検証対象のコードまたは依存設定が変わっている' }
foreach ($check in $integration) {
    if ($check.exit_code -ne 0) { throw '統合実走が失敗している' }
}
foreach ($check in $checks) {
    if ($check.exit_code -ne 0 -and $check.command -notin @('mise run fmt-check', 'mise exec -- prek run --all-files')) {
        throw 'package 検証が失敗している'
    }
}
if ($checks[0].exit_code -ne 0 -and !(Select-String -LiteralPath (Join-Path $PSScriptRoot 'fmt-check.log') -SimpleMatch 'os error 206' -Quiet)) {
    throw '既知の Windows fmt 環境制限以外の失敗'
}
if ($checks[-1].exit_code -ne 0) {
    $prek = Get-Content (Join-Path $PSScriptRoot 'prek-final.json') -Raw | ConvertFrom-Json
    if ($prek.exit_code -ne 0 -or $prek.sha -ne $sourceSha) { throw '最終 prek の成功記録がない' }
}
$expected = @{
    'stage.log' = @('test vcsw_stage_05_cancel_after_index_lock_is_created ... ok', '11 passed; 0 failed; 0 ignored')
    'merge.log' = @('5 passed; 0 failed; 0 ignored', 'VCSW-FAULT-04 Applied ', 'VCSW-FAULT-04 Failed ')
    'composition.log' = @('test vcsw_e2e_04_and_06_diverged_apply_save_commit_and_query ... ok', 'test vcsw_rcp_01_commit_render_contract_composition ... ok', 'test rt_case::rt_vcsw_fault_06_active_record_ingress ... ok', '3 passed; 0 failed; 0 ignored')
    'vcs-write.log' = @('13 passed; 0 failed; 1 ignored', 'VCSW-FAULT-03-pre ', 'VCSW-FAULT-03-post ')
    'vcs-write-timeout.log' = @('1 passed; 0 failed; 0 ignored')
}
foreach ($name in $expected.Keys) {
    $log = [IO.File]::ReadAllText((Join-Path $PSScriptRoot $name))
    foreach ($marker in $expected[$name]) {
        if (!$log.Contains($marker)) { throw "観測行が不足している: $name" }
    }
}
$source = Get-Content crates/synvelis-library/tests/vcs_w06_git.rs -Raw
$canaries = @([regex]::Matches($source, 'const (?:TICKET|URL_SECRET|HOOK_SECRET): &str = "([^"]+)";') |
    ForEach-Object { $_.Groups[1].Value })
if ($canaries.Count -ne 3) { throw 'canary 定義が不足している' }
foreach ($file in Get-ChildItem evidence/vcs-write -Recurse -File) {
    $body = [IO.File]::ReadAllText($file.FullName)
    foreach ($canary in $canaries) {
        if ($body.Contains($canary)) { throw "証拠に canary が含まれる: $($file.Name)" }
    }
}
$documents = @('docs/specs/vcs-write-fault-matrix.md', 'docs/designs/vcs-write-fault-matrix.md', 'docs/test-specs/vcs-write-fault-matrix.md', 'evidence/vcs-write/integration/ledger.md')
foreach ($document in $documents) {
    foreach ($match in [regex]::Matches([IO.File]::ReadAllText($document), '\]\(([^)]+)\)')) {
        $target = $match.Groups[1].Value
        if ($target -match '^(https?://|#)') { continue }
        if (!(Test-Path -LiteralPath (Join-Path (Split-Path $document) $target.Split('#')[0]))) {
            throw "リンクが存在しない: $document"
        }
    }
}
& git diff --check
if ($LASTEXITCODE -ne 0) { throw 'diff-check が失敗した' }
[ordered]@{
    sha = $sourceSha
    checked_utc = [DateTimeOffset]::UtcNow.ToString('o')
    source_unchanged = 'Pass'
    integration_observations = 'Pass'
    evidence_canary_scan = 'Pass'
    local_links = 'Pass'
    diff_check = 'Pass'
    scope = '観測行と証拠の整合監査。全体受入や fmt-check の Pass を意味しない'
} | ConvertTo-Json | Set-Content (Join-Path $PSScriptRoot 'audit.json') -Encoding utf8
