# Exercise Inno's real file selection, compression and extraction in a temporary
# directory. Compile only [Files] from the release setup. The probe has no
# icons, registry, driver handling, post-install hooks, code or uninstaller.
param(
    [Parameter(Mandatory)][string]$Iscc,
    [Parameter(Mandatory)][string]$StageDir
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$source = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'PadRelay-Next.iss')
$files = [regex]::Match($source, '(?s)\[Files\](.*?)(\r?\n\[)').Groups[1].Value.Trim()
if (-not $files) { throw 'Missing setup payload.' }
foreach ($line in ($files -split '\r?\n')) {
    if ($line -cnotmatch '^Source: "\{#StageDir\}\\([A-Za-z0-9.-]+|licenses\\\*)"; DestDir: "\{app\}(\\licenses)?"; Flags: ignoreversion( recursesubdirs createallsubdirs)?$') {
        throw "Review this setup directive before running the payload test: $line"
    }
}

$parent = (Resolve-Path -LiteralPath $env:TEMP).Path
$root = (New-Item -ItemType Directory -Path (Join-Path $parent ('pr-check-' + [guid]::NewGuid().ToString('N').Substring(0, 12)))).FullName
try {
    $destination = Join-Path $root 'Extracted files'
    $probe = Join-Path $root 'payload.iss'
    $text = @"
[Setup]
AppName=PadRelay files test
AppVersion=1
PrivilegesRequired=lowest
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
DefaultDirName=$destination
UsePreviousAppDir=no
UsePreviousTasks=no
CreateUninstallRegKey=no
Uninstallable=no
CloseApplications=no
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
Compression=lzma2
SolidCompression=yes
OutputDir=$root
OutputBaseFilename=payload
[Files]
$files
"@
    Set-Content -LiteralPath $probe -Encoding UTF8 -Value $text
    & $Iscc '/Q' "/DStageDir=$StageDir" $probe
    if ($LASTEXITCODE) { throw 'Failed to compile the files test.' }
    $proc = Start-Process -FilePath (Join-Path $root 'payload.exe') -ArgumentList '/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -WorkingDirectory $root -WindowStyle Hidden -PassThru -Wait
    if ($proc.ExitCode) { throw "Payload extraction failed with exit code $($proc.ExitCode)." }
    $expected = @(Get-ChildItem -LiteralPath $StageDir -Recurse -File -Force)
    $actual = @(Get-ChildItem -LiteralPath $destination -Recurse -File -Force)
    if ($expected.Count -ne $actual.Count) { throw "Expected $($expected.Count) files, extracted $($actual.Count)." }
    foreach ($file in $expected) {
        $rel = $file.FullName.Substring($StageDir.Length).TrimStart('\')
        $copy = Join-Path $destination $rel
        $sha = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash
        if ($sha -ne (Get-FileHash -LiteralPath $copy -Algorithm SHA256).Hash) { throw "Mismatched payload: $rel" }
    }
    Write-Host "Verified $($actual.Count) extracted files against their original SHA-256 digests."
    $terminal = Join-Path $destination 'PadRelay-Next-CLI.exe'
    if ((Get-Item -LiteralPath $terminal).VersionInfo.OriginalFilename -ne 'PadRelay-Next-CLI.exe') {
        throw 'The Windows console tool needs its own version resource.'
    }
    & python -B (Join-Path $PSScriptRoot '..\..\qa\console.py') $terminal
    if ($LASTEXITCODE) { throw 'The extracted terminal tools failed their offline session.' }
    $editor = Join-Path $destination 'PadRelay-Next.exe'
    & python -B (Join-Path $PSScriptRoot '..\..\qa\editor_ui.py') $editor
    if ($LASTEXITCODE) { throw 'The extracted Windows editor failed its offline session.' }
} finally {
    $resolved = (Resolve-Path -LiteralPath $root).Path
    if ((Split-Path -Parent $resolved) -ne $parent -or
        (Split-Path -Leaf $resolved) -notmatch '^pr-check-[a-f0-9]{12}$' -or
        (Get-Item -LiteralPath $resolved).LinkType -or
        (Get-ChildItem -LiteralPath $resolved -Recurse -Force -Attributes ReparsePoint | Select-Object -First 1)) {
        throw 'Unexpected payload verification directory.'
    }
    Remove-Item -LiteralPath $resolved -Recurse -Force
}
