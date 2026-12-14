# PadRelayBridge (Optional Windows Xbox Output Bridge)

`PadRelayBridge.dll` is an **optional, GPL-3.0-or-later** Go `c-shared` DLL adapter that connects PadRelay's Rust Windows output module (`rust/src/windows_output.rs`) to PadRelay's embedded VIIPER host (`internal/viiperembed`) and local Xbox 360 virtual controller endpoint (`input/viiperdevice.NewLocalXbox`).

## Licensing and Upstream Credits

This bridge is licensed under the **GNU General Public License, version 3 or later (GPL-3.0-or-later)** because it statically links VIIPER v0.9.0 and PadRelay's embedded VIIPER packages.

- **SISR v0.6.2** (Steam Input System Redirector) and **VIIPER v0.9.0**: Copyright © 2025–2026 Peter Repukat (Alia5), licensed under GPL-3.0-or-later.
- **PadRelay**: Copyright © 2026 PadRelay contributors, licensed under GPL-3.0-or-later. See the repository root `LICENSE.txt` and `NOTICE.md`.
- **usbip-win2** (external Windows virtual USB/IP driver prerequisite): Copyright © 2021–2026 Vadym Hrynchyshyn, licensed under BSD-2-Clause. Installed and managed separately by the user.
- **Go runtime / standard library and `golang.org/x/sys`**: The Go Authors (BSD-3-Clause).
- **LLVM-MinGW / MinGW-w64 runtime**: Compiled Windows x64 DLLs include LLVM runtime components (Apache-2.0 with LLVM exceptions) and MinGW-w64 runtime components.

**Optional bridge note:** `PadRelayBridge.dll` is loaded dynamically at runtime by `rust/src/windows_output.rs` only when Windows Xbox virtual output is opened. When `PadRelayBridge.dll` is not distributed or not present next to the executable, the Rust binary builds without Go/cgo and reports the bridge as unavailable rather than crashing. Whenever `PadRelayBridge.dll` is distributed, GPL-3.0-or-later terms (including corresponding source availability, license text, and upstream notices) apply.

## Architecture and Behavior

- **Nested Go module**: `rust/bridge/go.mod` is a separate nested module with local `replace` directives to `../../internal/viiperembed` and `../..`, so running `go test ./...` at the repository root is unaffected.
- **Reuses existing driver only**: Before starting VIIPER or attaching a device, the bridge performs a read-only Windows SetupAPI check for an active `usbip-win2` VHCI interface (`{B4030C06-DC5F-4FCC-87EB-E5515A0935C0}`). It **never** installs, modifies, or starts any driver or service.
- **4 slots, on-demand**: Supports up to 4 concurrent virtual Xbox 360 controllers (`slot` `0..=3`). Loading the DLL starts nothing; the embedded VIIPER loopback server and virtual USB bus start lazily on the first `open`, are shared across active slots, and shut down automatically when the last slot closes (or on `padrelay_bridge_shutdown`).
- **Reconnects**. Each slot attaches on a worker thread. If the USB/IP client disconnects, the relay reopens that slot and sends the current controller state. It discards taps made entirely during the outage. An unsuccessful attach retries after two seconds while other controllers remain available.
- **Shutdown**. Closing a slot requests a neutral report and waits up to 75 ms for a successful USB/IP write. A blocked or absent client can time out. A completed write confirms transport delivery only. Driver attachment has a ten-second deadline and shutdown requests cancellation.
- **Trusted DLL loading**: `rust/src/windows_output.rs` loads `PadRelayBridge.dll` strictly from the absolute directory containing the current executable, rejects symlinks/reparse points, and uses `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32` to avoid `PATH`/CWD DLL search hijacking.

## Input and Feedback Encoding

- **Buttons (`u64`)**: Bit `0` is unused; bits `1..=17` map in order to:
  `1:a, 2:b, 3:x, 4:y, 5:lb, 6:rb, 7:ls, 8:rs, 9:back, 10:start, 11:guide, 12:up, 13:down, 14:left, 15:right, 16:lt, 17:rt`.
  Bits `16` and `17` force `LT`/`RT` to full press (`255`).
- **Axes (`[i16; 6]`)**: SDL order `[LX, LY, RX, RY, LT, RT]` with Y positive down.
  - `LY` and `RY` are inverted to Xbox 360 Y positive up with normalized travel preserved at both endpoints.
  - `LT` and `RT` clamp negative values to `0` and scale `0..=32767` to `0..=255`.
- **Feedback (`Option<(u16, u16)>`)**: Non-blocking latest-wins poll returning `(low, high)` rumble motors scaled from Xbox 360 `0..=255` via `* 257` (`0..=65535`).

## C ABI Exports

- `uint32_t padrelay_bridge_abi_version(void)` — returns `1`.
- `int32_t padrelay_bridge_open(uint32_t slot, uint64_t *out_handle, char *err_buf, size_t err_cap)`
- `int32_t padrelay_bridge_submit(uint64_t handle, uint64_t buttons, const int16_t *axes, char *err_buf, size_t err_cap)`
- `int32_t padrelay_bridge_feedback(uint64_t handle, uint16_t *out_low, uint16_t *out_high)` — returns `1` when rumble data is available, `0` when none, `< 0` on invalid/closed handle.
- `int32_t padrelay_bridge_close(uint64_t handle)`
- `void padrelay_bridge_shutdown(void)`

## Building and Testing

Use the build script from `rust/bridge` on Windows x64 with Go 1.27+, Git and LLVM-MinGW. It applies [the lifecycle patch](viiper-lifecycle.patch) to a private copy of VIIPER v0.9.0 and enables the DLL exports and transport tests with the `padrelay_usb` build tag. The Go module cache stays unchanged. Use `-Race` for race detection.

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Test
```

To place `PadRelayBridge.dll` directly next to a Rust executable:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -OutDir ..\target\release
```

All Go tests in `bridge_test.go` run driver-free over in-process loopback USB/IP without installing or attaching to any real Windows driver.

## Known Limits

- **Windows x64 only**: Real Xbox output requires Windows x64 with `usbip-win2` already installed and running.
- **Non-unloadable Go runtime**: Go `c-shared` DLLs cannot be safely unloaded with `FreeLibrary` inside a running process because Go runtime background threads remain active. `windows_output.rs` therefore keeps the loaded `Library` handle alive for the process lifetime while still opening/closing virtual controllers and the embedded VIIPER server on demand.
- **No driver installation**: If no slot can attach, the relay returns to the editor.
