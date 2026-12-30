# Building PadRelay Legacy on Windows

For PadRelay 2.0, follow the [Windows and Linux build guide](../rust/README.md#build-from-source).

## Developer build

For the Linux desktop preview, see [Build from source](../linux/README.md) and the [Ubuntu workflow](../.github/workflows/linux.yml).

For the Windows editor, use Windows x64, Git, Windows PowerShell, Go 1.27.2 or newer, LLVM-MinGW UCRT x64, CMake, Ninja and Windows tar. Add the LLVM-MinGW `bin` directory, CMake and Ninja to PATH. The local 1.2.2 build uses Go 1.27.4, LLVM-MinGW 20261202, CMake 3.31.6 and Ninja 1.12.1. From the repository root, run

```powershell
Get-Command git, go, x86_64-w64-mingw32-clang, x86_64-w64-mingw32-windres, llvm-readobj, cmake, ninja, tar.exe
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\installer\Build.ps1 -Dev
```

The first build initializes the pinned SDL submodule if missing. `installer/Build-SDL.ps1` compiles SDL3.dll in `dist/sdl`. It applies the [controller reconnect patch](../installer/patches/triton-reconnect.patch) and [Steam button timing patch](../installer/patches/triton-guide.patch) to a copy, leaving the submodule unchanged. The first build includes CMake feature checks. On PCs with limited memory, set `$env:CMAKE_BUILD_PARALLEL_LEVEL = '2'` to reduce the default six parallel build jobs. PadRelay then generates Windows resources, runs the tests and vet, then builds the application. It does not start PadRelay or Steam, change settings or install drivers.

| Location | Contents |
| --- | --- |
| `dist/dev/` | PadRelay.exe and SDL3.dll. Keep them together. |
| `dist/dev/previews/` | Native front, rear, pressed and detail views rendered from simulated inputs |
| `dist/dev/editor/` | Hidden Windows dialogs with disposable profiles, game fixtures, sample feedback sounds and a 4K capture |

For a source release, download **PadRelay-vX.Y.Z-source.zip** from [Releases](https://github.com/DeusesPR/PadRelay/releases). Extract to a short path such as `C:\src`. Start at the build command above. The custom ZIP includes SDL and vendored Go packages. With the build tools installed, it builds offline. GitHub’s automatic source archives omit submodule contents.

## Focused tests

After the first build, run the following in PowerShell.

```powershell
$env:CGO_ENABLED = '1'
$env:CC = 'x86_64-w64-mingw32-clang'
$env:PATH = "$(Resolve-Path .\deps\SDL\build\lib);$env:PATH"
go test -count=1 ./...
go vet ./... github.com/Alia5/VIIPER/padrelayembed
go test -race -count=1 ./... github.com/Alia5/VIIPER/padrelayembed
go test -race -count=10 -run '^TestLocalXboxControllerCounts$' ./standalone
go test -run '^$' -bench 'Benchmark(MappedReport|DraftPreview|DraftReadout|PhotoStickPair)' -benchmem ./standalone
```

### Reproduce the performance report

Use an ordinary build with the race detector off. See the [report](https://deusespr.github.io/PadRelay/performance.html) and raw [relay](benchmarks/relay.csv), [mapping](benchmarks/core.csv), [dual-view editor](benchmarks/paired.csv) and [zoomed editor](benchmarks/editor.csv) results for 1.1.0. Use a fresh process for each trial so earlier runs cannot prime the editor’s image cache.

```powershell
# Let Go choose the available logical processors, as it does in PadRelay.
Remove-Item Env:GOMAXPROCS, Env:GOMEMLIMIT -ErrorAction SilentlyContinue
$env:PADRELAY_MEASURE = '20s'
try {
    foreach ($run in 1..5) {
        go test -v -count=1 -run '^TestRelayPerformance$' ./standalone
        if ($LASTEXITCODE) { throw 'Relay probe failed' }
    }
} finally { Remove-Item Env:PADRELAY_MEASURE }

try {
    foreach ($run in 1..5) {
        foreach ($size in 'standard','4k') {
            $env:PADRELAY_MEASURE_EDITOR = $size
            go test -v -count=1 -run '^TestEditorPerformance$' ./standalone
            if ($LASTEXITCODE) { throw 'Editor probe failed' }
            go test -v -count=1 -run '^TestPairedEditorPerformance$' ./standalone
            if ($LASTEXITCODE) { throw 'Paired editor probe failed' }
        }
    }
} finally { Remove-Item Env:PADRELAY_MEASURE_EDITOR }

foreach ($run in 1..7) {
    go test -p=1 -cpu=1 -count=1 -run '^$' -benchtime=1s -benchmem -bench '^Benchmark(MappedReport|MappedInteractions|XboxQueue)$' ./standalone ./input/viiperdevice
    if ($LASTEXITCODE) { throw 'Mapping or queue benchmark failed' }
}
```

The relay probe uses process-local SDL pads with all Windows hardware backends disabled. It connects to the built-in USB/IP bus without a driver. Run each of these phases for 20 seconds.

1. No controller.
2. One connected pad at rest.
3. One active pad receiving 1,000 decoded events per second.
4. Four connected pads at rest.
5. Four active pads receiving 4,000 events per second in total.

Idle phases (`disconnected`, `connected`, `connected4`) start 0 simulated readers and use a 250 ms timeout when connected. Active phases start 1 simulated reader for one controller (`active`) and 4 simulated readers for four controllers (`active4`). Each active 4 ms interval contains a button edge and three stick changes per controller. The first timer starts with a decoded input and ends after mapping and queuing. The second runs until a waiting test reader receives the button transition from the Xbox endpoint. It skips USB/IP network transport, the kernel driver and game rendering. Each run fails on any queue overflow or mismatch in observed button counts. CPU includes SDL waits, the mapper and the active test readers. The app’s Test screen also includes time in the SDL event queue.

Use the median of the five observations for each scenario and each percentile. Paint times cover the native controller surfaces. In **Both** (`paired.csv`), the first paint (`first_ns`) decodes each embedded HD controller PNG once and scales both the overview size and the narrower button-mapping detail size from the same decoded pixels before releasing them, so both sizes share the decoded pixels and `first_bytes` equals `canvas_bytes`. `detail_ns` measures switching from the overview to a button mapping without decoding again, `return_ns` measures returning to the full view, and minimizing releases the cached stages down to `minimized_bytes` before `restore_ns` paints the restored view. The single-view editor test (`editor.csv`) paints the zoomed front and rear sides (`front_ns`, `rear_ns`), minimizes and restores (`restore_ns`). Both verify that the restored pixels match pixel for pixel. Process memory (`private_bytes`, `minimized_private_bytes`) includes the test runner. The smaller benchmarks measure individual operations. Calculate the median time for each across seven runs.

The relay CSV records the test process’s CPU time as a percentage of one logical CPU (`core_pct`), memory use and event timings. `catchups` counts 4 ms intervals where the test generator woke at least 4 ms late, and `max_late_ns` measures how late the test generator started its slowest burst. The delivery timer starts when the burst reaches the mapper. These timers measure different intervals.

The [five historical runs](benchmarks/relay-three.csv) used PadRelay 1.0.0 with `-cpu=3`. All 125,000 button changes arrived. In run 4, one delivery took 73.35 ms. The conditions varied, so these runs cannot isolate the effect of version or worker count.

To inspect garbage collection, set `$env:GODEBUG = 'gctrace=1'` on a separate run of the relay test with `PADRELAY_MEASURE=20s`. The harness requests one collection before timing each phase. In a 100-second trace on the test PC, all five collections were those explicit requests. We saw no automatic collection in the timed phases. The editor, a long gaming session and real hardware can have different allocation patterns.

### What the load tests caught

An early four-controller trial lost 14 of 5,000 button transitions on one endpoint. The 32-entry queue overflowed 13 times while the reader fell behind. The release uses a fixed queue of 128 reports per controller and keeps button changes separate from redundant stick samples. A regression test pauses the reader for 64 consecutive button changes on all four pads, then checks each press and release in order. A sufficiently long stall can still exhaust the queue.

After increasing capacity, all 125,000 button transitions arrived in a separate five-run stress test. Of those, 2,327 took at least 1 ms and 788 took at least 4 ms. The slowest took 58.9484 ms. The input loop now gives a waiting reader a chance to run before blocking in SDL. The release measurements include that change. Run conditions varied between runs, so timings across builds are not a controlled comparison.

### Visual checks

Generate previews at 100%, 125%, 150%, 200% and 250% in a fresh shell with the same compiler and DLL paths.

```powershell
foreach ($dpi in 96,120,144,192,240) {
    $env:PADRELAY_PREVIEW_DPI = [string]$dpi
    $env:PADRELAY_EDITOR_PREVIEW_DIR = (New-Item -ItemType Directory -Force ".\dist\dev\screen$dpi").FullName
    go test -count=1 -run 'Test(Editor|Editor4K|GamePicker|Settings|Updates|BatteryMeter|Guide|Notice|QuickMapping|TryShortcut)Preview$' ./standalone
    if ($LASTEXITCODE) { throw "Preview failed at $dpi DPI" }
}
```

The preview tests capture Win32 controls offscreen, including `TestQuickMappingPreview` (quick-mapping and control-set switch panels) and `TestTryShortcutPreview` (Test-view shortcut simulation steps). Since hidden edit boxes omit their text during printing, the test draws those values at the bounds reported by Windows. The 4K preview uses a synthetic 3840 × 2160 work area. To inspect moving controls frame by frame, set `PADRELAY_PREVIEW_DIR` to an output directory and `PADRELAY_MOTION_PREVIEW=1`, then run `go test -count=1 -run TestControllerPreviews ./standalone`.

## Code map

| Area | Start here |
| --- | --- |
| Launch, single instance, tray and mode switch | `cmd/padrelay/`, `cli/cmd/padrelay/`, `tray/` |
| Physical events and virtual pad | `standalone/controllers.go`, `session.go`, `sdl/`, `input/`, `internal/viiperembed/` |
| Profiles, switches, mapping and draft tests | `standalone/profiles.go`, `mapping.go`, `switches.go`, `tester*.go` |
| Editor, DPI and rendering | `standalone/editor_windows.go`, `display_windows.go`, `ink_windows.c`, `controller_map_windows.go`, `controller_views_windows.go`, `photo*.go` |
| Game discovery, imports and feedback | `standalone/games*.go`, `layouts_windows.go`, `share_windows.go`, `steam_layout.go`, `feedback*.go`, `notice*.go`, `battery.go` |
| Steam Input and setup | `steam/`, `setup/`, `cefpayloads/` |
| Updates and packaging | `standalone/updates_windows.go`, `update/`, `tray/update.go`, `internal/firmware/`, `installer/` |

Gameplay uses the saved mapping. The editor owns a draft. Test maps real and on-screen inputs separately without delivering either to a game. Minimize resumes the saved profile. Keep the SDL event path independent of UI rendering, filesystem scans and sound playback.

The player build embeds the HD front and rear PNGs. The optional `padrelay3d` build tag supports geometry tests and an alternate Blender study. After a developer build, use `tools/blender/Render.ps1 -Blender "C:\path\to\blender.exe" -Draft` to regenerate comparison renders in `dist/dev/blender`. Blender is optional and excluded from the application.

The GPL covers the exporter code. The Blender study uses Valve reference dimensions and shares the display model’s [CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/) terms. Keep [MODEL-CREDITS.txt](../tools/blender/MODEL-CREDITS.txt) with the exported geometry. The exporter copies it to the output folder and embeds it in the saved Blender file.

### Hardware checks

Automated tests cover SDL virtual pads, the mapper, editor, virtual Xbox endpoint and authenticated control streams. A physical test also needs a suitable Windows PC and a local multiplayer game.

- Exit Steam for Standalone. Pair four controllers to one puck and connect the puck. Check all four entries under **Pad**. Confirm that each controller updates only its own Test view, battery and signal. Repeat over USB where possible.
- Minimize and join with each pad. Check separate sticks, buttons, toggles, action sets and rumble. Confirm another player's input still works when one disconnects, including a disconnect while vibrating or holding a release-only binding.
- Reconnect that device and check the buttons, battery, vibration and player assignment. Test minimizing, opening the editor and resuming with all players. Record any unrelated Xbox controllers occupying XInput slots.
- Compare frame times for the same reproducible game scene with and without PadRelay. Test both the minimized state and an action set switch. Record CPU, working set, median frame time and 99th percentile frame time with the same graphics and frame limit. Verify that neither pop-up takes focus.
- On a separate run, check the optional Steam Input mode, including switching modes with multiple controllers connected.

## Installer and releases

### PadRelay 2.0 and later

The main release covers Windows and Linux. Use a clean checkout of the reviewed commit, including the pinned SDL submodule. Follow the [desktop build requirements](../rust/README.md#build-from-source) and [package checks](../rust/qa/README.md). Keep each platform’s existing package identifiers so preview users can upgrade in place.

1. Set the version in the Rust manifest, lockfile, installer, notices, site and download links. Check the tag and all four upgrade filenames against the previous version’s updater.
2. Run `rust/Package-Preview.ps1` on Windows with WSL. Alternatively, run it with `-WindowsOnly` and run `bash rust/Package-Preview.sh` in a separate clean Linux checkout of the same commit. For separate builds, copy the complete `dist/rust-next-linux-packages` directory into the Windows checkout, including `package-revision.json`. Each build records the hashes and commit for staging.
3. From the repository root, fetch the two targets once and stage the downloads using Python 3.11 or newer. Replace `REVIEWED_COMMIT` with the full reviewed Git hash.

   ```powershell
   cargo fetch --manifest-path rust/Cargo.toml --locked --target x86_64-pc-windows-msvc --target x86_64-unknown-linux-gnu
   python -B rust/packaging/release.py --expect REVIEWED_COMMIT
   ```

   The staging step works offline. It verifies the package receipts and checksums, reads committed blobs for PadRelay and SDL, verifies each selected crate against Cargo.lock and reopens the ZIP to check every entry. Use `--source-only` to build just the source archive and its checksum. Use `--output` to select a new directory.
4. Check the six assets in `dist/PadRelay-vX.Y.Z` for the correct version, credits and private data. Put the Windows installer, three Linux packages, complete source ZIP and `SHA256SUMS.txt` on the draft tagged `padrelay-next-vX.Y.Z`. Use **PadRelay** as the display name and retain the `PadRelay-Next-` filenames for earlier updaters. Link the earlier releases under **PadRelay Legacy**.
5. Compare the uploaded digests with the local files. Confirm that the tag points to the reviewed commit. Fast-forward `main` to that commit and publish the stable release as Latest. If the branches have diverged, review and rebuild the merged revision before publishing.
6. Verify anonymous downloads, updates from the previous builds, and no repeat offer on the new build. Check the download links after the public site deploys from `main/docs`. Use pinned links for Legacy downloads. Old links that requested the Legacy installer from Latest will no longer resolve.

### PadRelay Legacy

Maintainers can run the [Windows release build](https://github.com/DeusesPR/PadRelay/actions/workflows/windows.yml) on demand. It verifies LLVM-MinGW, builds from the selected revision on a GitHub-hosted runner, runs tests, checks the source package and saves only the unsigned PadRelay executables. It cannot sign or publish. See the [Code signing policy](signing.md).

Use Inno Setup 6.7 with `ISCC.exe` on PATH, or pass its full path with `-Iscc`. The probes use temporary files and disposable programs. They do not install the app or launch the driver. The optional online driver test downloads the pinned upstream installer and verifies its hash.

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\installer\tests\Test-TritonReconnect.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\installer\Test-CheckFiles.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\installer\Test-InitialSettings.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\installer\Test-Driver.ps1 -Online
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\installer\Build.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\installer\Source.ps1
```

1. Update the version in `installer/PadRelay.iss`, `cmd/padrelay/padrelay.rc`, the site, notices and release documentation. Keep the setup AppId and update asset name stable. Retain the GPL and dependency credits.
2. Build from a clean release commit with the exact pinned SDL tree. Run the developer build, race tests and installer probes. Check upgrades and real hardware on a suitable Windows PC. Disclose checks that are still pending.
3. To sign, use a trusted code-signing certificate with a private key in the Windows certificate store and the Windows SDK. Supply its thumbprint to `Build.ps1 -CertificateThumbprint`. The script timestamps and checks signatures. Keep private keys and credentials out of the repository. Without a certificate, disclose that binaries are unsigned.
4. Use `padrelay-vX.Y.Z` for Windows and `linux-vX.Y.Z` for Linux. Label both **PadRelay Legacy** and leave Latest on the main desktop edition. Include the installer or packages, matching Legacy source, checksums and any accompanying media. Review all staged files for private data.
5. Verify anonymous downloads and SHA-256 against local files. Confirm that Legacy clients see only their own release series. For example, the [Legacy 1.2.2 installer](https://github.com/DeusesPR/PadRelay/releases/download/padrelay-v1.2.2/PadRelay-Setup-x64.exe) always points to that version.

The updater reads stable release metadata from `DeusesPR/PadRelay`. Forks distributing their own binaries should change `update.DefaultRepo`, publisher URLs and site links. The test API override accepts loopback addresses only. The app checks the release URL, digest and size and asks before installing. A digest protects integrity relative to the release. It does not establish the publisher’s identity.

## Cross-platform checks

Run `cmake -S portable -B build/portable`, `cmake --build build/portable --config Release` and `ctest --test-dir build/portable -C Release --output-on-failure` to exercise the C++ mapping engine without controller hardware. The portable workflow covers Windows, Linux and both Intel and Apple silicon Macs. It does not build a macOS driver or app.

On Windows, run `tools/Test-Exchange.ps1 -Distribution Ubuntu` with your WSL distribution name and the [Linux desktop dependencies](../linux/README.md). Add `-LinuxBinary /path/to/padrelay` to verify the saved profile with the compiled Linux relay too. The test uses a temporary Windows layout, edits it in the Linux profile model, and validates the JSON returned to the Windows importer.
