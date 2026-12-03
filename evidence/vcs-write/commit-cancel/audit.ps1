$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
Set-Location -LiteralPath $repoRoot
$checks = @(Get-Content (Join-Path $PSScriptRoot 'checks.json') -Raw | ConvertFrom-Json)
if ($checks.Count -ne 8) { throw '検証コマンドの記録が不足している' }
$sourceSha = $checks[0].sha
if (@($checks | Where-Object { $_.sha -ne $sourceSha }).Count) { throw '検証 SHA が混在している' }
& git diff --exit-code $sourceSha -- crates/synvelis-library/tests/vcs_w06_git.rs
if ($LASTEXITCODE -ne 0) { throw '検証後にテストコードが変わっている' }

$source = Get-Content crates/synvelis-library/tests/vcs_w06_git.rs -Raw
$canaries = @([regex]::Matches($source, 'const (?:TICKET|URL_SECRET|HOOK_SECRET): &str = "([^"]+)";') |
    ForEach-Object { $_.Groups[1].Value })
if ($canaries.Count -ne 3) { throw 'canary 定義を取得できない' }
foreach ($file in Get-ChildItem evidence/vcs-write -Recurse -File) {
    $body = [IO.File]::ReadAllText($file.FullName)
    foreach ($canary in $canaries) {
        if ($body.Contains($canary)) { throw "証拠に canary が含まれる: $($file.Name)" }
    }
}

$log = Get-Content (Join-Path $PSScriptRoot 'vcs-write.log')
$pre = @($log | Where-Object { $_ -like 'VCSW-FAULT-03-pre *' })
$post = @($log | Where-Object { $_ -like 'VCSW-FAULT-03-post *' })
if ($pre.Count -ne 6 -or $post.Count -ne 2) { throw '追加した 8 入力の観測行が不足している' }

$documents = @(
    'docs/specs/vcs-write-fault-matrix.md',
    'docs/designs/vcs-write-fault-matrix.md',
    'docs/test-specs/vcs-write-fault-matrix.md',
    'evidence/vcs-write/ledger.md',
    'evidence/vcs-write/commit-cancel/ledger.md'
)
foreach ($document in $documents) {
    foreach ($match in [regex]::Matches([IO.File]::ReadAllText($document), '\]\(([^)]+)\)')) {
        $target = $match.Groups[1].Value
        if ($target -match '^(https?://|#)') { continue }
        $target = $target.Split('#')[0]
        if (!(Test-Path -LiteralPath (Join-Path (Split-Path $document) $target))) {
            throw "ローカルリンクが存在しない: $document -> $target"
        }
    }
}
& git diff --check
if ($LASTEXITCODE -ne 0) { throw 'diff-check が失敗した' }
[ordered]@{
    sha = $sourceSha
    checked_utc = [DateTimeOffset]::UtcNow.ToString('o')
    source_unchanged = 'Pass'
    evidence_canary_scan = 'Pass'
    canary_count = $canaries.Count
    prepublication_observations = $pre.Count
    postpublication_observations = $post.Count
    local_links = 'Pass'
    diff_check = 'Pass'
} | ConvertTo-Json | Set-Content (Join-Path $PSScriptRoot 'audit.json') -Encoding utf8
