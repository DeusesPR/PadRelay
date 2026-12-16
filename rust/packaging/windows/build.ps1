# Build the separate per-user Windows x64 Inno Setup preview installer for PadRelay.
# Offline only: never executes the installer, touches user profile data, or downloads drivers.
param(
    [string]$Iscc,
    [string]$InputDir,
    [string]$OutDir,
    [switch]$VerifyFiles,
    [string]$Version = '2.0.0-rc.2'
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$packagingDir = $PSScriptRoot
$repoRoot = (Resolve-Path -LiteralPath (Join-Path $packagingDir '..\..\..')).Path

if ($Version -notmatch '^(\d+\.\d+\.\d+)(?:-[0-9A-Za-z.-]+)?$') {
    throw "Invalid version '$Version'. Expected semantic version such as '2.0.0-rc.2'."
}
$numericVersion = "$($Matches[1]).0"

function Resolve-IsccPath([string]$Requested, [string]$RepoRootPath) {
    if ($Requested) {
        if (Test-Path -LiteralPath $Requested -PathType Leaf) {
            return (Resolve-Path -LiteralPath $Requested).Path
        }
        $cmd = Get-Command -Name $Requested -ErrorAction SilentlyContinue
        if ($cmd) {
            return $cmd.Source
        }
        throw "ISCC compiler not found at '$Requested'."
    }

    $localToolchain = Join-Path (Split-Path -Parent $RepoRootPath) '.toolchain\inno\ISCC.exe'
    if (Test-Path -LiteralPath $localToolchain -PathType Leaf) {
        return (Resolve-Path -LiteralPath $localToolchain).Path
    }

    $onPath = Get-Command -Name 'ISCC.exe' -ErrorAction SilentlyContinue
    if ($onPath) {
        return $onPath.Source
    }

    throw "ISCC.exe not found. Pass -Iscc <path> or place Inno Setup at '$localToolchain'."
}

function Assert-RegularDirectory([string]$Path, [string]$Label) {
    $item = Get-Item -LiteralPath $Path -Force
    if (-not $item.PSIsContainer) {
        throw "$Label is not a directory: $Path"
    }
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "$Label must be a regular directory (not a symlink or junction): $Path"
    }
}

function Assert-PeX64([string]$Path) {
    $stream = [IO.File]::OpenRead($Path)
    try {
        $reader = New-Object IO.BinaryReader($stream)
        if ($stream.Length -lt 0x40) {
            throw "File is too small to be a valid PE binary: $Path"
        }
        $mz = $reader.ReadUInt16()
        if ($mz -ne 0x5A4D) {
            throw "Missing MZ header in PE binary: $Path"
        }
        $stream.Seek(0x3C, [IO.SeekOrigin]::Begin) | Out-Null
        $peOffset = $reader.ReadInt32()
        if ($peOffset -lt 0 -or ($peOffset + 6) -gt $stream.Length) {
            throw "Invalid PE header offset in binary: $Path"
        }
        $stream.Seek($peOffset, [IO.SeekOrigin]::Begin) | Out-Null
        $peSig = $reader.ReadUInt32()
        if ($peSig -ne 0x00004550) {
            throw "Missing PE signature in binary: $Path"
        }
        $machine = $reader.ReadUInt16()
        if ($machine -ne 0x8664) {
            throw ("Expected x64 PE machine 0x8664 in '{0}', found 0x{1:X4}." -f $Path, $machine)
        }
    } finally {
        $stream.Dispose()
    }
}

function Copy-LicenseFiles([string]$SourceDir, [string]$TargetDir) {
    $files = @(Get-ChildItem -LiteralPath $SourceDir -File | Where-Object {
        $_.Name -match '^(LICEN[CS]E|COPYING|NOTICE|AUTHORS|COPYRIGHT|OFL|PATENTS)([.-]|$)'
    })
    if (-not $files.Count) {
        throw "No license files found in $SourceDir."
    }
    New-Item -ItemType Directory -Path $TargetDir -Force | Out-Null
    $files | Copy-Item -Destination $TargetDir -Force
}

