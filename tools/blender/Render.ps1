param([Parameter(Mandatory)][string]$Blender, [switch]$Draft, [switch]$Optix)
$ErrorActionPreference = 'Stop'
$Blender = (Resolve-Path -LiteralPath $Blender).Path
Push-Location "$PSScriptRoot/../.."
try {
    $dir = (New-Item -ItemType Directory -Force dist/dev/blender).FullName
    $env:PADRELAY_MESH_DIR = $dir
    $env:CC = 'x86_64-w64-mingw32-clang'
    $env:CGO_ENABLED = '1'
    $env:PATH = "$(Resolve-Path deps/SDL/build/lib);$env:PATH"
    # Intercept triangles only in this test build. No hooks in the app.
    $src = (Resolve-Path standalone/model_raster_windows.go).Path
    $code = [IO.File]::ReadAllText($src)
    $entry = 'func (r *modelRaster) tri(a, b, c modelVertex, mat modelMaterial) {'
    if (!$code.Contains($entry)) { throw 'Update the Blender exporter for the new triangle renderer.' }
    $copy = Join-Path $dir raster.go.txt
    [IO.File]::WriteAllText($copy, $code.Replace($entry, "$entry`n captureTriangle(r.camera,a,b,c,mat)"))
    $files = @{}
    $files[$src] = $copy
    $files["$pwd\standalone\mesh_windows_test.go"] = "$PSScriptRoot\mesh_test.go.txt"
    $overlay = Join-Path $dir overlay.json
    [IO.File]::WriteAllText($overlay, (@{Replace=$files} | ConvertTo-Json))
    go test -tags padrelay3d -overlay $overlay -count=1 -run '^TestBlenderMesh$' ./standalone
    if ($LASTEXITCODE) { throw 'Mesh capture failed' }
    $options = @()
    if ($Draft) { $options += '--draft' }
    if ($Optix) { $options += '--gpu' }
    & $Blender --background --factory-startup --python-exit-code 1 --python "$PSScriptRoot/studio.py" -- $dir @options
    if ($LASTEXITCODE) { throw 'Blender failed' }
} finally { Pop-Location }
