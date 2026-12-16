# Build the development preview locally. Never touches the installed app.
param([switch]$RebuildSDL, [switch]$LegacyBridge)
$ErrorActionPreference = 'Stop'
function Invoke-Checked([string]$Command, [string[]]$Arguments) {
    & $Command @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Command exited with code $LASTEXITCODE." }
}
# Compiler-generated locations in panic messages include the absolute registry
# path by default. Preserve existing flags and paths with spaces as single args.
function Set-PackagePaths {
    $flags = @()
    if ($env:CARGO_ENCODED_RUSTFLAGS) {
        $flags += $env:CARGO_ENCODED_RUSTFLAGS -split [char]31
    } elseif ($env:RUSTFLAGS) {
        $flags += $env:RUSTFLAGS -split '\s+' | Where-Object { $_ }
    }
    $homePath = [Environment]::GetFolderPath('UserProfile')
    $registry = if ($env:CARGO_HOME) { [IO.Path]::GetFullPath($env:CARGO_HOME) } else { Join-Path $homePath '.cargo' }
    $flags += "--remap-path-prefix=$homePath=home"
    $flags += "--remap-path-prefix=$registry=cargo"
    $flags += "--remap-path-prefix=$((Get-Location).Path)=padrelay"
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
}
$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
$oldTarget = $env:CARGO_TARGET_DIR
$oldSDL = $env:PADRELAY_CHECK_SDL3_PATH
$oldRevision = $env:PADRELAY_BUILD_REVISION
Push-Location "$PSScriptRoot/.."
try {
    $folder = if ($LegacyBridge) { 'dist/rust-next-bridge' } else { 'dist/rust-next' }
    $out = (New-Item -ItemType Directory -Force $folder).FullName
    Set-PackagePaths
    $env:PADRELAY_BUILD_REVISION = $null
    if ((Test-Path -LiteralPath .git) -and (Get-Command git -ErrorAction SilentlyContinue)) {
        $env:PADRELAY_BUILD_REVISION = git rev-parse --verify HEAD
    }
    $env:CARGO_TARGET_DIR = Join-Path $PSScriptRoot 'target/package'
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
    Copy-Item -LiteralPath rust/target/package/release/padrelay.exe -Destination "$out/PadRelay-Next.exe"
    Copy-Item -LiteralPath rust/target/package/release/padrelay-cli.exe -Destination "$out/PadRelay-Next-CLI.exe"
    Copy-Item LICENSE.txt,NOTICE.md -Destination $out
    Write-Host "Ready at $out/PadRelay-Next.exe"
} finally {
    Pop-Location
    $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    $env:CARGO_TARGET_DIR = $oldTarget
    $env:PADRELAY_CHECK_SDL3_PATH = $oldSDL
    $env:PADRELAY_BUILD_REVISION = $oldRevision
}
