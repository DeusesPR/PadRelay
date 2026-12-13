param(
    [string]$Compiler = 'x86_64-w64-mingw32-clang'
)

# Validate installer/patches/triton-reconnect.patch against fresh untracked copies
# of deps/SDL and run host C regression tests against the real patched driver.
$ErrorActionPreference = 'Stop'

$repoRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
$patchPath = Join-Path $repoRoot 'installer\patches\triton-reconnect.patch'
$testSource = Join-Path $PSScriptRoot 'triton_reconnect_test.c'
$sdlRoot = Join-Path $repoRoot 'deps\SDL'
$tritonWorktree = Join-Path $sdlRoot 'src\joystick\hidapi\SDL_hidapi_steam_triton.c'
$steamDir = Join-Path $sdlRoot 'src\joystick\hidapi\steam'

if (!(Test-Path -LiteralPath $patchPath -PathType Leaf)) {
    throw "Missing patch file: $patchPath"
}
if (!(Test-Path -LiteralPath $tritonWorktree -PathType Leaf)) {
    throw "Missing SDL source file: $tritonWorktree"
}

# Verify patch is UTF-8 without BOM and LF-only.
$patchBytes = [IO.File]::ReadAllBytes($patchPath)
if ($patchBytes.Length -eq 0) {
    throw 'Patch file is empty.'
}
if ($patchBytes.Length -ge 3 -and $patchBytes[0] -eq 0xEF -and $patchBytes[1] -eq 0xBB -and $patchBytes[2] -eq 0xBF) {
    throw 'Patch file must not have a UTF-8 BOM.'
}
foreach ($b in $patchBytes) {
    if ($b -eq 13) {
        throw 'Patch file must use LF line endings only.'
    }
}
$utf8Strict = New-Object System.Text.UTF8Encoding($false, $true)
[void]$utf8Strict.GetString($patchBytes)

function Invoke-GitApplyInUntrackedCopy([string]$CopyRoot, [string]$PatchFile) {
    $previous = $env:GIT_CEILING_DIRECTORIES
    try {
        $env:GIT_CEILING_DIRECTORIES = Split-Path -Parent $CopyRoot
        & git -C $CopyRoot apply --no-index $PatchFile
        if ($LASTEXITCODE) { throw "Failed to apply $PatchFile" }
    } finally { $env:GIT_CEILING_DIRECTORIES = $previous }
}

$scratchBase = (New-Item -ItemType Directory -Path (Join-Path $repoRoot 'dist\dev\triton-work') -Force).FullName
$workRoot = Join-Path $scratchBase ('run-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $workRoot -Force | Out-Null

try {
    # Also work in the extracted source ZIP, where deps/SDL has no .git.
    $lfCopy = Join-Path $workRoot 'lf-copy'
    $lfTarget = Join-Path $lfCopy 'src\joystick\hidapi\SDL_hidapi_steam_triton.c'
    New-Item -ItemType Directory -Path (Split-Path -Parent $lfTarget) -Force | Out-Null

    $source = [IO.File]::ReadAllText($tritonWorktree)
    [IO.File]::WriteAllText($lfTarget, $source.Replace("`r`n","`n"), [Text.UTF8Encoding]::new($false))
    $origHash = (Get-FileHash -LiteralPath $lfTarget -Algorithm SHA256).Hash
    Invoke-GitApplyInUntrackedCopy $lfCopy $patchPath
    $patchedHash = (Get-FileHash -LiteralPath $lfTarget -Algorithm SHA256).Hash
    if ($patchedHash -eq $origHash) {
        throw 'Patch did not modify LF copy.'
    }
    Write-Host 'PASS: git apply against fresh untracked LF copy'

    # 2. Also verify git apply against a fresh untracked working-tree copy (CRLF on Windows).
    $wtCopy = Join-Path $workRoot 'wt-copy'
    $wtTarget = Join-Path $wtCopy 'src\joystick\hidapi\SDL_hidapi_steam_triton.c'
    New-Item -ItemType Directory -Path (Split-Path -Parent $wtTarget) -Force | Out-Null
    Copy-Item -LiteralPath $tritonWorktree -Destination $wtTarget -Force
    $wtOrigHash = (Get-FileHash -LiteralPath $wtTarget -Algorithm SHA256).Hash
    Invoke-GitApplyInUntrackedCopy $wtCopy $patchPath
    $wtPatchedHash = (Get-FileHash -LiteralPath $wtTarget -Algorithm SHA256).Hash
    if ($wtPatchedHash -eq $wtOrigHash) {
        throw 'Patch did not modify working-tree copy.'
    }
    Write-Host 'PASS: git apply against fresh untracked working-tree copy'

    # 3. Stage real Valve steam protocol headers and empty SDL shim headers for the host test.
    $destSteam = Join-Path $lfCopy 'src\joystick\hidapi\steam'
    New-Item -ItemType Directory -Path $destSteam -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $steamDir 'controller_constants.h') -Destination $destSteam -Force
    Copy-Item -LiteralPath (Join-Path $steamDir 'controller_structs.h') -Destination $destSteam -Force

    $shimInc = Join-Path $workRoot 'shims'
    New-Item -ItemType Directory -Path $shimInc -Force | Out-Null
    Set-Content -LiteralPath (Join-Path $shimInc 'SDL_internal.h') -Value '/* provided by test harness */' -Encoding ASCII
    Set-Content -LiteralPath (Join-Path $lfCopy 'src\joystick\SDL_sysjoystick.h') -Value '/* provided by test harness */' -Encoding ASCII
    Set-Content -LiteralPath (Join-Path $lfCopy 'src\joystick\hidapi\SDL_hidapijoystick_c.h') -Value '/* provided by test harness */' -Encoding ASCII

    # 4. Compile and run the host C regression suite against the real patched driver.
    $exePath = Join-Path $workRoot 'triton_reconnect_test.exe'
    $compileArgs = @(
        '-std=c11',
        '-Wall',
        '-Wextra',
        '-Werror',
        '-Wno-unused-function',
        '-Wno-unused-parameter',
        '-Wno-sign-compare',
        '-I', $shimInc,
        '-I', (Join-Path $lfCopy 'src\joystick\hidapi'),
        $testSource,
        '-o', $exePath
    )
    & $Compiler @compileArgs
    if ($LASTEXITCODE -ne 0) {
        throw "Compiler '$Compiler' exited with code $LASTEXITCODE."
    }

    & $exePath
    if ($LASTEXITCODE -ne 0) {
        throw "triton_reconnect_test.exe failed with exit code $LASTEXITCODE."
    }
} finally {
    $item = Get-Item -LiteralPath $workRoot -Force
    if ($item.Parent.FullName -eq $scratchBase -and $item.Name -match '^run-[0-9a-f]{32}$' -and
        !$item.LinkType -and (Resolve-Path -LiteralPath $workRoot).Path -eq $workRoot -and
        !(Get-ChildItem -LiteralPath $workRoot -Recurse -Force -Attributes ReparsePoint)) {
        Remove-Item -LiteralPath $workRoot -Recurse -Force
    }
}
