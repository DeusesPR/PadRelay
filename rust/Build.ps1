# Build the development preview locally. Never touches the installed app.
param([switch]$RebuildSDL, [switch]$LegacyBridge)
$ErrorActionPreference = 'Stop'
function Invoke-Checked([string]$Command, [string[]]$Arguments) {
    & $Command @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Command exited with code $LASTEXITCODE." }
}
$oldTarget = $env:CARGO_TARGET_DIR
$oldSDL = $env:PADRELAY_CHECK_SDL3_PATH
Push-Location "$PSScriptRoot/.."
try {
    $folder = if ($LegacyBridge) { 'dist/rust-next-bridge' } else { 'dist/rust-next' }
    $out = (New-Item -ItemType Directory -Force $folder).FullName
    $env:CARGO_TARGET_DIR = Join-Path $PSScriptRoot 'target'
    if ($RebuildSDL -or !(Test-Path -LiteralPath deps/SDL/build/lib/SDL3.dll)) {
        . ./installer/Build-SDL.ps1
        $oldCC = $env:CC
        try {
            $env:CC = 'x86_64-w64-mingw32-clang'
            Build-SDL -Stage $out
        } finally {
            $env:CC = $oldCC
        }
    } else {
        Copy-Item -LiteralPath deps/SDL/build/lib/SDL3.dll -Destination $out
    }
    $env:PADRELAY_CHECK_SDL3_PATH = Join-Path $out 'SDL3.dll'
    $options = @('--locked', '--release', '--manifest-path', 'rust/Cargo.toml')
    if ($LegacyBridge) {
        & ./rust/bridge/build.ps1 -Test -OutDir $out
        $options += @('--features', 'legacy-bridge')
    }
    Invoke-Checked cargo (@('test') + $options)
    Invoke-Checked cargo (@('build') + $options)
    Copy-Item -LiteralPath rust/target/release/padrelay.exe -Destination "$out/PadRelay-Next.exe"
    Copy-Item LICENSE.txt,NOTICE.md -Destination $out
    Write-Host "Ready at $out/PadRelay-Next.exe"
} finally {
    Pop-Location
    $env:CARGO_TARGET_DIR = $oldTarget
    $env:PADRELAY_CHECK_SDL3_PATH = $oldSDL
}
