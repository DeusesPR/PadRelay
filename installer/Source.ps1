# Package a clean release commit, including the pinned SDL tree and Go sources.
# Run from a checkout with its SDL submodule initialized. No installer is run.
param([string]$Version)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

function Invoke-SourceGit([string]$Directory, [string[]]$Arguments) {
    $result = & git --no-optional-locks -C $Directory @Arguments
    if ($LASTEXITCODE -ne 0) { throw "git $($Arguments[0]) failed in $Directory." }
    return $result
}

function Assert-SourceState {
    if ((Invoke-SourceGit $root @('rev-parse', 'HEAD')) -ne $commit) {
        throw 'HEAD changed while building the source package.'
    }
    if ((Invoke-SourceGit $sdl @('rev-parse', 'HEAD')) -ne $pin) {
        throw 'Initialize the pinned SDL source with git submodule update --init deps/SDL.'
    }
    if (Invoke-SourceGit $root @('status', '--porcelain', '--ignore-submodules=none')) {
        throw 'Package only a clean checkout, including its SDL submodule.'
    }
    # Check the app tree before assembling either dependency. A layout can
    # contain game paths, account IDs, custom sounds and personal bindings.
    foreach ($path in Invoke-SourceGit $root @('ls-tree', '-r', '--name-only', $commit)) {
        if ($path.StartsWith('rust/', [StringComparison]::Ordinal)) { continue }
        if ($path -match '(^|/)(data|layouts|sounds|logs|dist)/|\.(vdf|log|wav|pfx|p12|pem|key|blend[0-9]*|exe|dll|syso|json)$|(^|/)(\.env(\..*)?|diagnose\.txt|(padrelay|config|standalone-profiles)\.(toml|ya?ml))$') {
            throw "Check for local data before publishing: $path"
        }
    }
}

# Use a fixed time and canonical ZIP paths. Hash the uncompressed contents
# during the copy so the finished archive can be checked before publication.
function Add-SourceFile([string]$Name, [IO.Stream]$Source, [int]$Attributes = 0) {
    try {
        if ($Name -match '(^|/)(\.\.?|\.git)(/|$)|^/|[:\\]|//|^dist/|^deps/SDL/build/' -or $hashes.ContainsKey($Name)) {
            throw "Unexpected or duplicate source path: $Name"
        }
        $entry = $archive.CreateEntry($prefix + $Name, [IO.Compression.CompressionLevel]::Optimal)
        # Preserve the SDL revision time so repackaging PadRelay doesn't
        # make every unchanged CMake input look freshly modified.
        $entry.LastWriteTime = if ($Name.StartsWith('deps/SDL/', [StringComparison]::Ordinal)) { $sdlTimestamp } else { $timestamp }
        $entry.ExternalAttributes = $Attributes
        $sha.Initialize()
        $writer = [Security.Cryptography.CryptoStream]::new(
            $entry.Open(), $sha, [Security.Cryptography.CryptoStreamMode]::Write)
        try {
            $Source.CopyTo($writer)
            $writer.FlushFinalBlock()
            $hashes[$Name] = [BitConverter]::ToString($sha.Hash)
        } finally { $writer.Dispose() }
    } finally { $Source.Dispose() }
}

function Add-GitArchive([string]$Path, [string]$Subdir) {
    $source = [IO.Compression.ZipFile]::OpenRead($Path)
    try {
        foreach ($file in $source.Entries) {
            if ($file.Name) { Add-SourceFile ($Subdir + $file.FullName) $file.Open() $file.ExternalAttributes }
        }
    } finally { $source.Dispose() }
}

function Test-VendorNotices($Zip) {
    $licensed = @{}
    foreach ($entry in $Zip.Entries) {
        if ($entry.Length -gt 0 -and $entry.FullName -match '^[^/]+/vendor/(.+)/(LICEN[CS]E|COPYING)([.-]|$)') {
            $licensed[$Matches[1]] = $true
        }
    }
    # Go also vendors packages for other platforms. Check all modules that
    # supply packages, skipping replacement records with no package lines.
    $reader = [IO.StreamReader]::new($Zip.GetEntry($prefix + 'vendor/modules.txt').Open())
    try {
        while ($null -ne ($line = $reader.ReadLine())) {
            if ($line -match '^# (\S+) ') { $moduleName = $Matches[1]; continue }
            if ($line -notmatch '^[^#\s]' -or $moduleName -eq 'github.com/Alia5/VIIPER/padrelayembed') { continue }
            if (!$licensed[$moduleName]) { throw "Missing vendored license for $moduleName." }
        }
    } finally { $reader.Dispose() }
    if ($hashes['internal/viiperembed/server_windows.go'] -ne $hashes['vendor/github.com/Alia5/VIIPER/padrelayembed/server_windows.go']) {
        throw 'The vendored VIIPER adapter differs from the committed source.'
    }
}

