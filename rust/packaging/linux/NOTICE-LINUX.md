# PadRelay for Linux — notices for the 2.0.0-rc.1 preview

This file describes the Linux x86-64 preview packages (`padrelay-next`). The repository `NOTICE.md` and `LICENSE.txt` are included unchanged under `licenses/PadRelay/` so the project credits stay with the package. Some entries in `NOTICE.md` apply to the Windows build only. They are not shipped as binaries here.

## Project credits

PadRelay is a modified version of SISR by Peter Repukat (Alia5). SISR and VIIPER are copyright © 2025–2026 Peter Repukat. PadRelay changes are copyright © 2026 PadRelay contributors. PadRelay comes without warranty.

PadRelay is an independent project and is not affiliated with Valve Corporation or Microsoft Corporation. Steam and Steam Controller are trademarks of Valve Corporation. Xbox is a trademark of Microsoft Corporation.

The controller illustrations were supplied for use in this project. The icons in this package are the PadRelay logo from `assets/logo`.

## License of this preview binary

PadRelay project source is **GPL-3.0-or-later**. See `licenses/PadRelay/LICENSE.txt`.

This preview links **Slint 1.19.1**, whose crate license is `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0`. The packages use the **GPL-3.0-only** option. They do not use Slint's proprietary licenses. The combined preview binary is therefore distributed under **GPL-3.0-only**. `rust/Cargo.toml` records that license for the Rust package.

HIDAPI, which SDL3 compiles in, offers GPL-3.0, a BSD-style license, or its original license. Copies are in `licenses/SDL3/hidapi/`. This GPL preview uses HIDAPI under its GPL-3.0 terms.

## Components in this Linux package

1. **PadRelay executable** (`padrelay-next`)
   - Rust package `padrelay` version `2.0.0-rc.1`, built from this repository.
   - The executable looks up `libSDL3.so.0` in its own directory (`current_exe` with that file name). The launcher starts that pair and does not move the executable away from the library.
   - Direct Rust crates and the Slint winit backend are listed with the versions resolved in `rust/Cargo.lock` in `licenses/Rust/VERSIONS.txt`.

   - Slint 1.19.1 uses the GPL-3.0-only option. The application uses winit 0.30.13 for the window backend. See `licenses/Rust/INDEX.md` for the complete build-specific list and linked notice files.
   - The standard library notices are in `licenses/Rust/std/COPYRIGHT-library.html`. Inter by the Inter Project Authors is embedded under the SIL Open Font License 1.1 in `licenses/Rust/Inter/OFL.txt`.

2. **Simple DirectMedia Layer (SDL3)** shared library `libSDL3.so.0`
   - Pinned revision recorded in `SOURCE-REVISION.txt` (the tree prepared by `rust/prepare-linux-sdl.sh`).
   - Copyright © 1997–2026 Sam Lantinga, **zlib license** (`licenses/SDL3/LICENSE.txt`).
   - The Linux build script compiles a shared library with PadRelay's receiver patches applied to a temporary copy using `installer/patches/triton-reconnect.patch` and `installer/patches/triton-guide.patch`. The additional `rust/patches/steam-slot.patch` detects Steam slot changes within the same second and clears stale assignments when Steam removes the slot file. The `rust/patches/triton-linux-access.patch` change lets the reader discover a newly attached controller when desktop permissions arrive. X11 and Wayland are turned off in that SDL build. HIDAPI joystick support is on. libusb is off.
   - SDL3 includes HIDAPI (`licenses/SDL3/hidapi/`) and Sun's fdlibm (`licenses/SDL3/fdlibm.txt`).
   - The library is loaded by path from beside the executable. It is not the distribution's SDL package.

3. **System libraries, not bundled**
   - The executable is dynamically linked with glibc, libgcc_s, libm, and fontconfig. fontconfig brings the distribution's freetype, expat, libpng, zlib, and brotli.
   - At runtime the editor also loads, when present, libxkbcommon, libxkbcommon-x11, libwayland-client, libX11, libX11-xcb, libXi, libXcursor, and libdbus-1.
   - SDL opens libudev when the distribution provides it, for hidraw enumeration.
   - Virtual controllers use the kernel `uinput` interface. The package adds a session `uaccess` rule. It does not install a kernel driver.

## Not in this Linux preview

- The Windows USB/IP endpoint, the optional Go bridge and the usbip-win2 driver.
- The stable Linux C++ `padrelay` binary, its Python GTK editor, and that package's install paths.

Physical controller input, in-game output, wireless reconnection, and real motor feedback still need end-to-end checks on hardware.
