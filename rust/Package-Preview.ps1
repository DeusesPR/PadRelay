# Run from a Windows x64 checkout with a Linux development environment in WSL.
# Builds previews only. Nothing is installed, published or sent to a controller.
param([switch]$AllScales, [switch]$WindowsOnly)
$ErrorActionPreference = 'Stop'
Push-Location (Resolve-Path -LiteralPath "$PSScriptRoot\..")
try {
    $revision = & python -B rust/packaging/revision.py
    if ($LASTEXITCODE -ne 0) { throw 'Start the build in a clean release checkout.' }
    & .\rust\Build.ps1
    & .\rust\packaging\windows\Test-Installer.ps1 -VerifyFiles -OutDir dist\rust-next-windows-packages
    & python -B rust/packaging/revision.py --expect $revision --record windows
    if ($LASTEXITCODE -ne 0) { throw 'Cannot verify the Windows package revision.' }
    if (-not $WindowsOnly) {
        wsl.exe --exec bash rust/Package-Preview.sh --from-windows
        if ($LASTEXITCODE) { throw 'Linux package build failed.' }
        python -B rust/qa/transfer.py
        if ($LASTEXITCODE) { throw 'Windows and Linux layout transfer failed.' }
        $scale = if ($AllScales) { @('1','1.25','1.5','2') } else { @('1') }
        & .\rust\qa\Compare-Editors.ps1 -Packaged -Scale $scale
        wsl.exe --exec bash rust/packaging/linux/verify.sh dist/editor-qa/windows-1/frames.json
        if ($LASTEXITCODE) { throw 'An extracted package failed verification.' }
    }
    Write-Host 'Verified Windows preview in dist\rust-next-windows-packages.'
    if (-not $WindowsOnly) { Write-Host 'Verified Linux previews in dist\rust-next-linux-packages.' }
} finally {
    Pop-Location
}
