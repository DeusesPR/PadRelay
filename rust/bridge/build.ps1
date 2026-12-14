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
    [switch]$Race,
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

$scratch = (New-Item -ItemType Directory -Force (Join-Path $repoRoot 'rust\target')).FullName
if ((Get-Item -LiteralPath $scratch -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
    throw 'Choose a regular build directory for the optional bridge.'
}
$leaf = "padrelay-bridge-" + [guid]::NewGuid()
$work = Join-Path $scratch $leaf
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

    # Compile pinned upstream sources with a private module copy. Never edit
    # the module cache or change the backend used by the installed app.
    $mod = & $goPath list -m -f '{{.Dir}}' github.com/Alia5/VIIPER
    if (!$mod) {
        & $goPath mod download github.com/Alia5/VIIPER
        $mod = & $goPath list -m -f '{{.Dir}}' github.com/Alia5/VIIPER
    }
    if (!$mod) { throw 'Missing VIIPER sources.' }
    $copy = Join-Path $work 'viiper'
    New-Item -ItemType Directory -Path $work | Out-Null
    Copy-Item -LiteralPath $mod -Destination $copy -Recurse
    & git -C $copy -c core.autocrlf=false apply --no-index --whitespace=error "$PSScriptRoot/viiper-lifecycle.patch"
    if ($LASTEXITCODE) { throw 'VIIPER lifecycle patch failed.' }
    $modfile = Join-Path $work 'bridge.mod'
    Copy-Item go.mod $modfile
    Copy-Item go.sum (Join-Path $work 'bridge.sum')
    # Go records replace directives verbatim in the DLL even with -trimpath.
    & $goPath mod edit "-modfile=$modfile" "-replace=github.com/Alia5/VIIPER=../target/$leaf/viiper"
    if ($LASTEXITCODE) { throw 'Could not stage VIIPER module.' }
    if ($Test -or $Race) {
        $flags = @()
        if ($Race) { $flags += '-race' }
        & $goPath test -tags=padrelay_usb "-modfile=$modfile" @flags -count=1 -v ./...
        if ($LASTEXITCODE -ne 0) { throw "go test failed with exit code $LASTEXITCODE." }
    }

    & $goPath build -tags=padrelay_usb "-modfile=$modfile" -buildmode=c-shared -trimpath -ldflags '-s -w' -o $dllPath .
    if ($LASTEXITCODE -ne 0) { throw "go build failed with exit code $LASTEXITCODE." }

    Write-Host "Built $dllPath"
} finally {
    $env:PATH = $prevPath
    $env:CGO_ENABLED = $prevCgo
    $env:CC = $prevCc
    $env:GOOS = $prevGoos
    $env:GOARCH = $prevGoarch
    Pop-Location
    if ((Test-Path -LiteralPath $work) -and
        (Resolve-Path -LiteralPath $work).Path -eq [IO.Path]::GetFullPath($work) -and
        !((Get-Item -LiteralPath $work -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -and (Split-Path -Leaf $work) -match '^padrelay-bridge-[0-9a-f-]{36}$' -and
        (Resolve-Path -LiteralPath (Split-Path -Parent $work)).Path -eq $scratch) {
        Remove-Item -LiteralPath $work -Recurse -Force
    }
}
