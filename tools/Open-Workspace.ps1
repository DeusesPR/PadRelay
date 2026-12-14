# Launch an isolated VS Code workspace, leaving personal extensions and settings alone.
param([switch]$Setup)
$ErrorActionPreference = 'Stop'
$root = Join-Path $env:LOCALAPPDATA 'PadRelay-Dev'
$options = @('--user-data-dir', "$root\settings", '--extensions-dir', "$root\extensions")
if ($Setup) {
    code @options --install-extension ms-vscode-remote.remote-wsl --install-extension ms-vscode.cmake-tools
    if ($LASTEXITCODE) { throw 'Extension setup failed.' }
}
code @options (Resolve-Path "$PSScriptRoot\..").Path
