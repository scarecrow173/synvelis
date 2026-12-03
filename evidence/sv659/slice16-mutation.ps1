$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
if (Test-Path evidence/sv659/slice16-mutant-native.exit) { throw 'Immutable mutation receipts already exist; use fresh receipt names for another run' }
$target = Join-Path (Get-Location) 'crates/synvelis-gateway/src/journal.rs'
& git diff --quiet HEAD -- crates/synvelis-gateway/src/journal.rs
if ($LASTEXITCODE -ne 0) { throw 'Preserve existing journal edits; mutation requires a clean source file' }
$before = [IO.File]::ReadAllBytes($target)
$beforeHash = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash
$needle = 'if seq != next_seq {'
$source = [IO.File]::ReadAllText($target)
if ([regex]::Matches($source, [regex]::Escape($needle)).Count -ne 1) { throw 'Expected one sequence guard' }
$head = (& git rev-parse HEAD)
Set-Content evidence/sv659/slice16-premutation.sha256 $beforeHash
Set-Content evidence/sv659/slice16-premutation-head.txt $head
try {
    [IO.File]::WriteAllText($target, $source.Replace($needle, 'if seq == next_seq {'))
    & git diff -- crates/synvelis-gateway/src/journal.rs > evidence/sv659/slice16-seq-mutation.diff
    $timer = [Diagnostics.Stopwatch]::StartNew()
    & mise run test synvelis-gateway --test formal_journal payload00_classification_and_nonempty_prefix *> evidence/sv659/slice16-mutant-native.txt
    $nativeCode = $LASTEXITCODE
    Set-Content evidence/sv659/slice16-mutant-native.exit $nativeCode
    Set-Content evidence/sv659/slice16-mutant-native.seconds $timer.Elapsed.TotalSeconds
    & pwsh -NoProfile -File evidence/sv659/slice16-kani.ps1 -Name mutant-payload00 -Harness replay_class_payload00_bounded
    $kaniCode = $LASTEXITCODE
} finally {
    [IO.File]::WriteAllBytes($target, $before)
    $after = [IO.File]::ReadAllBytes($target)
    $afterHash = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash
    $equal = [Convert]::ToBase64String($before) -eq [Convert]::ToBase64String($after)
    [ordered]@{ before_sha256 = $beforeHash; after_sha256 = $afterHash; byte_equal = $equal } |
        ConvertTo-Json | Set-Content evidence/sv659/slice16-revert-check.json
    if (!$equal -or $beforeHash -ne $afterHash) { throw 'Byte-for-byte revert failed' }
}
$timer = [Diagnostics.Stopwatch]::StartNew()
& mise run test-formal *> evidence/sv659/slice16-postrevert-test-formal.txt
$postNativeCode = $LASTEXITCODE
Set-Content evidence/sv659/slice16-postrevert-test-formal.exit $postNativeCode
Set-Content evidence/sv659/slice16-postrevert-test-formal.seconds $timer.Elapsed.TotalSeconds
& pwsh -NoProfile -File evidence/sv659/slice16-kani.ps1 -Name postrevert-payload00 -Harness replay_class_payload00_bounded
$postKaniCode = $LASTEXITCODE
$nativeDetected = (Get-Content evidence/sv659/slice16-mutant-native.txt -Raw).Contains('payload00_classification_and_nonempty_prefix ... FAILED')
$kaniDetected = (Get-Content evidence/sv659/slice16-mutant-payload00.txt -Raw).Contains('VERIFICATION:- FAILED')
function Test-KaniReceiptPass([string]$prefix) {
    $raw = Get-Content "$prefix.txt" -Raw
    $receipt = Get-Content "$prefix.txt" | Where-Object { $_.StartsWith('{"lane":"test-formal-kani"') } | Select-Object -Last 1 | ConvertFrom-Json
    return (Get-Content "$prefix.exit") -eq '0' -and $receipt.verdict -eq 'pass' -and $receipt.harnesses_matched -eq 1 -and $raw.Contains('VERIFICATION:- SUCCESSFUL')
}
$baselinePass = Test-KaniReceiptPass 'evidence/sv659/slice16-final-bounded-payload00'
$postKaniPass = Test-KaniReceiptPass 'evidence/sv659/slice16-postrevert-payload00'
$killed = $nativeDetected -and $nativeCode -ne 0 -and $kaniDetected -and $kaniCode -ne 0 -and $baselinePass -and $postNativeCode -eq 0 -and $postKaniPass -and $equal
$record = [ordered]@{
    schema = 'syn.sv659.mutation-run/v1'
    type = 'mutation_run'
    recorded_at = [DateTime]::UtcNow.ToString('o')
    mutation_id = 'M-SV659-GATEWAY-SEQ-CLASSIFICATION-FLIP'
    property_ids = @('GJ-P01')
    head = $head
    branch = 'proof/659-gateway-replay-decomposition'
    environment = @{ native = 'Windows x64'; kani = 'WSL2 Ubuntu x86_64 / Kani 0.68.0 / CBMC 6.11.0' }
    target_tests = @('payload00_classification_and_nonempty_prefix', 'proofs::replay_class_payload00_bounded')
    commands = @{ native_mutant = 'mise run test synvelis-gateway --test formal_journal payload00_classification_and_nonempty_prefix'; native_postrevert = 'mise run test-formal'; kani = 'KANI_PACKAGE=synvelis-gateway KANI_HARNESS=replay_class_payload00_bounded KANI_JOBS=1 mise run test-formal-kani' }
    target_file = 'crates/synvelis-gateway/src/journal.rs'
    mutation_summary = 'production sequence guard seq != next_seq inverted to seq == next_seq'
    mutation_diff_artifact = 'evidence/sv659/slice16-seq-mutation.diff'
    baseline = @{ kani_artifact = 'evidence/sv659/slice16-final-bounded-payload00.txt'; kani_pass = $baselinePass; native_artifact = 'evidence/sv659/slice16-final8-test-formal.txt' }
    mutant = @{ native_exit = $nativeCode; native_detected = $nativeDetected; native_artifact = 'evidence/sv659/slice16-mutant-native.txt'; kani_exit = $kaniCode; kani_detected = $kaniDetected; kani_artifact = 'evidence/sv659/slice16-mutant-payload00.txt' }
    revert = @{ sha256 = $afterHash; byte_equal = $equal; check_artifact = 'evidence/sv659/slice16-revert-check.json'; native_exit = $postNativeCode; native_artifact = 'evidence/sv659/slice16-postrevert-test-formal.txt'; kani_exit = $postKaniCode; kani_artifact = 'evidence/sv659/slice16-postrevert-payload00.txt' }
    verdict = $(if ($killed) { 'killed' } else { 'partial' })
    verdict_reason = 'Only killed when native and bounded proof detect the mutant and both pass after exact restoration; individual outcomes retained.'
}
$record | ConvertTo-Json -Depth 10 | Set-Content evidence/sv659/slice16-mutation.json
$record | ConvertTo-Json -Depth 10 -Compress
