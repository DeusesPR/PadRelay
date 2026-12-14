<#
.SYNOPSIS
Builds the optional PadRelayBridge.dll (GPL-3.0-or-later) Go c-shared Windows Xbox output adapter.

.DESCRIPTION
Compiles the nested Go module in rust/bridge into PadRelayBridge.dll using Go and LLVM-MinGW.
Never installs, starts, or modifies any Windows driver or system component.
#>
[CmdletBinding()]
param(
    [string]$OutDir = (Join-Path $PSScriptRoot 'out'),
    [string]$GoExe = '',
    [string]$CcExe = '',
    [switch]$Test
)

$ErrorActionPreference = 'Stop'

function Resolve-Tool([string]$Explicit, [string[]]$Names, [string[]]$FallbackDirs) {
    if ($Explicit) {
        if (!(Test-Path -LiteralPath $Explicit)) {
            throw "Specified tool not found: $Explicit"
        }
        return (Resolve-Path -LiteralPath $Explicit).Path
    }
    foreach ($name in $Names) {
        $cmd = Get-Command $name -ErrorAction SilentlyContinue
        if ($cmd) { return $cmd.Source }
    }
    foreach ($dir in $FallbackDirs) {
        if (!$dir -or !(Test-Path -LiteralPath $dir)) { continue }
        foreach ($name in $Names) {
            $candidate = Join-Path $dir $name
            if (Test-Path -LiteralPath $candidate) {
                return (Resolve-Path -LiteralPath $candidate).Path
            }
        }
    }
    throw "Required tool not found (tried: $($Names -join ', '))."
}

$repoRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
$toolchainRoot = Join-Path (Split-Path -Parent $repoRoot) '.toolchain'

$goFallbacks = @()
$ccFallbacks = @()
if (Test-Path -LiteralPath $toolchainRoot) {
    $goFallbacks += (Join-Path $toolchainRoot 'go\bin')
    $llvmDirs = Get-ChildItem -LiteralPath $toolchainRoot -Directory -Filter 'llvm-mingw*' -ErrorAction SilentlyContinue |
        Sort-Object Name -Descending
    foreach ($d in $llvmDirs) {
        $ccFallbacks += (Join-Path $d.FullName 'bin')
    }
}

$goPath = Resolve-Tool $GoExe @('go.exe', 'go') $goFallbacks
$ccPath = Resolve-Tool $CcExe @('x86_64-w64-mingw32-clang.exe', 'x86_64-w64-mingw32-gcc.exe', 'gcc.exe') $ccFallbacks

$goDir = Split-Path -Parent $goPath
$ccDir = Split-Path -Parent $ccPath
$ccLeaf = Split-Path -Leaf $ccPath

$outItem = New-Item -ItemType Directory -Path $OutDir -Force
if ($outItem.Attributes -band [IO.FileAttributes]::ReparsePoint) {
    throw "Refusing to write build artifacts into a reparse point: $OutDir"
}
$dllPath = Join-Path $outItem.FullName 'PadRelayBridge.dll'

Push-Location -LiteralPath $PSScriptRoot
$prevPath = $env:PATH
$prevCgo = $env:CGO_ENABLED
$prevCc = $env:CC
$prevGoos = $env:GOOS
$prevGoarch = $env:GOARCH
try {
    $env:PATH = "$goDir;$ccDir;$prevPath"
    $env:CGO_ENABLED = '1'
    # Use the executable basename so Go's cgo does not split paths containing spaces.
    $env:CC = $ccLeaf
    $env:GOOS = 'windows'
    $env:GOARCH = 'amd64'

    if ($Test) {
        & $goPath test -count=1 -v ./...
        if ($LASTEXITCODE -ne 0) { throw "go test failed with exit code $LASTEXITCODE." }
    }

    & $goPath build -buildmode=c-shared -trimpath -ldflags '-s -w' -o $dllPath .
    if ($LASTEXITCODE -ne 0) { throw "go build failed with exit code $LASTEXITCODE." }

    Write-Host "Built $dllPath"
} finally {
    $env:PATH = $prevPath
    $env:CGO_ENABLED = $prevCgo
    $env:CC = $prevCc
    $env:GOOS = $prevGoos
    $env:GOARCH = $prevGoarch
    Pop-Location
}
