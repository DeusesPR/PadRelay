# PadRelay for Linux — Third-Party & License Notices

PadRelay for Linux is free software distributed under the **GNU General Public License, version 3 or later (GPL-3.0-or-later)**. See `licenses/PadRelay/LICENSE.txt` and `licenses/PadRelay/NOTICE.md` for full terms and upstream project credits.

PadRelay is based on [SISR](https://github.com/Alia5/SISR) by Peter Repukat (Alia5), copyright (C) 2025-2026 Peter Repukat. PadRelay changes and the native Linux edition are copyright (C) 2026 PadRelay contributors. PadRelay comes without warranty.

PadRelay is an independent project and is not affiliated with Valve Corporation or Microsoft Corporation. Steam and Steam Controller are trademarks of Valve Corporation. Xbox is a trademark of Microsoft Corporation.

## Components included in the Linux x86_64 packages

1. **Simple DirectMedia Layer (SDL3)**
   - Pinned revision: `ea3042350d3aac4b83ae83047185ba703d8f0a5c` (submodule `deps/SDL`)
   - Copyright (C) 1997-2026 Sam Lantinga, distributed under the **zlib license** (`licenses/SDL3/LICENSE.txt`).
   - Built statically into `bin/padrelay` with PadRelay's two receiver patches applied to a temporary build copy:
     - `installer/patches/triton-reconnect.patch` (resets controller state on reconnect, handles failed rumble writes, corrects 16-bit IMU timestamp wrap)
     - `installer/patches/triton-guide.patch` (preserves actual Steam button release timing)
   - SDL3 includes embedded components used in the Linux build, including **HIDAPI** (`licenses/SDL3/hidapi/`) and **Sun's fdlibm** (`licenses/SDL3/fdlibm.txt`).

2. **Linux system runtime libraries**
   - `bin/padrelay` dynamically links only standard Linux system libraries (`libc`, `libm`, `libstdc++`, `libgcc_s`) provided by the host distribution, and SDL3 optionally loads `libudev.so.1` at runtime via `dlopen` (with `inotify` fallback).
   - Virtual controllers are created through the standard Linux kernel `uinput` interface (`<linux/uinput.h>`).
   - The desktop interface (`gui/main.py`, launched via `padrelay-gui`) uses the host distribution's Python 3, GTK 3, PyGObject (GI), and Cairo libraries (`python3-gi`, `python3-gi-cairo`, `gir1.2-gtk-3.0` on Debian/Ubuntu; `python3-gobject`, `python3-cairo`, `gtk3` on Fedora/RHEL).
