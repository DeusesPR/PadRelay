# Build the pinned SDL source with PadRelay's receiver fixes. Keep the
# submodule pristine and use the same inputs in an extracted source release.
function Build-SDL([string]$Stage, [switch]$Clean, [switch]$ControllerAccess) {
    $pin = 'ea3042350d3aac4b83ae83047185ba703d8f0a5c'
    $patch = (Resolve-Path -LiteralPath 'installer/patches/triton-reconnect.patch').Path
    $guidePatch = (Resolve-Path -LiteralPath 'installer/patches/triton-guide.patch').Path
    $revision = "SDL-3.5.0-$($pin.Substring(0,9))-PadRelay"
    # The Rust reader uses two private exports. Keep the legacy DLL and
    # incremental build separate, including during parallel packaging.
    $folderName = if ($ControllerAccess) { 'dist\sdl-next' } else { 'dist\sdl' }
    $work = (New-Item -ItemType Directory -Force -Path $folderName).FullName
    $root = (Get-Location).Path
    if ($work -ne (Join-Path $root $folderName) -or
        ((Get-Item -LiteralPath 'dist' -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        ((Get-Item -LiteralPath $work -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        (Get-ChildItem -LiteralPath $work -Recurse -Force -Attributes ReparsePoint)) {
        throw 'Use a regular SDL build directory.'
    }
    $source = Join-Path $work 'source'
    $out = Join-Path $work 'build'
    $archive = Join-Path $work 'source.tar'
    $inputs = @('CMakeLists.txt','cmake','src','include','LICENSE.txt','build-scripts')
    $checkout = Test-Path -LiteralPath 'deps/SDL/.git'
    if ($checkout) {
        $actual = Invoke-Checked git @('-C','deps/SDL','rev-parse','HEAD')
        if ($actual -cne $pin -or (Invoke-Checked git @('-C','deps/SDL','status','--porcelain','-uno'))) {
            throw 'Restore the clean pinned deps/SDL submodule before building.'
        }
    } elseif (!(Test-Path -LiteralPath 'SOURCE-REVISION.txt') -or
              !(Get-Content -LiteralPath 'SOURCE-REVISION.txt' | Where-Object { $_ -ceq "SDL $pin" })) {
        throw 'Use the official source ZIP or git clone --recurse-submodules.'
    }

    # Refresh unpatched input bytes on every build. Git archives and the
    # source release both use LF and stable timestamps for incremental builds.
    if ($checkout) {
        Invoke-Checked git (@('-C','deps/SDL','-c','core.autocrlf=false','archive','--format=tar',"--output=$archive",$pin,'--') + $inputs)
    } else {
        Invoke-Checked tar.exe (@('-cf',$archive,'-C','deps/SDL') + $inputs)
    }
    foreach ($path in @($source,$out)) {
        if (Test-Path -LiteralPath $path) {
            $dir = Get-Item -LiteralPath $path -Force
            if (!$dir.PSIsContainer -or $dir.FullName -notin @($source,$out)) {
                throw "Unexpected SDL path: $path"
            }
            if ($Clean -or $path -eq $source) { Remove-Item -LiteralPath $dir.FullName -Recurse -Force }
        }
        [void][IO.Directory]::CreateDirectory($path)
    }
    Invoke-Checked tar.exe @('-xf',$archive,'-C',$source)
    # ZIP timestamps have no time zone. Future-dated inputs make Ninja
    # regenerate build.ninja indefinitely. Only adjust the extracted copy.
    $now = [DateTime]::UtcNow
    Get-ChildItem -LiteralPath $source -File -Recurse |
        Where-Object LastWriteTimeUtc -gt $now |
        ForEach-Object { $_.LastWriteTimeUtc = $now }
    # Do not let git apply resolve paths relative to a surrounding checkout.
    $previous = $env:GIT_CEILING_DIRECTORIES, $env:CFLAGS, $env:CXXFLAGS, $env:CXX, $env:RC
    try {
        $env:GIT_CEILING_DIRECTORIES = $work
        Invoke-Checked git @('-C',$source,'-c','core.autocrlf=false','apply','--no-index','--whitespace=error',$patch,$guidePatch)
        if ($ControllerAccess) {
            $accessPatch = (Resolve-Path -LiteralPath 'rust/patches/triton-access.patch').Path
            Invoke-Checked git @('-C',$source,'-c','core.autocrlf=false','apply','--no-index','--whitespace=error',$accessPatch)
        }
        $gamepad = Join-Path $source 'src/joystick/SDL_gamepad.c'
        if ((Get-FileHash -LiteralPath $gamepad).Hash -cne 'C7157EE57E185542641E48B3199295628FE302963D73C2743A1B30ACE9A5D4BC') {
            throw 'The patched Steam button timing does not match this release.'
        }
        # git apply can report success while skipping paths in a parent checkout.
        $driver = Join-Path $source 'src/joystick/hidapi/SDL_hidapi_steam_triton.c'
        if ((Get-FileHash -LiteralPath $driver).Hash -cne 'E034347891625678AF821DA5475E6917A583CD167CD891123D63FBEBD4FF43A0') {
            throw 'The patched Steam Controller driver does not match this release.'
        }
        $env:CXX = 'x86_64-w64-mingw32-clang++'
        $env:RC = 'x86_64-w64-mingw32-windres'
        $env:CFLAGS = '-ffile-prefix-map="' + $work.Replace('\','/') + '=."'
        $env:CXXFLAGS = $env:CFLAGS
        Invoke-Checked cmake.exe @(
            '-S',$source,'-B',$out,'-G','Ninja','-DCMAKE_BUILD_TYPE=Release',"-DSDL_REVISION=$revision",
            '-DSDL_SHARED=ON','-DSDL_STATIC=OFF','-DSDL_INSTALL=OFF','-DSDL_TEST_LIBRARY=OFF',
            '-DSDL_TESTS=OFF','-DSDL_EXAMPLES=OFF','-DSDL_CAMERA=OFF','-DSDL_AUDIO=OFF','-DSDL_GPU=OFF',
            '-DSDL_VULKAN=OFF','-DSDL_RENDER_D3D12=OFF','-DSDL_RENDER_GPU=OFF','-DSDL_HIDAPI=ON',
            '-DSDL_HIDAPI_JOYSTICK=ON','-DSDL_VIRTUAL_JOYSTICK=ON',
            '-DCMAKE_SHARED_LINKER_FLAGS=-static -Wl,--no-insert-timestamp -s'
        )
        $build = @('--build',$out,'--target','SDL3-shared')
        if (!$env:CMAKE_BUILD_PARALLEL_LEVEL) { $build += @('--parallel','6') }
        Invoke-Checked cmake.exe $build
    } finally {
        $env:GIT_CEILING_DIRECTORIES, $env:CFLAGS, $env:CXXFLAGS, $env:CXX, $env:RC = $previous
    }
    $dll = Join-Path $out 'SDL3.dll'
    $imports = Invoke-Checked llvm-readobj.exe @('--coff-imports',$dll)
    if ($imports -match 'Name: (lib(c\+\+|winpthread|gcc)|VCRUNTIME|MSVCP)') {
        throw 'Unexpected non-system runtime dependency in SDL3.dll.'
    }
    $destinations = @($Stage)
    if ($ControllerAccess) {
        $exports = Invoke-Checked llvm-readobj.exe @('--coff-exports',$dll)
        foreach ($name in 'PadRelay_SetReadLock','PadRelay_OpenHaptics') {
            if (!($exports -match "Name: $name$")) { throw "Missing SDL controller export $name" }
        }
    } else {
        $destinations += (New-Item -ItemType Directory -Path 'deps/SDL/build/lib' -Force).FullName
    }
    # Windows locks a loaded DLL. A running test can keep using an
    # identical copy without preventing a separate release build.
    $digest = (Get-FileHash -LiteralPath $dll).Hash
    foreach ($folder in $destinations) {
        $target = Join-Path $folder 'SDL3.dll'
        if (Test-Path -LiteralPath $target) {
            $item = Get-Item -LiteralPath $target -Force
            if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                throw "Unexpected DLL destination: $target"
            }
            if ((Get-FileHash -LiteralPath $target).Hash -eq $digest) { continue }
        }
        Copy-Item -LiteralPath $dll -Destination $target -Force
    }
}
