param(
    [string]$Iscc = 'ISCC.exe',
    [switch]$Dev,
    [string]$CertificateThumbprint
)

$ErrorActionPreference = 'Stop'
if ($PSBoundParameters.ContainsKey('CertificateThumbprint')) {
    if ($Dev) { throw 'Signing is for release builds only.' }
    . (Join-Path $PSScriptRoot 'Signing.ps1')
    $signer = Get-ReleaseSigner $CertificateThumbprint
} else {
    $signer = $null
}
function Invoke-Checked([string]$Command, [string[]]$Arguments) {
    & $Command @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Command exited with code $LASTEXITCODE." }
}

. (Join-Path $PSScriptRoot 'Build-SDL.ps1')

function Copy-Licenses($Source, $Target) {
    $files = @(Get-ChildItem -LiteralPath $Source -File | Where-Object Name -match '^(LICEN[CS]E|COPYING|NOTICE|AUTHORS|COPYRIGHT|OFL|PATENTS)([.-]|$)')
    if (!$files.Count) { throw "No license found for $Source." }
    New-Item -ItemType Directory -Path $Target -Force | Out-Null
    $files | Copy-Item -Destination $Target -Force
}

Push-Location (Split-Path $PSScriptRoot)
try {
    $env:CGO_ENABLED = '1'
    $env:CC = 'x86_64-w64-mingw32-clang'
    $env:GOOS = 'windows'
    $env:GOARCH = 'amd64'
    $mode = if (Test-Path -LiteralPath 'vendor/modules.txt') { '-mod=vendor' } else { '-mod=readonly' }
    $setup = Get-Content -LiteralPath 'installer/PadRelay.iss' -Raw
    if ($setup -notmatch '(?m)^AppVersion=(\d+\.\d+\.\d+)\r?$') { throw 'Missing installer version.' }
    $release = $Matches[1]
    if ($setup -notmatch "(?m)^VersionInfoVersion=$([Regex]::Escape($release))\.0\r?$") {
        throw 'Installer version mismatch.'
    }
    if (!(Test-Path 'deps/SDL/include/SDL3/SDL.h')) {
        Invoke-Checked git @('submodule', 'update', '--init', '--depth', '1', 'deps/SDL')
    }
    $output = if ($Dev) { 'dist/dev' } else { 'dist' }
    $stage = (New-Item -ItemType Directory -Path $output -Force).FullName
    if (((Get-Item -LiteralPath 'dist').Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        ((Get-Item -LiteralPath $stage).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Use a regular directory for the build output.'
    }
    Build-SDL $stage -Clean:(!$Dev)
    Push-Location cmd/padrelay
    try {
        if (Test-Path -LiteralPath 'resource.syso') { throw 'Remove the obsolete cmd/padrelay/resource.syso before building.' }
        Invoke-Checked x86_64-w64-mingw32-windres @('--target=pe-x86-64', '-O', 'coff', '-i', 'padrelay.rc', '-o', 'rsrc_windows_amd64.syso')
    } finally { Pop-Location }

    if ($Dev) {
        $env:PATH = "$stage;$env:PATH"
        $env:PADRELAY_PREVIEW_DIR = Join-Path $stage 'previews'
        if (!$env:PADRELAY_EDITOR_PREVIEW_DIR) { $env:PADRELAY_EDITOR_PREVIEW_DIR = Join-Path $stage 'editor' }
        Invoke-Checked go @('test', $mode, '-count=1', './...', 'github.com/Alia5/VIIPER/padrelayembed')
        Invoke-Checked go @('vet', $mode, './...', 'github.com/Alia5/VIIPER/padrelayembed')
    }
    $version = if ($Dev) { "v$release-dev" } else { "v$release" }
    $application = Join-Path $stage 'PadRelay.exe'
    Invoke-Checked go @('build', $mode, '-trimpath', '-ldflags', "-s -w -H=windowsgui -X padrelay.local/padrelay/meta.Version=$version", '-o', $application, './cmd/padrelay')
    $info = (Get-Item -LiteralPath $application).VersionInfo
    if ($info.ProductVersion -ne "$release.0" -or $info.FileVersion -ne "$release.0") {
        throw 'Windows version metadata must match the installer.'
    }
    if ($Dev) {
        Write-Host "Built $application"
        Write-Host "Controller previews in $env:PADRELAY_PREVIEW_DIR"
        return
    }

    $licenseDir = Join-Path $stage 'runtime-licenses'
    if (Test-Path -LiteralPath $licenseDir) {
        $item = Get-Item -LiteralPath $licenseDir
        if (!$item.PSIsContainer -or $item.FullName -ne (Join-Path (Get-Location).Path 'dist\runtime-licenses') -or
            ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            (Get-ChildItem -LiteralPath $licenseDir -Recurse -Force -Attributes ReparsePoint)) {
            throw 'Unexpected license staging directory.'
        }
        Remove-Item -LiteralPath $licenseDir -Recurse -Force
    }
    New-Item -ItemType Directory -Path $licenseDir | Out-Null

    $usbipSource = 'installer/licenses/usbip-win2-LICENSE.txt'
    if ((Get-FileHash -LiteralPath $usbipSource).Hash -ne '723572b1487231edcc3a2594da30961c693da7a0d7b676ca718fe3391920b8ca') {
        throw 'Unexpected usbip-win2 license contents.'
    }
    Copy-Item -LiteralPath $usbipSource -Destination $licenseDir -Force
    $toolchain = Split-Path (Split-Path (Get-Command x86_64-w64-mingw32-clang.exe).Source)
    Copy-Licenses $toolchain (Join-Path $licenseDir 'LLVM')
    Copy-Licenses (Join-Path $toolchain 'x86_64-w64-mingw32/share/mingw32') (Join-Path $licenseDir 'MinGW-w64')
    Copy-Licenses . (Join-Path $licenseDir PadRelay)
    Copy-Licenses deps/SDL (Join-Path $licenseDir SDL3)
    Copy-Licenses deps/SDL/src/video/yuv2rgb (Join-Path $licenseDir 'SDL3/yuv2rgb')
    Copy-Licenses deps/SDL/src/hidapi (Join-Path $licenseDir 'SDL3/hidapi')
    # These component notices live in the pinned SDL sources.
    foreach ($component in @(
        @{ Name='GameInput'; Source='core/windows/gameinput/gameinput.cpp'; First=0; Last=20 },
        @{ Name='OpenVR'; Source='video/openvr/openvr_capi.h'; First=0; Last=28 },
        @{ Name='Khronos'; Source='video/khronos/KHR/khrplatform.h'; First=3; Last=24 },
        @{ Name='Mesa'; Source='../include/SDL3/SDL_opengl.h'; First=39; Last=62 },
        @{ Name='fdlibm'; Source='libm/s_atan.c'; First=1; Last=10 },
        @{ Name='stb_image'; Source='video/stb_image.h'; First=8229; Last=8269 },
        @{ Name='miniz'; Source='video/miniz.h'; First=5073; Last=5098 }
    )) {
        $source = Join-Path 'deps/SDL/src' $component.Source
        $lines = Get-Content -LiteralPath $source -Encoding UTF8 -TotalCount ($component.Last + 1)
        if ($lines.Count -le $component.Last) { throw "Missing SDL notice in $source." }
        $lines[$component.First..$component.Last] | Set-Content -LiteralPath (Join-Path $licenseDir "SDL3/$($component.Name).txt") -Encoding UTF8
    }
    $goRoot = Invoke-Checked go @('env', 'GOROOT')
    Copy-Licenses $goRoot (Join-Path $licenseDir 'Go/stdlib')
    # The Go distribution also carries notices inside source comments.
    foreach ($file in @(
        'runtime/memmove_amd64.s', 'math/acosh.go', 'math/exp.go', 'math/atan.go',
        'crypto/internal/fips140/edwards25519/scalar.go', 'crypto/internal/fips140/nistec/p256_ordinv.go'
    )) {
        $source = Get-Content -LiteralPath (Join-Path $goRoot "src/$file") -Encoding UTF8 -Raw
        $notices = [regex]::Matches($source, '(?m)(?:^//[^\r\n]*\r?\n)+') |
            Where-Object Value -Match 'Copyright.*(Sun Microsystems|Lucent Technologies|fiat-crypto|Moshier)'
        if (!$notices) { throw "Missing Go notice in $file." }
        $name = [IO.Path]::GetFileNameWithoutExtension($file)
        $notices.Value | Set-Content -LiteralPath (Join-Path $licenseDir "Go/stdlib/$name.txt") -Encoding UTF8
    }
    $moduleFormat = '{{with .Module}}{{.Path}}|{{.Dir}}{{end}}'
    $modules = Invoke-Checked go @('list', $mode, '-deps', '-f', $moduleFormat, './cmd/padrelay') |
        Where-Object { $_ -like '*|*' } | Sort-Object -Unique
    foreach ($module in $modules) {
        $name, $path = $module -split '\|', 2
        if ($name -in 'padrelay.local/padrelay', 'github.com/Alia5/VIIPER/padrelayembed') { continue }
        if ($mode -eq '-mod=vendor') { $path = Join-Path 'vendor' $name }
        Copy-Licenses $path (Join-Path $licenseDir "Go/$name")
    }

    $compilerArgs = @("/DStage=$stage")
    if ($signer) {
        Invoke-Checked $signer.Tool ($signer.Arguments + $application)
        Test-ReleaseSignature $signer $application
        $compilerArgs += @('/DSignedBuild', $signer.Inno)
    } else {
        Write-Warning 'No certificate selected. This build will be unsigned.'
    }
    Invoke-Checked $Iscc ($compilerArgs + 'installer/PadRelay.iss')
    if ($signer) { Test-ReleaseSignature $signer (Join-Path $stage 'PadRelay-Setup-x64.exe') }
} finally {
    Pop-Location
}
