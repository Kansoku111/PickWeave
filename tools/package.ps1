# Make a local, portable prototype zip. No installer or VST search path changes.
[CmdletBinding()]
param([string]$Validator)
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    ./tools/build.ps1 -Validator $Validator
    cargo test --locked --test host load_bundle -- --ignored
    if ($LASTEXITCODE) { throw 'Bundle smoke test failed' }
    cargo test --locked --features sidechain --test host load_bundle -- --ignored
    if ($LASTEXITCODE) { throw 'Sidechain smoke test failed' }
    cargo run --locked --profile test --example screen
    if ($LASTEXITCODE) { throw 'Screen render failed' }
    python -X utf8 tools/notices.py
    if ($LASTEXITCODE) { throw 'Licence check failed' }
    $v = (cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json).packages[0].version
    $dir = New-Item -ItemType Directory -Path '試作版' -Force
    $zip = Join-Path $dir.FullName "PickWeave-$v-win-x64.zip"
    Compress-Archive -Path 'target/bundle/PickWeave.vst3','target/bundle/PickWeaveSC.vst3','使い方.txt','LICENSE','licenses/THIRD_PARTY_NOTICES.txt' -DestinationPath $zip -Force
    foreach ($suffix in '.png','-Guard-0-vs-62.wav','-Weak-vs-Leak.wav') {
        Copy-Item -LiteralPath "work/PickWeave$suffix" -Destination (Join-Path $dir.FullName "PickWeave-$v$suffix") -Force
    }
    Get-FileHash -Algorithm SHA256 $zip
} finally { Pop-Location }
