# Build the development preview locally. Never touches the installed app.
param([switch]$RebuildSDL)
$ErrorActionPreference = 'Stop'
function Invoke-Checked([string]$Command, [string[]]$Arguments) {
    & $Command @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Command exited with code $LASTEXITCODE." }
}
$oldTarget = $env:CARGO_TARGET_DIR
$oldSDL = $env:SISR_TEST_SDL3_PATH
Push-Location "$PSScriptRoot/.."
try {
    $out = (New-Item -ItemType Directory -Force dist/rust-next).FullName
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
    $env:SISR_TEST_SDL3_PATH = Join-Path $out 'SDL3.dll'
    & ./rust/bridge/build.ps1 -Test -OutDir $out
    cargo test --locked --release --manifest-path rust/Cargo.toml
    if ($LASTEXITCODE) { throw 'Rust tests failed' }
    cargo build --locked --release --manifest-path rust/Cargo.toml
    if ($LASTEXITCODE) { throw 'Editor build failed' }
    Copy-Item -LiteralPath rust/target/release/padrelay.exe -Destination "$out/PadRelay-Next.exe"
    Copy-Item LICENSE.txt,NOTICE.md -Destination $out
    Write-Host "Ready at $out/PadRelay-Next.exe"
} finally {
    Pop-Location
    $env:CARGO_TARGET_DIR = $oldTarget
    $env:SISR_TEST_SDL3_PATH = $oldSDL
}
