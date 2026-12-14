# Launch an isolated VS Code workspace, leaving personal extensions and settings alone.
param([switch]$Setup, [switch]$Check)
$ErrorActionPreference = 'Stop'
$root = Join-Path $env:LOCALAPPDATA 'PadRelay-Dev'
$options = @('--user-data-dir', "$root\settings", '--extensions-dir', "$root\extensions")
$workspace = (Resolve-Path -LiteralPath "$PSScriptRoot\PadRelay.code-workspace").Path
$project = Get-Content -LiteralPath $workspace -Raw -Encoding UTF8 | ConvertFrom-Json
$extensions = $project.extensions.recommendations
if ($Setup) {
    foreach ($extension in $extensions) {
        code @options --install-extension $extension
        if ($LASTEXITCODE) { throw "Extension setup failed for $extension." }
    }
}
if ($Check) {
    $installed = @(code @options --list-extensions)
    if ($LASTEXITCODE) { throw 'Cannot read the PadRelay development extensions.' }
    $missing = @($extensions | Where-Object { $_ -notin $installed })
    if ($missing.Count) { throw "Run with -Setup to install $($missing -join ', ')." }
    foreach ($tool in @('cargo', 'rustc', 'rustfmt', 'cargo-clippy')) {
        Get-Command -Name $tool -CommandType Application -ErrorAction Stop | Out-Null
    }
    Write-Host 'The PadRelay development extensions and local Rust tools are ready.'
    return
}
code @options $workspace
if ($LASTEXITCODE) { throw 'Cannot open the PadRelay development workspace.' }
