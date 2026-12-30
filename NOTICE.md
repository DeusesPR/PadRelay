# PadRelay 2.3.2

PadRelay is a modified version of [SISR v0.6.2](https://github.com/Alia5/SISR/blob/v0.6.2/README.md#L77-L97) (Steam Input System Redirector) by Peter Repukat (Alia5). SISR and [VIIPER v0.9.0](https://github.com/Alia5/VIIPER/blob/v0.9.0/README.md#L185-L203) are copyright © 2025–2026 Peter Repukat. PadRelay changes are copyright © 2026 PadRelay contributors.

**Modified 30 December 2026 for PadRelay 2.3.2 by the PadRelay contributors.** The 3D viewer now draws a continuous grip texture around the rear buttons and keeps their lettering clear.

**Modified 29 December 2026 for PadRelay 2.3.1 by the PadRelay contributors.** This release adds favorite layouts, Xbox input recovery, and a 3D view for an optional, separately licensed controller model.

**Modified 19 December 2026 for PadRelay 2.0.10 by the PadRelay contributors.** The Test mode reminder can resume saved controls with a mouse click or the right trackpad and R2 on Windows and X11.

**Modified 19 December 2026 for PadRelay 2.0.9 by the PadRelay contributors.** The update screens now size the form to its contents and keep the scrollbar clear of the buttons.

**Modified 19 December 2026 for PadRelay 2.0.8 by the PadRelay contributors.** The normal Windows app now groups optional controller sign-in and desktop controls under Experimental features. These controls include keyboard and pointer input at sign-in, trackpad control after unlock on the stock layout and a wake support check.

**Modified 19 December 2026 for PadRelay 2.0.7 by the PadRelay contributors.** Windows users can update or start the optional sign-in controller service from Check setup. PadRelay waits for the old service to exit, retries files still in use, checks that the service starts and shows any error beside the action.

**Modified 19 December 2026 for PadRelay 2.0.6 by the PadRelay contributors.** Check setup on Windows can install the usbip-win2 driver or remove PadRelay Legacy: PadRelay downloads and verifies the Setup of its own version, Setup asks only that question, and PadRelay reopens on Check setup when it is done. PadRelay asks once whether to remove a PadRelay Legacy copy that is still installed. Yes/No questions on Windows now appear in front of the editor instead of staying hidden.

**Modified 19 December 2026 for PadRelay 2.0.5 by the PadRelay contributors.** In-app updates on Windows now run Setup with only a progress window and reopen PadRelay when done (or reopen the unchanged copy after a canceled update), manual upgrades skip the pages already answered, installing waits while a game is being played, the update page shows what is new and the result of the last update with its setup log, a relaunched PadRelay takes over from an editor that is still closing, and the calibration plots no longer move while live readings change.

**Modified 18 December 2026 for PadRelay 2.0.4 by the PadRelay contributors.** Windows Setup and uninstall now close a running desktop PadRelay automatically (tray, sign-in session and relay), with a clean quit request for 2.0.4 and later that keeps unsaved editor changes, a gentle close for older versions that releases virtual controllers first, and a prompt instead whenever a PadRelay window, terminal session or game started through the Steam launch option is running.

**Modified 18 December 2026 for PadRelay 2.0.3 by the PadRelay contributors.** Added one-click verified in-app update download and setup hand-off with clean relay shutdown and UAC-cancel recovery on Windows, verified Linux package opening and `.tar.gz` folder handling, unsaved-edit download guard, sign-in HID backoff and cold-attach recovery, preserved analog tuning on preset/import, Linux Couch Pack media-key presets and OSK label, held-button restoring guard for OSK/Big Picture, clearer While held vs Toggle on / off shortcut wording, extended Windows media VKs, and parented file dialogs.

**Modified 18 December 2026 for PadRelay 2.0.2 by the PadRelay contributors.** Added Couch Pack editable starter presets, Windows and media keys, On-Screen Keyboard and Steam Big Picture actions, improved Windows sign-in controller defaults (D-pad PIN highlight navigation, R2 mouse click, modifier-ordered OSK toggle), and automatic PadRelay Legacy cleanup during Windows Setup.

**Modified 18 December 2026 for PadRelay 2.0.1 by the PadRelay contributors.** Added opt-in experimental Windows sign-in and lock-screen controller support with an isolated local service and on-demand loopback USB/IP HID PIN and pointer input.

**Modified 17 December 2026 for PadRelay 2.0.0 by the PadRelay contributors.** PadRelay now uses a shared Rust and Slint editor, layout format and mapping engine on Windows and Linux. It includes native Rust Xbox output, additional mouse and gyro controls and a Linux controller access helper. The earlier implementations remain available as PadRelay Legacy. See the [Windows package notices](rust/packaging/windows/THIRD-PARTY-NOTICES.txt) and [Linux package notices](rust/packaging/linux/NOTICE-LINUX.md) for the components and terms of the distributed binaries.

**Modified 12 December 2026 by the PadRelay contributors.** We changed controller event handling and report delivery, replaced the browser interface with a Windows tray app and profile editor, and added direct controller input, game profiles, a mapping tester, update checks and a per-user installer. We added portable layout sharing, up to four controller outputs, battery warnings, action set feedback and a first-run guide. We reduced idle work and editor memory use and changed how the Xbox output queue handles quick presses. We retained SISR’s Steam Input integration. Our local adapter in `internal/viiperembed` runs VIIPER’s server in the same process on loopback addresses.

**GNU General Public License, version 3 or later (GPL-3.0-or-later).** You can use, share and modify PadRelay under the [license terms](LICENSE.txt). It comes without warranty, including any implied warranty of merchantability or fitness for a particular purpose. Third-party components retain their own notices and terms.

**Modified 13 December 2026 for 1.2.0 by the PadRelay contributors.** Added a Linux command-line preview, player profile selection, calibration, local backups and editor history. Updated input diagnostics, feedback and update checks.

**Modified 13 December 2026 for 1.1.2 by the PadRelay contributors.** Added a second button press to return to play, daily checks while running and an in-app update indicator.

**Modified 13 December 2026 for 1.1.1 by the PadRelay contributors.** Added a controller shortcut for opening the editor and refined the markers for active mappings.

**Modified 13 December 2026 for 1.1.0 by the PadRelay contributors.** We simplified button mapping, action set shortcuts, saving and layout sharing. We updated Test to simulate set changes and report repeated presses, corrected trigger behavior and scrolling, and shared the controller artwork decode across editor sizes.

In 1.0.1 we fixed the test panel redraw, added a setup choice for update checks and changed how Steam Input requests permission for local debugging.

## Source for this release

Download [PadRelay-v2.3.2-source.zip](https://github.com/DeusesPR/PadRelay/releases/download/padrelay-next-v2.3.2/PadRelay-v2.3.2-source.zip) for the [Windows and Linux release](https://github.com/DeusesPR/PadRelay/releases/tag/padrelay-next-v2.3.2). It includes the [tagged code](https://github.com/DeusesPR/PadRelay/tree/padrelay-next-v2.3.2), build and installer scripts, artwork, pinned SDL tree and Rust crate archives for both desktop targets. GitHub’s automatic source archives omit the submodule contents and dependency sources.

`SOURCE-REVISION.txt` identifies the PadRelay and SDL commits. See the [build instructions](rust/README.md#build-from-source), `rust/Cargo.lock` and `dependency-sources/SHA256SUMS.txt` in the source ZIP. The release packages include the GPL text and third-party notices under `licenses`.

PadRelay Legacy has separate source downloads for [Windows 1.2.2](https://github.com/DeusesPR/PadRelay/releases/download/padrelay-v1.2.2/PadRelay-v1.2.2-source.zip) and [Linux 0.3.1](https://github.com/DeusesPR/PadRelay/releases/download/linux-v0.3.1/PadRelay-linux-0.3.1-source.tar.gz).

## Windows components

- **[Simple DirectMedia Layer](https://github.com/libsdl-org/SDL/tree/ea3042350d3aac4b83ae83047185ba703d8f0a5c)** is copyright © 1997–2026 Sam Lantinga, distributed under the zlib license. PadRelay builds a modified `SDL3.dll` from this revision. The [receiver patch](installer/patches/triton-reconnect.patch) resets controller state at reconnect, handles failed vibration requests and corrects motion timing. The [Steam button patch](installer/patches/triton-guide.patch) preserves the actual release time for short taps. The unmodified upstream files remain in `deps/SDL`.
- SDL includes work from HIDAPI, yuv2rgb, Microsoft GameInput, Valve, the Khronos Group, Mesa, Sun’s fdlibm, stb_image and miniz. Their notices are in `licenses/SDL3` and the original SDL source files.
- **[usbip-win2 v.0.9.8.1](https://github.com/vadimgrn/usbip-win2/tree/55e1fa7f0c2157017b02dc1f3236e98169a535e4)** is copyright © 2021–2026 Vadym Hrynchyshyn, distributed under BSD-2-Clause. If the driver is needed, Setup verifies a separate [upstream installer](https://github.com/vadimgrn/usbip-win2/releases/tag/v.0.9.8.1) from the same folder or a download. The driver installer is outside the PadRelay packages.
- The Windows installer uses [Inno Setup](https://jrsoftware.org/isinfo.php) by Jordan Russell and Martijn Laan. The app is built with Rust and Slint. Its SDL library is built with [LLVM-MinGW](https://github.com/mstorsjo/llvm-mingw/tree/20261202). These tools are separate downloads. The compiled programs include LLVM runtime code under Apache-2.0 with LLVM exceptions and MinGW-w64 runtime components under the terms in `licenses/LLVM` and `licenses/MinGW-w64`.

## PadRelay Legacy for Windows and the optional Go bridge

The Legacy Windows app uses [Go 1.27.4](https://github.com/golang/go/tree/go1.27.4) and links the VIIPER server under GPL-3.0-or-later. The following direct and indirect dependencies are used in Legacy. Its Go runtime and module notices are under `licenses/Go`. PadRelay uses native Rust output by default.

| Component | Credits | Terms |
| --- | --- | --- |
| Go runtime and standard library, `golang.org/x/crypto`, `x/exp`, `x/sys` | The Go Authors | BSD-3-Clause and patent grants |
| `fyne.io/systray` | Fyne and systray contributors | Apache-2.0 |
| `alecthomas/kong`, `alecthomas/kong-toml` | Alec Thomas | MIT |
| `coder/websocket` | Coder | ISC |
| `go-ole/go-ole` | Yasuhiro Matsumoto | MIT |
| `godbus/dbus/v5` | Georg Reinke and Google | BSD-2-Clause |
| `pelletier/go-toml` | Thomas Pelletier, Eric Anderton and Google LLC | MIT and Apache-2.0 |
| `shirou/gopsutil/v4` | WAKAYAMA Shirou and The Go Authors | BSD-3-Clause |
| `yusufpapurcu/wmi` | Stack Exchange and contributors | MIT |
| `gopkg.in/yaml.v3` | Canonical Ltd and Kirill Simonov | Apache-2.0 and MIT |

The source archive also carries packages for other platforms, including purego, plan9stats, perfstat, go-sysconf and numcpus. Their licenses accompany the files in `vendor`.

Kong includes code from camelcase and go-algs. gopsutil includes code from ntgo and [mackerel-agent](https://github.com/mackerelio/mackerel-agent/blob/master/LICENSE) (Apache-2.0). The YAML library includes code from mgo/bson. The Apache-2.0 text is included with systray. Further notices follow below.

## 3D controller files

The GPL-3.0 software includes the viewer code. The optional controller files have a separate license. The [Steam Controller exterior CAD and drawings](https://gitlab.steamos.cloud/SteamHardware/SteamController/-/tree/e10919b4b86249817aaca1160aa136ef5622c533) are © 2026 Valve Corporation. PadRelay contributors simplified and shaded the exterior for the app and web viewer. The older Blender study combines photo outlines with dimensions from Valve’s references.

The CAD, drawings and both models are licensed under [CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/) for noncommercial use. Retain attribution and license information, describe changes and share adaptations under the same terms. Valve does not sponsor or endorse PadRelay. See [Valve’s terms](https://deusespr.github.io/PadRelay/controller/model/license.txt) and the [display model credits](https://deusespr.github.io/PadRelay/controller/model/CREDITS.txt).

## Artwork and names

The controller illustrations were supplied for use in this project. The demo uses PadRelay’s own interface, simulated input, fictional sample games and an original synthesized soundtrack. The demo and its music are provided under the same GPL-3.0-or-later terms as PadRelay. Steam and Steam Controller are Valve products. Steam is installed separately. Trademarks belong to their respective owners. PadRelay is an independent project.

<details>
<summary>Additional notices for code included in Go dependencies</summary>

**[camelcase](https://raw.githubusercontent.com/fatih/camelcase/v1.0.0/LICENSE.md)**

```
The MIT License (MIT)

Copyright (c) 2015 Fatih Arslan

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

**[go-algs](https://raw.githubusercontent.com/daviddengcn/go-algs/fe23fabd9d0670e4675326040ba7c285c7117b4c/LICENSE)**

```
Copyright (c) 2013, Yi DENG
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE LIABLE FOR
ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
(INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

The views and conclusions contained in the software and documentation are those
of the authors and should not be interpreted as representing official policies,
either expressed or implied, of the FreeBSD Project.
```

**[ntgo](https://raw.githubusercontent.com/ntrrg/ntgo/v0.8.0/LICENSE)**

```
The MIT License (MIT)

Copyright (c) 2018 Miguel Angel Rivera Notararigo

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

**[mgo/bson](https://raw.githubusercontent.com/go-mgo/mgo/a6b53ec6cb22a3699387a57a161566f9402ee85b/LICENSE)**

```
mgo - MongoDB driver for Go

Copyright (c) 2010-2013 - Gustavo Niemeyer <gustavo@niemeyer.net>

All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE LIABLE FOR
ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
(INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

</details>
