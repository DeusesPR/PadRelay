# Run the same private editor session in Windows and the default WSL distribution.
param(
    [ValidateSet('1','1.25','1.5','2')]
    [string[]] $Scale = @('1'),
    [switch] $Packaged
)
$ErrorActionPreference = 'Stop'
Push-Location (Resolve-Path -LiteralPath "$PSScriptRoot\..\..")
try {
    if ($Packaged) {
        $editor = 'dist\rust-next\PadRelay-Next.exe'
        $mode = '--packaged'
    } else {
        cargo build --manifest-path rust/Cargo.toml --locked --release
        if ($LASTEXITCODE) { throw 'Could not build the Windows editor.' }
        $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'rust\target' }
        $editor = Join-Path $target 'release\padrelay.exe'
        $mode = '--build'
    }
    foreach ($factor in $Scale) {
        python -B rust/qa/editor_ui.py $editor --scale $factor --output "dist/editor-qa/windows-$factor"
        if ($LASTEXITCODE) { throw "Windows editor check failed at scale $factor." }
        python -B rust/qa/photo.py $editor --scale $factor
        if ($LASTEXITCODE) { throw "Windows highlight check failed at scale $factor." }
        wsl.exe --exec bash rust/qa/check-editor.sh $factor $mode --compare
        if ($LASTEXITCODE) { throw "Linux editor check or comparison failed at scale $factor." }
    }
} finally {
    Pop-Location
}
