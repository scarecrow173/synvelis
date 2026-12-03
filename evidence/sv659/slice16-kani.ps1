param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$Harness
)
$ErrorActionPreference = 'Stop'
$repoPath = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
Set-Location -LiteralPath $repoPath
$prefix = Join-Path $PSScriptRoot "slice16-$Name"
if (Test-Path -LiteralPath "$prefix.exit") { throw "Evidence already exists: $prefix" }
$repoLinux = (& wsl.exe -d Ubuntu -- wslpath -a $repoPath.Replace('\', '/')).Trim()
$prefixLinux = "$repoLinux/evidence/sv659/slice16-$Name"
$env:KANI_PACKAGE = 'synvelis-gateway'
$env:KANI_HARNESS = $Harness
$env:KANI_JOBS = '1'
$metadata = [ordered]@{
    command = "KANI_PACKAGE=synvelis-gateway KANI_HARNESS=$Harness KANI_JOBS=1 mise run test-formal-kani"
    started_utc = [DateTime]::UtcNow.ToString('o')
    head = (& git rev-parse HEAD)
    source_sha256 = (Get-FileHash crates/synvelis-gateway/src/journal.rs -Algorithm SHA256).Hash
    harness_sha256 = (Get-FileHash crates/synvelis-gateway/tests/formal_journal/main.rs -Algorithm SHA256).Hash
    environment = 'Windows x64 -> WSL2 Ubuntu; canonical runner owns target directory'
    timeout = 'external SIGTERM after 300 sampled seconds per CBMC process; compile time excluded'
    peak_memory = '1 second sampled process tree RSS; not exact peak or unique physical memory'
}
$metadata | ConvertTo-Json | Set-Content -LiteralPath "$prefix.metadata.json"
$watcher = Start-Process -FilePath wsl.exe -WindowStyle Hidden -PassThru -ArgumentList @(
    '-d', 'Ubuntu', '--', 'python3',
    "$repoLinux/evidence/sv659/slice16-watch.py", $repoLinux,
    "$prefixLinux.process.jsonl", "$prefixLinux.exit"
)
$timer = [Diagnostics.Stopwatch]::StartNew()
try {
    & mise run test-formal-kani *> "$prefix.txt"
    $code = $LASTEXITCODE
} finally {
    $timer.Stop()
    if ($null -eq $code) { $code = -1 }
    Set-Content -LiteralPath "$prefix.exit" $code
    Set-Content -LiteralPath "$prefix.seconds" $timer.Elapsed.TotalSeconds
}
$watcher.WaitForExit(15000) | Out-Null
Get-Content -LiteralPath "$prefix.txt" -Tail 8
exit $code