function Stage-SdlLicenses([string]$RepoRootPath, [string]$LicenseRoot) {
    $sdlTarget = Join-Path $LicenseRoot 'SDL3'
    $sdlSource = Join-Path $RepoRootPath 'deps\SDL'
    $fallbackSdl = Join-Path $RepoRootPath 'dist\runtime-licenses\SDL3'

    if (Test-Path -LiteralPath (Join-Path $sdlSource 'LICENSE.txt') -PathType Leaf) {
        Copy-LicenseFiles $sdlSource $sdlTarget
        Copy-LicenseFiles (Join-Path $sdlSource 'src\video\yuv2rgb') (Join-Path $sdlTarget 'yuv2rgb')
        Copy-LicenseFiles (Join-Path $sdlSource 'src\hidapi') (Join-Path $sdlTarget 'hidapi')

        foreach ($component in @(
            @{ Name = 'GameInput'; Source = 'core\windows\gameinput\gameinput.cpp'; First = 0; Last = 20 },
            @{ Name = 'OpenVR';    Source = 'video\openvr\openvr_capi.h';           First = 0; Last = 28 },
            @{ Name = 'Khronos';   Source = 'video\khronos\KHR\khrplatform.h';      First = 3; Last = 24 },
            @{ Name = 'Mesa';      Source = '..\include\SDL3\SDL_opengl.h';         First = 39; Last = 62 },
            @{ Name = 'fdlibm';    Source = 'libm\s_atan.c';                        First = 1; Last = 10 },
            @{ Name = 'stb_image'; Source = 'video\stb_image.h';                    First = 8229; Last = 8269 },
            @{ Name = 'miniz';     Source = 'video\miniz.h';                        First = 5073; Last = 5098 }
        )) {
            $srcPath = Join-Path (Join-Path $sdlSource 'src') $component.Source
            $lines = @(Get-Content -LiteralPath $srcPath -Encoding UTF8 -TotalCount ($component.Last + 1))
            if ($lines.Count -le $component.Last) {
                throw "Missing SDL3 embedded notice in $srcPath."
            }
            $lines[$component.First..$component.Last] |
                Set-Content -LiteralPath (Join-Path $sdlTarget "$($component.Name).txt") -Encoding UTF8
        }
        return
    }

    if (Test-Path -LiteralPath $fallbackSdl -PathType Container) {
        New-Item -ItemType Directory -Path $sdlTarget -Force | Out-Null
        Copy-Item -Path (Join-Path $fallbackSdl '*') -Destination $sdlTarget -Recurse -Force
        return
    }

    throw "Missing SDL3 license sources. Initialize deps/SDL or provide dist/runtime-licenses/SDL3."
}

$resolvedIscc = Resolve-IsccPath -Requested $Iscc -RepoRootPath $repoRoot

if (-not $InputDir) {
    $InputDir = Join-Path $repoRoot 'dist\rust-next'
}
if (-not (Test-Path -LiteralPath $InputDir)) {
    throw "Input directory does not exist: $InputDir"
}
$resolvedInputDir = (Resolve-Path -LiteralPath $InputDir).Path
Assert-RegularDirectory -Path $resolvedInputDir -Label 'InputDir'

if (-not $OutDir) {
    $OutDir = Join-Path $repoRoot 'dist\rust-next'
}
$resolvedOutDir = (New-Item -ItemType Directory -Path $OutDir -Force).FullName
Assert-RegularDirectory -Path $resolvedOutDir -Label 'OutDir'

# Verify mandatory runtime binaries exist and are Windows x64 PE images.
$requiredBinaries = @('PadRelay-Next.exe', 'PadRelay-Next-CLI.exe', 'SDL3.dll')
foreach ($bin in $requiredBinaries) {
    $binPath = Join-Path $resolvedInputDir $bin
    if (-not (Test-Path -LiteralPath $binPath -PathType Leaf)) {
        throw "Missing required binary '$bin' in InputDir '$resolvedInputDir'."
    }
    Assert-PeX64 -Path $binPath
    if ($bin -like '*.exe' -and (Get-Item -LiteralPath $binPath).VersionInfo.ProductVersion -ne $Version) {
        throw "$bin does not match installer version $Version. Rebuild the Rust application before packaging."
    }
}

