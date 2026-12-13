# Build both local Windows x64 bundles. Does not modify the host search path.
[CmdletBinding()]
param([string]$Validator)
$ErrorActionPreference='Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') { throw 'Use x64 PowerShell.' }
    $root = (cargo metadata --format-version 1 --no-deps --locked | ConvertFrom-Json).target_directory
    foreach ($name in 'PickWeave', 'PickWeaveSC') {
        $options = @()
        if ($name -eq 'PickWeaveSC') { $options = @('--features','sidechain') }
        cargo build --locked --release --lib --target x86_64-pc-windows-msvc @options
        if ($LASTEXITCODE) {throw "Build failed: $name"}
        $bundle = Join-Path $root "bundle/$name.vst3"
        $bin = Join-Path $bundle "Contents/x86_64-win/$name.vst3"
        New-Item -Path (Split-Path $bin) -ItemType Directory -Force | Out-Null
        Copy-Item -LiteralPath (Join-Path $root 'x86_64-pc-windows-msvc/release/pickweave.dll') -Destination $bin -Force
        Write-Output $bundle
        if ($Validator) {
            & $Validator $bundle
            if ($LASTEXITCODE) {throw "Validator failed: $name"}
        }
    }
} finally {Pop-Location}
