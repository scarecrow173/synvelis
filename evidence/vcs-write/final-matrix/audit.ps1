$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
Set-Location -LiteralPath $repoRoot

$checks = @(Get-Content (Join-Path $PSScriptRoot 'checks.json') -Raw | ConvertFrom-Json)
if ($checks.Count -ne 33) { throw "検証記録数が不足している: $($checks.Count)" }
$sourceSha = $checks[0].sha
if (@($checks | Where-Object { $_.sha -ne $sourceSha }).Count) { throw '検証 SHA が混在している' }
foreach ($check in $checks) {
    if ($check.exit_code -ne 0) { throw "検証コマンドが失敗している: $($check.command)" }
    if (!(Test-Path -LiteralPath (Join-Path $PSScriptRoot $check.log))) { throw "ログがない: $($check.log)" }
}

& git diff --exit-code $sourceSha -- crates Cargo.toml Cargo.lock mise.toml
if ($LASTEXITCODE -ne 0) { throw '検証対象のコードまたは依存設定が変わっている' }

$expected = @{
    'vcs-write.log' = @('13 passed; 0 failed; 1 ignored', 'VCSW-FAULT-03-pre ', 'VCSW-FAULT-03-post ', 'VCSW-FAULT-04 live_child=true')
    'vcs-write-timeout.log' = @('1 passed; 0 failed; 0 ignored')
    'stage.log' = @('11 passed; 0 failed; 0 ignored', 'vcsw_stage_05_cancel_after_index_lock_is_created')
    'merge-faults.log' = @('5 passed; 0 failed; 0 ignored', 'VCSW-FAULT-04 Applied ', 'VCSW-FAULT-04 Failed ')
    'process-recovery.log' = @('1 passed; 0 failed; 0 ignored', 'VCSW-FAULT-04-process ')
    'composition.log' = @('3 passed; 0 failed; 0 ignored', 'vcsw_e2e_04_and_06_diverged_apply_save_commit_and_query', 'vcsw_rcp_01_commit_render_contract_composition', 'rt_vcsw_fault_06_active_record_ingress')
    'session-merge.log' = @('7 passed; 0 failed; 0 ignored')
    'player-rt.log' = @('1 passed; 0 failed; 0 ignored', 'VCSW-FAULT-06-process ')
    'player-rt-split.log' = @('1 passed; 0 failed; 0 ignored', 'VCSW-FAULT-06-S1-SPLIT ')
    'app-rt-split.log' = @('1 passed; 0 failed; 0 ignored', 'VCSW-FAULT-06-S3-APP-SPLIT ')
    'prod-headless.log' = @('1 passed; 0 failed; 0 ignored', 'VCSW-FAULT-06-PROD-HEADLESS ', 'alloc_delta={allocations:0,reallocations:0,deallocations:0')
    'commit-render.log' = @('4 passed; 0 failed; 0 ignored', 'commit_with_oncommit_produces_observable_render_job')
    'input-prod-rt.log' = @('1 passed; 0 failed; 0 ignored', 'VCSW-FAULT-06-INPUT-BOUNDARY ')
}
foreach ($name in $expected.Keys) {
    $log = [IO.File]::ReadAllText((Join-Path $PSScriptRoot $name))
    foreach ($marker in $expected[$name]) {
        if (!$log.Contains($marker)) { throw "観測行が不足している: $name / $marker" }
    }
}

$source = [IO.File]::ReadAllText('crates/synvelis-library/tests/vcs_w06_git.rs')
$canaries = @([regex]::Matches($source, 'const (?:TICKET|URL_SECRET|HOOK_SECRET): &str = "([^"]+)";') |
    ForEach-Object { $_.Groups[1].Value })
if ($canaries.Count -ne 3) { throw 'canary 定義が不足している' }
foreach ($file in Get-ChildItem $PSScriptRoot -File) {
    $body = [IO.File]::ReadAllText($file.FullName)
    foreach ($canary in $canaries) {
        if ($body.Contains($canary)) { throw "証拠に canary が含まれる: $($file.Name)" }
    }
}

[ordered]@{ status = 'in-progress' } | ConvertTo-Json | Set-Content (Join-Path $PSScriptRoot 'audit.json') -Encoding utf8
$documents = @(
    'docs/specs/vcs-w06-integration.md',
    'docs/test-specs/vcs-w06-integration.md',
    'docs/test-specs/vcs-write-fault-matrix.md',
    'evidence/vcs-write/final-matrix/ledger.md'
)
foreach ($document in $documents) {
    if (!(Test-Path -LiteralPath $document)) { throw "文書がない: $document" }
    foreach ($match in [regex]::Matches([IO.File]::ReadAllText($document), '\]\(([^)]+)\)')) {
        $target = $match.Groups[1].Value.Split('#')[0].Split('?')[0]
        if ([string]::IsNullOrWhiteSpace($target) -or $target -match '^(https?://|mailto:)') { continue }
        $base = Split-Path $document
        if (!(Test-Path -LiteralPath (Join-Path $base $target))) { throw "リンクが存在しない: $document -> $target" }
    }
}

& git diff --check
if ($LASTEXITCODE -ne 0) { throw 'diff-check が失敗した' }

[ordered]@{
    sha = $sourceSha
    checked_utc = [DateTimeOffset]::UtcNow.ToString('o')
    command_count = $checks.Count
    command_results = 'Pass'
    source_unchanged = 'Pass'
    case_observations = 'Pass'
    evidence_canary_scan = 'Pass'
    local_links = 'Pass'
    diff_check = 'Pass'
    scope = '最終 matrix のローカル監査。三 OS・GUI-L2・EXT-L3・render attach 実行の Pass を意味しない'
} | ConvertTo-Json | Set-Content (Join-Path $PSScriptRoot 'audit.json') -Encoding utf8