if (Test-Path -LiteralPath (Join-Path $resolvedInputDir 'PadRelayBridge.dll')) {
    throw 'Choose the native Rust build in dist\rust-next. The optional legacy build uses a separate DLL.'
}
$stageDir = Join-Path $resolvedOutDir ('.s-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Path $stageDir -Force | Out-Null

try {
    # Stage application binaries.
    foreach ($bin in $requiredBinaries) {
        Copy-Item -LiteralPath (Join-Path $resolvedInputDir $bin) -Destination $stageDir -Force
    }

    & python -B (Join-Path $repoRoot 'rust\packaging\check_paths.py') (Join-Path $stageDir 'PadRelay-Next.exe') (Join-Path $stageDir 'PadRelay-Next-CLI.exe') (Join-Path $stageDir 'SDL3.dll')
    if ($LASTEXITCODE) { throw 'Refusing to package local paths.' }

    # Stage mandatory root notices, license, credits, and first-use guide.
    $licenseSrc = if (Test-Path -LiteralPath (Join-Path $resolvedInputDir 'LICENSE.txt') -PathType Leaf) {
        Join-Path $resolvedInputDir 'LICENSE.txt'
    } else {
        Join-Path $repoRoot 'LICENSE.txt'
    }
    $noticeSrc = if (Test-Path -LiteralPath (Join-Path $resolvedInputDir 'NOTICE.md') -PathType Leaf) {
        Join-Path $resolvedInputDir 'NOTICE.md'
    } else {
        Join-Path $repoRoot 'NOTICE.md'
    }
    $thirdPartySrc = Join-Path $packagingDir 'THIRD-PARTY-NOTICES.txt'
    $guideSrc = Join-Path $packagingDir 'FIRST-USE-GUIDE.txt'
    $usbipLicenseSrc = Join-Path $repoRoot 'installer\licenses\usbip-win2-LICENSE.txt'

    foreach ($mandatoryFile in @($licenseSrc, $noticeSrc, $thirdPartySrc, $guideSrc, $usbipLicenseSrc)) {
        if (-not (Test-Path -LiteralPath $mandatoryFile -PathType Leaf)) {
            throw "Missing required notice or license file: $mandatoryFile"
        }
    }

    $usbipHash = (Get-FileHash -LiteralPath $usbipLicenseSrc -Algorithm SHA256).Hash
    if ($usbipHash -ne '723572B1487231EDCC3A2594DA30961C693DA7A0D7B676CA718FE3391920B8CA') {
        throw "Unexpected usbip-win2 license contents in '$usbipLicenseSrc'."
    }

    Copy-Item -LiteralPath $licenseSrc -Destination (Join-Path $stageDir 'LICENSE.txt') -Force
    Copy-Item -LiteralPath $noticeSrc -Destination (Join-Path $stageDir 'NOTICE.md') -Force
    Copy-Item -LiteralPath $thirdPartySrc -Destination (Join-Path $stageDir 'THIRD-PARTY-NOTICES.txt') -Force
    Copy-Item -LiteralPath $guideSrc -Destination (Join-Path $stageDir 'FIRST-USE-GUIDE.txt') -Force

    $licenseDir = Join-Path $stageDir 'licenses'
    New-Item -ItemType Directory -Path (Join-Path $licenseDir 'PadRelay') -Force | Out-Null
    Copy-Item -LiteralPath $licenseSrc -Destination (Join-Path $licenseDir 'PadRelay\LICENSE.txt') -Force
    Copy-Item -LiteralPath $noticeSrc -Destination (Join-Path $licenseDir 'PadRelay\NOTICE.md') -Force

    Copy-Item -LiteralPath $usbipLicenseSrc -Destination (Join-Path $licenseDir 'usbip-win2-LICENSE.txt') -Force

    Stage-SdlLicenses -RepoRootPath $repoRoot -LicenseRoot $licenseDir

    $notices = Join-Path $repoRoot 'rust\packaging\notices'
    $rust = Join-Path $licenseDir 'Rust'
    & python -B (Join-Path $notices 'stage_rust_notices.py') --output $rust --target x86_64-pc-windows-msvc --desktop --strict-missing
    if ($LASTEXITCODE) { throw 'Could not collect Rust notices.' }
    & python -B (Join-Path $notices 'check_bundle.py') $rust
    if ($LASTEXITCODE) { throw 'Could not verify Rust notices.' }

    # SDL's Windows build uses LLVM-MinGW.
    foreach ($rel in @('LLVM', 'MinGW-w64')) {
        $src = Join-Path $repoRoot "dist\runtime-licenses\$rel"
        if (Test-Path -LiteralPath $src -PathType Container) {
            Copy-Item -LiteralPath $src -Destination $licenseDir -Recurse -Force
        }
    }

    $rev = & git -C $repoRoot rev-parse --verify HEAD
    if ($LASTEXITCODE -ne 0 -or $rev -notmatch '^[0-9a-f]{40}$') { throw 'Build from a Git checkout.' }
    $record = @(
        "PadRelay $Version",
        "Source https://github.com/DeusesPR/PadRelay/tree/$rev",
        "Revision $rev"
    )
    foreach ($filename in $requiredBinaries) {
        $hash = Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $stageDir $filename)
        $record += "$($hash.Hash.ToLowerInvariant())  $filename"
    }
    Set-Content -LiteralPath (Join-Path $licenseDir 'SOURCE-REVISION.txt') -Value $record -Encoding ASCII

    if ($VerifyFiles) {
        & (Join-Path $packagingDir 'Test-Payload.ps1') -Iscc $resolvedIscc -StageDir $stageDir
    }

    $issPath = Join-Path $packagingDir 'PadRelay-Next.iss'
    $isccArgs = @(
        '/Qp',
        "/DStageDir=$stageDir",
        "/DOutDir=$resolvedOutDir",
        "/DRepoRoot=$repoRoot",
        "/DAppVersion=$Version",
        "/DVersionInfoVersion=$numericVersion",
        $issPath
    )

    Write-Host "Compiling PadRelay $Version installer with $resolvedIscc ..."
    & $resolvedIscc @isccArgs
    if ($LASTEXITCODE -ne 0) {
        throw "ISCC exited with code $LASTEXITCODE."
    }

    $installerName = 'PadRelay-Next-Setup-x64.exe'
    $installerPath = Join-Path $resolvedOutDir $installerName
    if (-not (Test-Path -LiteralPath $installerPath -PathType Leaf)) {
        throw "Expected installer output was not created: $installerPath"
    }

    $sha256 = (Get-FileHash -LiteralPath $installerPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $shaPath = Join-Path $resolvedOutDir "$installerName.sha256"
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [IO.File]::WriteAllText($shaPath, "$sha256  $installerName`n", $utf8NoBom)

    $sizeBytes = (Get-Item -LiteralPath $installerPath).Length
    Write-Host "Staged installer: $installerPath ($sizeBytes bytes)"
    Write-Host "SHA-256:          $sha256"
    Write-Host "Checksum file:    $shaPath"
} finally {
    if (Test-Path -LiteralPath $stageDir) {
        $actual = (Resolve-Path -LiteralPath $stageDir).Path
        if ((Split-Path -Parent $actual) -ne $resolvedOutDir -or
            (Split-Path -Leaf $actual) -notmatch '^\.s-[0-9a-f]{8}$' -or
            (Get-Item -LiteralPath $actual).LinkType) {
            throw "Unexpected staging folder $actual"
        }
        Remove-Item -LiteralPath $stageDir -Recurse -Force
    }
}
