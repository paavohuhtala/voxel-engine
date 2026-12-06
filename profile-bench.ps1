# Runs the benchmark under Superluminal and writes the capture and report to bench-results/captures.
# Capturing requires an elevated (Administrator) prompt.
param(
    [string]$Name = "standard"
)

$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

cargo build --profile profiling --features superluminal --bin game
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$outDir = Join-Path $PSScriptRoot "bench-results\captures"
New-Item -ItemType Directory -Force $outDir | Out-Null

& "C:\Program Files\Superluminal\Performance\SuperluminalCmd.exe" run windows `
    --resolve `
    --working-dir $PSScriptRoot `
    --capture-path (Join-Path $outDir "$Name.etl") `
    --allow-overwrite `
    --env-var RUST_LOG=warn `
    (Join-Path $PSScriptRoot "target\profiling\game.exe") `
    --bench --bench-out (Join-Path $outDir "$Name.json")
exit $LASTEXITCODE
