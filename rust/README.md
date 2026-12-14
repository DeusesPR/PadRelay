# PadRelay Next

This development branch builds one Rust and Slint editor for Windows and Linux. For everyday play, use the [current releases](https://github.com/DeusesPR/PadRelay/tree/main). Quit any other controller relay before testing Next.

## Try the editor without a controller

1. Click **View** under the front of the controller and choose **Switch sets**.
2. Name the set, keep the instant hold setting and choose **Edit buttons**.
3. Click **L4**, choose **Xbox X** and select **Rapid**.
4. Open **Test**. Click **View**, then **L4**. The active set changes and the press count rises. Click **View** again to return to Base while L4 stays down. **Release all & reset** clears the simulation.
5. Choose **Save changes** to keep the draft. With a controller and the output driver ready, **Save & play** starts the relay and minimizes the window. Restore it and choose **Edit** to pause game input.

Test and gameplay use the same mapper. Test keeps game, keyboard and mouse output paused. Use `--offline` to try the editor without opening any controller.

Use **Add game** to choose a game and its starting controls. Automatic selection follows the foreground executable on Windows and a running game on Linux. **Tools → Player profiles** lets each of four players use a different saved profile for the session. You can also assign **PadRelay → Open PadRelay editor** to a controller button. When the editor has no unsaved changes, press the button again to return to play.

**Layouts & sharing** exchanges compatible Xbox, keyboard and mouse actions and one or two-button set shortcuts in PadRelay JSON. Choose a new filename when exporting. Keep the originals of layouts from the current releases. This version cannot yet represent every analog setting or custom alert.

Next stores profiles separately in `PadRelay-Next/preferences.json` under `%APPDATA%` on Windows or `$XDG_CONFIG_HOME` (normally `~/.config`) on Linux. **Tools → Restore a backup** opens a recent save as an editable draft. The editor keeps up to three local copies.

## Build from the repository root

Use a current stable Rust toolchain and a checkout of this branch with the pinned SDL submodule.

```sh
git submodule update --init deps/SDL
cargo test --manifest-path rust/Cargo.toml --locked --no-default-features
```

The core tests need neither a controller nor a virtual driver. The desktop builds below also test loading the patched SDL library.

### Windows x64

Use Rust MSVC with Visual Studio C++ build tools, Go, LLVM-MinGW, CMake and Ninja. Put the LLVM-MinGW tools including `x86_64-w64-mingw32-clang` and `llvm-readobj` on PATH.

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File rust/Build.ps1
.\dist\rust-next\PadRelay-Next.exe
```

Use `-RebuildSDL` to refresh the cached SDL DLL. Windows Xbox output uses the [Go bridge](bridge/README.md) and an existing usbip-win2 driver. The script does not install a driver. Keep the DLLs next to the executable.

### Linux x86-64

Use a Linux checkout with Bash, Git, CMake, Ninja, a C/C++ toolchain, pkg-config, libudev development headers and a desktop session with the X11 or Wayland libraries. On Ubuntu with X11, include `libxkbcommon-x11-0`. See the [Linux setup guide](../linux/README.md) for controller and uinput permissions. Run the app as your desktop user.

```sh
bash rust/build-linux.sh
./dist/rust-next-linux/padrelay-next
```

## Verification and remaining work

The tests cover simulated mapping, reconnection, short taps, trigger travel, rapid timing, action set changes, layout validation and virtual device report encoding. Windows bridge tests use a loopback USB host. Physical controller input, in-game output, wireless reconnection and real motor feedback still need end-to-end checks on both systems.

The current releases still provide features missing here, including per-axis tuning, custom alerts, Steam layout conversion, installers and automatic updates. There is no macOS output backend yet.

The Rust package uses GPL-3.0-only. See the [license](../LICENSE.txt), [project notices](../NOTICE.md) and [Windows adapter credits](bridge/README.md). These scripts produce local development builds.