function Test-SourceZip([string]$Path) {
    $zip = [IO.Compression.ZipFile]::OpenRead($Path)
    try {
        foreach ($required in @(
            'SOURCE-REVISION.txt', '.gitmodules', 'LICENSE.txt', 'NOTICE.md', 'README.md', 'go.mod', 'go.sum',
            'installer/Build.ps1', 'installer/Build-SDL.ps1', 'installer/Source.ps1',
            'installer/patches/triton-reconnect.patch', 'installer/patches/triton-guide.patch',
            'installer/licenses/usbip-win2-LICENSE.txt', 'installer/PadRelay.iss', 'cmd/padrelay/main.go',
            'standalone/art/front.png', 'standalone/art/rear.png', 'assets/logo/padrelay.ico',
            'assets/logo/padrelay-256.png', 'installer/CheckFiles.iss', 'installer/InitialSettings.iss',
            'deps/SDL/include/SDL3/SDL.h', 'deps/SDL/CMakeLists.txt', 'deps/SDL/LICENSE.txt',
            'deps/SDL/src/hidapi/LICENSE.txt', 'deps/SDL/src/hidapi/LICENSE-bsd.txt',
            'deps/SDL/src/hidapi/LICENSE-gpl3.txt', 'deps/SDL/src/hidapi/LICENSE-orig.txt',
            'deps/SDL/src/video/yuv2rgb/LICENSE', 'installer/Driver.iss', 'installer/TaskHelp.iss',
            'internal/viiperembed/go.mod', 'internal/viiperembed/server_windows.go',
            'vendor/modules.txt', 'vendor/github.com/Alia5/VIIPER/padrelayembed/server_windows.go',
            'vendor/github.com/Alia5/VIIPER/LICENSE.txt', 'vendor/gopkg.in/yaml.v3/NOTICE',
            'vendor/golang.org/x/crypto/PATENTS', 'vendor/golang.org/x/exp/PATENTS', 'vendor/golang.org/x/sys/PATENTS'
        )) {
            if (!$zip.GetEntry($prefix + $required).Length) { throw "Missing or empty source file: $required" }
        }
        Test-VendorNotices $zip
        $sha.Initialize()
        foreach ($file in $zip.Entries) {
            if (!$file.FullName.StartsWith($prefix, [StringComparison]::Ordinal)) { throw 'Unexpected ZIP prefix.' }
            $name = $file.FullName.Substring($prefix.Length)
            $stream = $file.Open()
            try { $digest = [BitConverter]::ToString($sha.ComputeHash($stream)) }
            finally { $stream.Dispose() }
            if ($digest -ne $hashes[$name]) { throw "Source file mismatch: $name" }
            $hashes.Remove($name)
        }
        if ($hashes.Count -ne 0) { throw 'The source ZIP is incomplete.' }
    } finally { $zip.Dispose() }
}

$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$sdl = Join-Path $root 'deps/SDL'
$commit = Invoke-SourceGit $root @('rev-parse', 'HEAD')
$pin = Invoke-SourceGit $root @('rev-parse', "${commit}:deps/SDL")
# Build-SDL.ps1 applies the receiver patch to this upstream revision.
if ($pin -cne 'ea3042350d3aac4b83ae83047185ba703d8f0a5c') {
    throw 'SDL source changed. Verify the bundled DLL and refresh the SDL notices before publishing.'
}
Assert-SourceState
$setup = Invoke-SourceGit $root @('show', "${commit}:installer/PadRelay.iss")
if (($setup -join "`n") -notmatch '(?m)^AppVersion=([0-9]+\.[0-9]+\.[0-9]+)$') {
    throw 'Expected an AppVersion in installer/PadRelay.iss.'
}
if (!$Version) { $Version = $Matches[1] }
if ($Version -cne $Matches[1]) { throw "Requested version differs from the committed AppVersion $($Matches[1])." }
$seconds = Invoke-SourceGit $root @('show', '-s', '--format=%ct', $commit)
$timestamp = [DateTimeOffset]::FromUnixTimeSeconds([long]$seconds)
$sdlSeconds = Invoke-SourceGit $sdl @('show', '-s', '--format=%ct', $pin)
$sdlTimestamp = [DateTimeOffset]::FromUnixTimeSeconds([long]$sdlSeconds)
$prefix = "PadRelay-v$Version/"
$dist = Join-Path $root 'dist'
$output = Join-Path $dist "PadRelay-v$Version-source.zip"
[IO.Directory]::CreateDirectory($dist) | Out-Null
if ((Get-Item -LiteralPath $dist -Force).LinkType) { throw 'Expected a local dist directory.' }
if ((Test-Path -LiteralPath $output) -and (!(Test-Path -LiteralPath $output -PathType Leaf) -or
    (Get-Item -LiteralPath $output -Force).LinkType)) { throw "Unexpected output path: $output" }
