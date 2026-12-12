$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
Set-Location -LiteralPath $repoRoot

$checks = @(Get-Content (Join-Path $PSScriptRoot 'checks.json') -Raw | ConvertFrom-Json)
if ($checks.Count -ne 10) { throw "検証記録数が不足している: $($checks.Count)" }
$sourceSha = $checks[0].sha
if (@($checks | Where-Object { $_.sha -ne $sourceSha }).Count) { throw '検証 SHA が混在している' }
foreach ($check in $checks) {
    $logPath = Join-Path $PSScriptRoot $check.log
    if (!(Test-Path -LiteralPath $logPath)) { throw "ログがない: $($check.log)" }
    if ($check.log -eq 'fmt.log') {
        # Windows の workspace 全体 fmt はコマンド長制限 (os error 206) で
        # 環境依存に失敗し得る。exit 1 + os error 206 のみ許容し、
        # package-scoped fmt (fmt-package) を補助証拠とする。
        if ($check.exit_code -ne 0) {
            $fmtLog = [IO.File]::ReadAllText($logPath)
            if ($check.exit_code -ne 1 -or $fmtLog -notmatch 'os error 206') {
                throw "検証コマンドが失敗している: $($check.command)"
            }
        }
        continue
    }
    if ($check.exit_code -ne 0) { throw "検証コマンドが失敗している: $($check.command)" }
}

& git diff --exit-code $sourceSha -- crates Cargo.toml Cargo.lock mise.toml
if ($LASTEXITCODE -ne 0) { throw '検証対象のコードまたは依存設定が変わっている' }

$expected = @{
    'torn-write.log' = @(
        '6 passed; 0 failed; 0 ignored',
        'VCSW-FAULT-04-TORN-JOURNAL-TEMP ',
        'VCSW-FAULT-04-TORN-JOURNAL-RECORD ',
        'VCSW-FAULT-04-TORN-JOURNAL-FOREIGN ',
        'VCSW-FAULT-04-TORN-BUNDLE-LEFTOVERS ',
        'VCSW-FAULT-04-TORN-BUNDLE-HEAD ',
        'VCSW-FAULT-04-TORN-BUNDLE-SNAPSHOT '
    )
    'merge-faults.log' = @('5 passed; 0 failed; 0 ignored')
    'process-recovery.log' = @('1 passed; 0 failed; 0 ignored', 'VCSW-FAULT-04-process ')
    'real-fs.log' = @('3 passed; 0 failed; 0 ignored', 'CASE=SV84-REAL-01', 'CASE=SV84-REAL-02', 'CASE=SV84-REAL-03')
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
    'docs/test-specs/vcs-w06-integration.md',
    'docs/test-specs/vcs-write-fault-matrix.md',
    'evidence/vcs-write/torn-write/ledger.md'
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
    scope = 'torn write slice のローカル監査。真の電源断・OS-level publish 中断・3OS・GUI-L2・EXT-L3 の Pass を意味しない'
} | ConvertTo-Json | Set-Content (Join-Path $PSScriptRoot 'audit.json') -Encoding utf8