$work = Join-Path $dist ('source-' + [guid]::NewGuid().ToString('N').Substring(0, 12))
New-Item -ItemType Directory -Path $work | Out-Null
$appZip = Join-Path $work 'app.zip'
$sdlZip = Join-Path $work 'sdl.zip'
$module = Join-Path $work 'module'
$vendor = Join-Path $work 'vendor'
$pending = Join-Path $work 'source.zip'
$hashes = @{}
$sha = [Security.Cryptography.SHA256]::Create()
try {
    # Archive committed bytes, never the working tree or generated binaries.
    # Legacy ships separately from the Rust edition and promotional videos.
    Invoke-SourceGit $root @('-c', 'core.autocrlf=false', 'archive', '--format=zip', '-0', "--output=$appZip", $commit, '--', '.', ':(exclude)rust', ':(exclude)*.mp4')
    Invoke-SourceGit $sdl @('-c', 'core.autocrlf=false', 'archive', '--format=zip', '-0', "--output=$sdlZip", $pin)
    [IO.Compression.ZipFile]::ExtractToDirectory($appZip, $module)
    Push-Location -LiteralPath $module
    $previous = $env:GOMAXPROCS, $env:GOFLAGS, $env:GOWORK
    try {
        $inputs = Get-FileHash -LiteralPath 'go.mod', 'go.sum' -Algorithm SHA256
        $env:GOMAXPROCS = '2'
        $env:GOFLAGS = '-p=2'
        $env:GOWORK = 'off'
        & go mod vendor -o $vendor
        if ($LASTEXITCODE -ne 0) { throw 'go mod vendor failed.' }
        foreach ($inputFile in $inputs) {
            if ((Get-FileHash -LiteralPath $inputFile.Path).Hash -ne $inputFile.Hash) {
                throw 'Vendoring changed go.mod or go.sum. Commit the pinned dependencies first.'
            }
        }
        if ([IO.File]::ReadAllText((Join-Path $vendor 'modules.txt')) -match '=>\s+(?:[A-Za-z]:|[/\\])') {
            throw 'Cannot package a machine-specific module replacement.'
        }
    } finally {
        $env:GOMAXPROCS, $env:GOFLAGS, $env:GOWORK = $previous
        Pop-Location
    }

    $archive = [IO.Compression.ZipFile]::Open($pending, [IO.Compression.ZipArchiveMode]::Create)
    try {
        Add-GitArchive $appZip ''
        Add-GitArchive $sdlZip 'deps/SDL/'
        $files = [IO.Directory]::GetFiles($vendor, '*', [IO.SearchOption]::AllDirectories)
        [Array]::Sort($files, [StringComparer]::Ordinal)
        foreach ($file in $files) {
            $name = $file.Substring($vendor.Length + 1).Replace('\', '/')
            Add-SourceFile "vendor/$name" ([IO.File]::OpenRead($file))
        }
        $revision = [Text.Encoding]::UTF8.GetBytes("PadRelay v$Version $commit`nSDL $pin`n")
        Add-SourceFile 'SOURCE-REVISION.txt' ([IO.MemoryStream]::new($revision))
    } finally { $archive.Dispose() }

    Test-SourceZip $pending
    Assert-SourceState
    Move-Item -LiteralPath $pending -Destination $output -Force
    Get-FileHash -Algorithm SHA256 -LiteralPath $output
} finally {
    $sha.Dispose()
    $dir = Get-Item -LiteralPath $work -Force
    if ($dir.Parent.FullName -eq $dist -and $dir.Name -match '^source-[0-9a-f]{12}$' -and !$dir.LinkType -and
        (Resolve-Path -LiteralPath $work).Path -eq $work) {
        Remove-Item -LiteralPath $work -Recurse -Force
    }
}
