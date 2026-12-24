# Controller checks

## Layout compatibility

Run `cargo test --manifest-path rust/Cargo.toml --locked --no-default-features --test exchange` from the repository root. The test imports equivalent Windows JSON and Linux configuration files, exports each through the same code as the editor, and reopens both copies. A 60 ms tap and a 190 ms hold exercise 1,372 combinations of output and press behavior. The expected on/off times come from a comparison with the previous Windows and Linux mappers at 10 ms intervals. The test also checks both actions of a dual mapping on all 48 input sources. It uses saved expectations and needs no controller or previous build.

The combined package task also exchanges real files between the staged Windows and Linux apps. To repeat just this check after building both, run `python -B rust/qa/transfer.py` from the repository root on Windows with WSL. Each app uses an empty, temporary profile folder on its own file system.

Windows exports an older-compatible layout. Linux imports it, changes the left stick to radial response, adds a long press and a gyro shortcut, then sends the new format back. Both apps must reproduce each file byte for byte under the same name. Simulated presses check the Steam editor action, Rapid timing, a dual keyboard and mouse action, a delayed two-button shortcut, two-stage trigger behavior, stick direction and the new long press. The gyro must require both a right trackpad touch and R4's two mapped actions. No controller or desktop input is sent.

## Pointer movement and gyro activation

Run `cargo test --manifest-path rust/Cargo.toml --locked --test mouse --test gyro --test axes` to check swipes, sample timing, slow and fast turns, both trackpads driving either stick, and held, paused and toggled shortcuts.

Run `python -B rust/qa/gyro.py rust/target/debug/padrelay.exe` after building Windows. On Linux use `python3 -B rust/qa/gyro.py rust/target/debug/padrelay --x11`, adjusting the executable path if you use a separate Cargo target directory. The test captures a key in the real editor, combines it with a touch, and checks the saved shortcut. Add `--scale 1.5` for high DPI or `--output DIRECTORY` for screenshots. The optional X11 check holds keys and mouse buttons on a private Xvfb server and checks the reader and Play with a shortcut already held. A held shortcut must leave Toggle off and a new controller press must still complete a mixed shortcut.

## Switch between a game and an unsaved draft

Run `python -B rust/qa/app_switch.py --output dist/switch-check` on Windows or use `python3` on Linux. These checks use a private Windows desktop or an Xvfb server with a second window acting as the game. The temporary build substitutes a local USB/IP peer on Windows and a report recorder on Linux. It does not inject desktop events into a user session. The private Windows desktop supplies the foreground window for the test when Windows returns no interactive foreground window there.

Start in Play without a controller. Connecting Pad 1 must show one corner notice before the first press. If a game keeps focus after a Steam press, Xbox A must work while Steam is held and after a delayed restore behind the game. Accept the next request, then press Steam again to resume. Take focus back before the service acknowledges Pause and verify that the next button still reaches the game. Cancel a pending request with a second tap.

At 800 × 400, **Discard & play…** must ask for confirmation, preserve the saved file and return to a clean editor. Recreate the edit and use **Save & play** from the keyboard. On Windows, send Right Arrow between focus loss and restoration to the private test window. Both the file and virtual Xbox output must show the new mapping.

Click the dimmed background and press Tab to focus **Cancel**. Check that Left Arrow wraps from Cancel to Discard. In the confirmation, click the explanation and press an arrow key to focus **Back**. Keyboard navigation must stay inside the confirmation until Back is selected.

With Xbox Y saved and Xbox X in the draft, switch to an unrelated app, then a saved game. Only the game should receive Y. The first press shows a brief message and leaves the game focused. Reopen the same draft from the taskbar, a second launch, the controller and the Windows tray. **Keep draft & play** must preserve X even after a delayed minimize. **Cancel**, Escape and Enter with initial focus leave the draft intact.

The test also checks an unsaved Rapid binding in another game’s button set, a changed file on disk and reminders on fresh presses in **Test**. A sign-in run stalls the first controller helper. The editor must return and reconnect without launching Steam.

Five fresh launches share one temporary profile. The first three use a normal desktop environment, a leftover Steam metadata path alone and a game ID alone. Only the fourth, a simulated Steam shortcut with both signals, should claim the Steam device. The last desktop launch must return to the original USB controller.

The controller page includes a shortcut back to **PadRelay input** even after **Release controllers**. Switching away from **Advanced** or its walkthrough must leave the game paused. The walkthrough must pause at the current step and leave the controller source and saved profiles alone.

The same test drives **Fix double input** through cancel, selection and launch. Only the native picker’s return value is supplied by the fixture. A small test program verifies the working directory, device filters and explicit launch. The launcher check also covers literal arguments, an existing SDL filter file, the child exit code, and startup before, during and after the session.

## Windows controller shortcut and Xbox reports

Run **Test four Windows players on a private desktop** in the [development workspace](../../tools/PadRelay.code-workspace) or use this command in PowerShell with Python 3.10 or later and Rust MSVC. Run `cargo fetch --locked --manifest-path rust/Cargo.toml` first if the dependencies are missing.

```powershell
python -B rust/qa/windows_session.py
```

Run `python -B rust/qa/test_taskbar_close.py` to check that closing the editor removes its visible window while mapped Xbox input continues. The test reopens it from the tray, closes it while minimized and simulates tray loss to check that the taskbar entry returns.

The test builds a private copy in a temporary directory. The cache stays in `rust/target/qa-windows`. A scripted SDL library supplies four controllers. The test uses loopback USB/IP clients in place of the kernel driver, records the final keyboard and mouse events before Windows receives them, and gives the editor a separate instance lock, settings folder and desktop. The tray thread sends icon operations to a file fixture in place of Explorer. It tests sign-in with a panel, with a failed panel restart and with no panel. It never switches the user's desktop.

The editor and relay run together in PadRelay input mode and in Steam Input mode with both shortcut option orders. The test checks Xbox button and stick reports, a tap, a stick flick and two trackpad swipes completed inside one poll, two players holding the same Space key, one mouse-wheel notch, neutral output on pause, the Steam shortcut on the correct player, rumble, reconnects, and release on exit.

The tray test opens **Player profiles** while Pad 4 holds a key and an Xbox button. It changes Pad 1 to a saved game profile, verifies the new output, restores **All automatic**, and checks that Pad 4 stayed down and the preferences file stayed unchanged. It then simulates a lost tray icon immediately before closing. Both outputs must release.

Look for **Windows relay and controller shortcut checks passed**. Real driver attachment, XInput enumeration and returning focus to a real game on the interactive desktop still need a live check.

## Windows SDL game compatibility

Run `python -B rust/qa/windows_session.py --game` with LLVM-MinGW, CMake, Ninja and the pinned SDL checkout available. A second process opens every gamepad. Its separate test SDL build uses the real joystick filters and Triton driver with a simulated Windows HID provider. Four physical source IDs report A. SDL’s virtual driver supplies the Xbox button state received over USB/IP and an unrelated gamepad. The test checks raw A plus mapped B on an ordinary launch, then mapped B alone with PadRelay input, including after an Xbox reconnect and with an existing SDL allowlist. It checks passthrough while editing and in Steam Input mode. No kernel driver or real game is involved.

The same command also starts the game directly with no SDL filter. Windows enforces file sharing on four scratch paths representing USB, Bluetooth and both puck products. The simulated HID provider preserves metadata-only opens, other controllers and haptic replies. The test holds one outside reader across Play, checks the remaining three pads, closes the reader, then checks all four on the next Play. It verifies that pausing, opting out and force-stopping the relay restore access. This checks Windows handle lifetime and the patched SDL code. Testing the sharing behavior of the physical HID collections requires a controller.

## Linux sign-in and tray focus

Run `python3 -B rust/qa/login_session.py dist/rust-next-linux/padrelay-next` after the Linux build. It starts a private X server, D-Bus and tray panel with a simulated controller library. Sign-in should begin in Play with no visible window. For both tray activation and a second launch, Play must stay active while the window is in the background. The test grants keyboard focus and verifies that Play then pauses. It also checks panel loss, input failure and the opt-in startup shortcut.

## Linux kernel test

This test builds PadRelay in release mode, compiles a scripted SDL input library, and boots them in a temporary x86-64 Linux guest with QEMU. The relay runs as user 1000. Its game-side reader uses evdev. The guest uses a memory filesystem without a disk, a network adapter, a shared directory or any physical controller.

From the repository root on Windows with Ubuntu as your default WSL distribution, run the **Test Linux relay in an isolated Ubuntu guest** task in the [development workspace](../../tools/PadRelay.code-workspace), or use PowerShell.

```powershell
wsl.exe --exec bash rust/qa/ubuntu-guest.sh
```

On Ubuntu, use `bash rust/qa/ubuntu-guest.sh`. You need the [editor build dependencies](../README.md#linux), BusyBox static, cpio, gzip, file and Python 3. The script uses your configured Ubuntu package indexes. It downloads QEMU and a guest kernel into `$XDG_CACHE_HOME/PadRelay-Next` (by default `~/.cache/PadRelay-Next`). Both are extracted there. No new kernel, udev rule or driver is installed on the host. New builds use the same cache or an existing `CARGO_TARGET_DIR`. On Ubuntu 22.04, you can also test the newer kernel with `PADRELAY_GUEST_META=linux-image-virtual-hwe-22.04`.

On other Linux distributions, supply a readable kernel with `CONFIG_INPUT_UINPUT=y`, `CONFIG_INPUT_EVDEV=y`, devtmpfs and initramfs support. Install `qemu-system-x86_64`, then run the following command.

```sh
PADRELAY_GUEST_KERNEL=/path/to/vmlinuz bash rust/qa/kernel-guest.sh
```

The test checks all of the following.

- A saved revision mismatch and denied device permissions restore editing. Retrying after permission changes works in the same session.
- Four Xbox devices appear, and one can use an independent profile. A tap between polls, stick travel and a half-squeezed trigger reach the game-side reader.
- The reader uploads, plays, stops and erases a rumble effect. The simulated SDL library receives the motor commands for the intended player.
- Two players can hold the same keyboard key and mouse button. Disconnecting one preserves the other player's hold.
- Reconnecting, opening the editor with Steam, resuming and pausing release the right outputs. Exiting removes all virtual devices.

Look for **PadRelay kernel relay checks passed** followed by a clean shutdown. The script fails if either is missing. It cannot measure physical latency, device pairing, wireless behavior, actual motor strength or a game's compatibility.

## Direct controller reports

For a test with real SDL and a controller emulated below the HID driver, run **Test Steam Controller reports with the packaged SDL** or use the following command.

```sh
bash rust/qa/ubuntu-guest.sh --hid
```

This runs the kernel checks and loads the guest kernel's HID, generic HID and UHID modules inside the guest. The fixture sends simulated Bluetooth reports for the 2026 controller through the kernel to the same patched SDL build used by the Linux package. It checks the relay's button, touch, stick, trigger, gyro and battery readings, then checks the virtual Xbox gamepad, game rumble returning to both HID motors after a 125 ms delay, the Steam shortcut and disconnect. The guest rejects motor commands that arrive before the requested delay. It needs libudev on the build host. Look for **Real SDL direct HID checks passed**. The Bluetooth radio and physical controller are outside this test.

The HID guest also launches a separate SDL game process as user 1000. It first reproduces raw A and mapped B with the service unavailable. With the service enabled, an ordinary launch must see one Xbox controller with mapped B, all six axes, release and rumble. The same game stays open through a full controller reconnect. The test also covers the optional launch filter, an existing SDL allowlist, service failure, recovery and forced relay exit. Set `PADRELAY_GAME_SDL` to an absolute path to a trusted SDL3 shared library to exercise another game version. The relay always uses the packaged library.

The default diskless initramfs uses SDL’s inotify fallback because there is no udev daemon. The test delays the access service by 80 ms while the game keeps polling. Announcing the Xbox controller too early can cause the game to open the physical pad during that delay. Run `PADRELAY_GUEST_UDEV=1 bash rust/qa/ubuntu-guest.sh --hid` to test desktop-style hotplug with Ubuntu’s `systemd-udevd` and input classification rule inside the guest.

For a full service test on an Ubuntu build host, run `PADRELAY_GUEST_SYSTEMD=1 bash rust/qa/ubuntu-guest.sh --hid`. This boots the installed systemd binary inside the diskless guest and uses the packaged socket and service units. A simulated active login triggers udev’s real seat permission rule. The test checks failed Xbox output, normal launch, hotplug, independent access for four pads, opt-out, pause and crash cleanup. Add `PADRELAY_GUEST_SLOW_SERVICE=1` to delay service startup by one second inside the guest. A game that stays open through the power cycle must still see just the replacement Xbox controller. To inspect device event order, add `PADRELAY_UDEV_TRACE=1`. The guest has no network, shared host directories or physical input devices.

## Find controller

Run `python -B rust/qa/sounds.py --output dist/sound-check` from the repository root on Windows or use `python3` on Linux. Add `--scale 1.5` for 150% scaling. The test uses the same isolated desktop setup, a synthetic 41.5-second WAV, a file picker fixture, a simulated speaker and two scripted controllers. It checks the trim and cancel paths from **Find controller** and the **Controller sounds** editor, plays and stops a preview, verifies the saved clip and original file, and presses Steam on both controllers. Only the selected controller can acknowledge the search. The native file chooser, physical speakers and controllers are outside this check.

For the real-time 30-second test, run `cargo test --locked --test session full_length_clips_finish_on_all_four_transports -- --ignored --nocapture` inside `rust`. It counts every frame sent to simulated USB-C, Bluetooth and both puck types. Use an unloaded machine for this timing test. To test decoding a local file, set `PADRELAY_CHECK_AUDIO_FILE` to its absolute path and run `cargo test --locked --lib sounds::tests::check_local_audio_fixture -- --nocapture`. The test uses a temporary library and does not play the recording.

Run `cargo test --locked --test session` in `rust` for a scripted SDL session. It checks the selected pad, a different player's Steam button, release and re-press, timeout, replacement, busy audio, rejected HID paths, Steam Input fallback and the last stop on exit. The Linux `--hid` guest additionally checks the ring, Steam acknowledgement and streamed audio through the packaged SDL library, then checks normal game output and rumble.

To drive the editor itself, run `python -B qa/locator.py` on Windows. On Linux run `python3 -B qa/locator.py --exe ../dist/rust-next-linux/padrelay-next` after building the preview. Both use isolated desktops, scratch preferences and a scripted controller library. Pass `--scale 1.5 --output DIRECTORY` to keep the captures. The countdown uses wall time, so compare the active frame at the same second. The sound menu's selection highlight uses the system accent.

To export the three original samples, run `cargo run --locked --no-default-features --example chimes -- DIRECTORY` with a new output folder. Import each WAV, compare **Listen on PC** and **Preview once**, then try **Find** and press **Steam**. Check the next press follows the saved mapping. Test USB-C, the wireless puck and Bluetooth separately. The automated tests verify the reports, not acoustic quality or wireless reliability.

The implementation uses the [controller haptic report descriptions](https://github.com/CouchTurtle/sc2-research/blob/main/docs/HAPTICS.md) and the [wireless audio transport notes](https://github.com/FamBoy32-dev/steam-controller-live-haptics). No controller firmware is changed.

## Controller shortcut on X11

Run **Test the controller return shortcut on X11** in the development workspace or use the following command from the repository root.

```sh
bash rust/qa/ubuntu-guest.sh --x11
```

This boots an isolated desktop with Xvfb, Openbox and a game window that reads the virtual Xbox controller. PadRelay runs as a regular user with a temporary game profile. With **Open maximized** enabled, pressing the simulated Steam button must fill the available desktop with the editor. Pressing it again must bring back the game, keep the same Xbox device and retain its A to B remap. The test repeats with a game that minimizes itself on focus loss. A stick flick and a trackpad swipe each return to neutral within a single poll. The game must see both of their mapped button presses.

The guest also minimizes the editor from the title bar, then switches between windows using Openbox. Returning to the editor must release a held button. Switching right back to the game must keep the game focused and the controller connected. The game must receive the next fresh press exactly once.

The test uses the kernel prerequisites plus `xvfb`, `x11-xkb-utils`, `xkb-data`, `util-linux`, `fonts-dejavu-core`, `libxkbcommon-x11-0` and the editor runtime libraries. It extracts Openbox into the private build cache. Look for **PadRelay X11 controller and focus checks passed**.

## Wayland package test

Build the Linux packages first. Run **Test Linux package in an isolated Wayland desktop** in the development workspace, or run the following from the repository root in Ubuntu.

```sh
bash rust/qa/ubuntu-guest.sh --wayland
```

The test verifies the checksum of the local `.deb`, extracts its files and boots a fresh guest with Sway. There is no X11 server. It launches the installed menu command as a regular user and checks the Wayland application ID. A second launch must return to the same window. A virtual pointer inside the guest creates a View shortcut, maps L4 to Rapid Xbox X and saves the layout. The test reads the temporary profile and checks for a redraw. It does not install packages on the host or send the host any pointer events.

A second copy of the packaged executable uses a scripted SDL library on another workspace. A private virtual keyboard supplies the Wayland focus events without sending any keystrokes. Sway switches workspaces while Xbox A is held. The test reads the guest kernel’s virtual controller to check that returning to the editor releases A, resuming the game leaves it released and a fresh press works.

In addition to the kernel test requirements, use `libwayland-dev`, `libwayland-bin`, `libxkbcommon-dev`, `xkb-data`, `fonts-dejavu-core`, GCC and the locked Cargo dependencies. The script caches Sway and Grim alongside QEMU. Look for **PadRelay Wayland desktop checks passed**. These checks exercise the packaged application, independent of any graphics acceleration, portal service, real display scaling or hardware on a player's desktop.

## Reader and mapper cost

Run `python3 -B rust/qa/virtual_input.py` from the repository root with the pinned SDL submodule, Git, CMake, Ninja, a C/C++ compiler and the locked Cargo dependencies cached. On Windows use `python` and the same LLVM-MinGW setup as the SDL build. The script builds a separate copy of SDL containing only the in-process virtual joystick driver and caches it under Cargo's target directory. A revision check guards the test against loading the regular build. No physical controller, host input device or virtual Xbox driver is needed.

The release test runs 20,000 polls after warmup for one, two and four simulated controllers. **neutral** leaves them at rest. **stick_button** moves a stick on each pad every poll and alternates A every 20 polls. The test checks the stick value, every mapped button state and the exact number of button edges. Times in nanoseconds cover the SDL event pump, reader and stock mapper for all active players together. The loop runs without a sleep to measure processing cost. Device I/O, output delivery, UI and scheduling latency are outside the measurement.

For mapper-only time and allocation counts, run `cargo run --release --locked --offline --no-default-features --manifest-path rust/Cargo.toml --example measure -- --csv`.

## Polling and delivery during play

[See the recorded runs](results/README.md#from-simulated-controller-to-game-reader) or summarize your own CSV with `python3 -B rust/qa/polling.py --summary run.csv`.

Run `python -B rust/qa/polling.py --runs 3 --seconds 10` (or `python3` on Linux) from the repository root. The requirements match **Reader and mapper cost**. Capture standard output as CSV. The script runs idle and active scenarios for one, two and four players.

- A separate thread moves the left stick and alternates A on each pad every 4 ms. A virtual-only SDL build publishes the changes. The regular relay uses its play-mode wait, event pump, mapper and Xbox output. Windows connects to a private USB/IP reader. Linux sends evdev batches through a local socket. The test has no desktop mapping or access to real output devices.
- `delivery` starts just before changing the simulated controllers and ends when the reader sees A change. The test requires every button transition. `ge4ms` counts deliveries that take at least one input period. `max_late_ns` reports the producer's worst scheduling delay before a batch starts.
- `work` times the relay poll alone. `interval` measures successive poll start times, including the sleep. All three sets of percentiles use nanoseconds. In idle runs no button changes are expected, so delivery times are zero.
- `core_pct` includes the producer and all reader threads in the process. The Windows CPU counters have coarse resolution over short runs. The final column isolates the polling thread in Windows CPU cycles or Linux thread CPU nanoseconds. Compare it only on the same machine and OS over the same duration. Do not convert cycles to time.

Use this to investigate scheduling and relay behavior. It does not measure Bluetooth, USB hardware, the installed driver, a game engine or display latency.

## Timed delivery

From the repository root, run `python -B rust/qa/delivery.py --runs 5 --seconds 20` (or `python3` on Linux). It invokes the release Rust mapper with the standard layout and simulated readers. Keep stdout for the CSV and stderr for Cargo progress. With no arguments it runs a one-second smoke check per case. No drivers or game are needed.

A button transition and three left-stick samples arrive in a burst on each pad every 4 ms. The clock starts just before each mapper call. The test checks every A transition at the reader. Late bursts run in order. A single reader missing a transition fails the run. See the [recorded results and limitations](results/README.md).

## Editor checks

Run **Check editor controls and screenshots** in the [development workspace](../../tools/PadRelay.code-workspace). Use Python 3.10 or newer. On Linux and in the Ubuntu WSL distribution, install `xvfb`, `python3-xlib` and `libxkbcommon-x11-0` in addition to the build dependencies.

On Windows, the task runs the same workflow in a private Windows desktop and in the default WSL distribution, then compares every RGB pixel. Use these commands from PowerShell to exercise all four display scales. The first command builds from source. The second uses the staged binaries in `dist`.

```powershell
.\rust\qa\Compare-Editors.ps1 -Scale 1,1.25,1.5,2
.\rust\qa\Compare-Editors.ps1 -Packaged -Scale 1,1.25,1.5,2
```

One step uses only the arrow keys, Return and Escape that the D-pad sends. It changes a setting, opens a control, moves through its actions and returns to the same control. On Linux, `bash rust/qa/check-editor.sh 1.5` runs the same checks at 150% scaling. To test a different executable, run `python3 -B rust/qa/editor_ui.py path/to/padrelay-next --output dist/editor-qa/trial`. On Windows, use `python -B` and the path to the Windows executable.

For extra coverage of fine outlines, run `python -B rust/qa/photo.py dist/rust-next/PadRelay-Next.exe --scale 3` on Windows or `python3 -B rust/qa/photo.py dist/rust-next-linux/padrelay-next --scale 3` on Linux. This check accepts 100%, 125%, 150%, 175%, 200%, 225%, 250% and 300%. The 300% capture uses a 3840 × 2160 private desktop on Windows or a larger private Xvfb surface on Linux. Use a lower test scale when Windows cannot capture both label rows.

- Windows creates a private desktop and sends only client messages to the editor process. Linux starts Xvfb on a private display, checks its process ID and keeps the test input on that display.
- Both use a disposable profile folder and `--offline`. They create a View shortcut, map L4 to Rapid Xbox X, open Test, shrink the window, undo all edits, undo that operation, save, reopen and verify the selected set. Linux also checks keyboard search. They move the shortcut to R4, check Cancel, minimize the editor with a new draft and launch a second process. They check that the original window restores and that a 260 ms delay and all existing mappings survive Save. They also check that **Save & play** stays inside the window with unsaved changes, and that **Settings** keeps a clear strip for its scroll bar and scrolls to **Quit**.
- `photo.py` follows each of the 28 visible lines from its outline to the label on the actual editor surface. Hovering the label and the control itself must give identical artwork, including in the pressed state on the private Windows desktop. A white hover outline must leave the original photo visible all the way to the coral connector. It also uses **Test → Front → Movement** to drag the left stick, checks its outline and connector at four positions and verifies that release restores the original photo exactly. In **Both**, it presses each rear paddle and tests both stages of each trigger. It checks the hinge stays in place, a full pull travels further, every moving outline meets its label line and releasing all controls restores the unmarked photo. It then holds five front controls together and checks the artwork moves without coloring the button faces or disturbing the D-pad hub or the opposite stick. A final pass drags each trigger slider back and forth in one gesture, then uses Home and End without clicking again.
- The test checks that moving the pointer keeps a selected paddle's outline intact. It exercises the terminal handoff to the correct game, compares Changes with All controls, then saves an imported copy and reopens it. It checks Cancel, duplicate names, the source file and the active profile before and after Save.
- **Games** opens from the rail at the smallest size. At full size, the test unlinks one of two files, undoes the change, saves another edit and checks that all three game files are intact. Linux also exercises keyboard renaming.
- Two additional scaled laptop sizes check that switching between the three- and four-row action layouts keeps the correct Xbox action and press mode selected, opens the right controller face and leaves room for shortcut markers.
- The 800 × 400 laptop check opens a rear paddle and a face button, verifies the front and back views, checks that Both waits until the panel closes and that every Xbox tile fits. It exercises Test, Guide, Tools and Save. All four players and **All automatic** must be reachable without scrolling. The test selects and clears an override, checks that only the intended profile changed and compares the restored full-size photo with its original pixels.
- Display checks toggle **Open maximized** in Settings and verify it on a private Windows desktop. They also toggle **Reduce motion**, check that it respects a system override and verify restoring the original choice leaves every other preference unchanged. Linux also selects **OLED**. Both restart the editor in OLED, check that the background is fully black and check that display changes leave the profile file byte-for-byte intact.
- The comparison uses 1360 × 810, 1280 × 642, 1092 × 540, 1020 × 640 and 800 × 400 logical pixels. Captures and RGB digests go to `dist/editor-qa`. Compare the same scale, build and UI state. A difference is a reason to inspect the two images. A different system fallback glyph or a slow asynchronous paint can change the digest.

For a separate measurement run `python3 -B rust/qa/editor_cost.py path/to/padrelay-next --runs 5 --idle 10`. The output covers only the offline editor process. Window time ends when its window becomes visible, before all the artwork necessarily finishes. Startup CPU covers launch and the first 1.5 seconds after the window appears. Idle CPU is a percentage of one logical core. Short intervals may fall under the OS accounting resolution. Resident memory is the Windows working set or Linux VmRSS. Add `--sweeps 2` to visit and clear the highlight on each of the 28 controls twice. On Windows, `highlight_cycles` also reports process cycles per highlight and clear. Keep that count separate from elapsed time. Compare matching builds on the same system. The isolated Windows desktop uses four pointer messages per label, and Xvfb uses two. No measurements here include gameplay, controller latency or the compositor.

Add `--resize 3840x2160` for a 4K resize after the idle sample. Choose a release build and repeat on the same machine. `resize_cpu_ms` covers the resize through 1.5 seconds after the request settles, including controller artwork and redraws. `resized_mib` is the process footprint then. `resized_peak_mib` is the highest resident footprint since launch. The requested client dimensions are physical pixels, independent of `--scale`.

Add `--motion --scale 1.5` to exercise **Test → Movement**. In a 1360 × 810 logical window, the pointer steers the left stick in circles, then sweeps L2 through both pull stages. Each drag sends 197 movements at 60 Hz. The check compares artwork before and after each drag, outside the timed interval. The `stick_cpu_us` and `trigger_cpu_us` fields measure editor process CPU per requested move, including any redraw work in the 180 ms settling period. On Windows the output also includes process cycles. A nonzero `late_moves` count means the test driver fell at least one interval behind. This measures the cost of processing a repeatable input sequence. It does not count displayed frames or measure physical input latency.

### Optional Steam walkthrough

The editor checks open **Tools → Controller input → Advanced → Watch setup**. They compare the first and last steps, exercise keyboard seeking and the small window controls, then verify resume, return and replay. Watching the lesson requires neither Steam nor a video player.

To export the same illustrated lesson as a 1080p MP4 with a WebVTT transcript, run these commands from the repository root. Use the executable with the `.exe` suffix on Windows. Only the export needs FFmpeg with the libx264 encoder.

```sh
cargo build --manifest-path rust/Cargo.toml --locked --release --example steam_tutorial
python3 -B rust/qa/steam_video.py rust/target/release/examples/steam_tutorial dist/guides
```

The export decodes the result and checks the total frame count. Add `--compact` for a smaller 540p preview. Use a separate output directory to keep both sizes.

## Linux tray and notifications

Run **Test Linux sign-in on a private desktop** in the workspace or `bash rust/qa/check-editor.sh --login`. Add `--packaged` to test the staged Linux executable. In addition to the screenshot test dependencies, install `dbus-daemon`, `desktop-file-utils`, `python3-dbus` and `python3-gi`. The test copies the editor and builds a controller library with zero devices in a temporary folder. It starts Xvfb and a private bus with a disposable panel. It checks for any visible window during sign-in, opens the editor from the tray and a shortcut, removes the panel to verify taskbar access and checks recovery when input fails to start. The test also toggles sign-in in its disposable home, validates the generated desktop entry and checks with GIO that the command disappears when the executable is unavailable. It does not change the system tray, login or input settings.

Run `cargo test --manifest-path rust/Cargo.toml --locked --test tray_session` on Linux with `dbus-run-session` installed. The test starts a private session bus and supplies its own notification and panel services. It reads the initial contrast preference, verifies a live change, and checks one update notice before the panel appears, menu activation, panel loss, re-registration and replacement of the watcher. It never opens Steam or displays a notification on the host desktop.

## Build and verify desktop packages

Use a clean Git checkout with the pinned SDL submodule. Use the **Build and verify desktop packages** workspace task or run `./rust/Package-Preview.ps1` in PowerShell on Windows with WSL. Add `-AllScales` for all four scale comparisons or `-WindowsOnly` for a local Windows build. A native Linux checkout can use `bash rust/Package-Preview.sh`. See the [Linux packaging requirements](../packaging/linux/README.md). Windows also needs Inno Setup 6, Python 3.10 or newer and a working Windows editor build environment.

Run `python -B rust/packaging/test_release.py` with Python 3.11 or newer to test the release checks using temporary fixtures. See [staging a release](../../docs/development.md#padrelay-20-and-later) to assemble the source ZIP, checksums and desktop downloads. The normal developer builds work with uncommitted changes.

- The Windows files test compiles the same Inno `[Files]` section as a disposable extraction probe. It compares every SHA-256 digest with the staged files, then runs the offline editor from the extracted folder. This probe contains no shortcuts, driver steps or uninstall registration. Separate tests cover the driver choice, file checks, final installer metadata and checksum. The installer wizard, elevation, installed shortcuts and real driver still need an installation test on a dedicated machine.
- The Linux test checks the checksums of all three archives, extracts each in a fresh directory and verifies the executable, SDL, source revision, launcher, desktop entry and Rust notices. It opens the offline editor through each launcher. The combined task compares these sessions with the Windows screenshots. No package manager installation or host udev changes are involved.
- Output stays in `dist/rust-next-windows-packages` and `dist/rust-next-linux-packages`. All source revisions come from Git HEAD. Use a clean checkout when making builds for other people.

### Test installation and removal

Build the packages first. The workspace tasks below run on Ubuntu x86-64, including Ubuntu under WSL, and check the package checksums before starting.

- **Check Linux install and removal in a virtual machine** runs `bash rust/qa/ubuntu-guest.sh --packages`. Use the kernel test prerequisites plus `dpkg`, `rpm`, `udev`, `desktop-file-utils` and `libgtk-3-bin`. The script simulates dependency resolution for the Debian package against the local APT index. A diskless guest then installs each package, saves and validates a layout as an ordinary user, reinstalls, and removes it. It checks the uinput rule against the guest kernel and verifies that both versions' saved controls survive. The guest databases start empty, so this test skips dependency checks inside the guest. Test the RPM with the target distribution's package manager as well.
- **Check the Linux portable install and menu launcher** runs `bash rust/qa/installer-portable.sh` with `bubblewrap`, `xvfb`, `xauth`, `mawk`, `python3-xlib`, `libglib2.0-bin` and `desktop-file-utils`. This test installs as a regular user, opens the desktop entry through GIO and checks which executable actually owns the window. It exercises a home folder with special characters, a damaged archive beside a good installation, upgrades and removal. The guest has its own home, display and system devices.
- **Check Windows install and removal in isolated Wine** runs `bash rust/qa/installer-wine.sh`. Use `bubblewrap` with user namespaces, `xvfb`, `xauth`, `mawk` and a Wine 11 build with the new WoW64 mode. Point `PADRELAY_WINE_ROOT` at the folder containing `bin/wine` and `bin/wineserver`. The script looks in `/opt/wine-stable` and the private `PadRelay-Next/wine-11-jammy-1` cache by default. It uses an empty Wine prefix with no network or host desktop. It exercises silent Setup, the installed command line, shortcuts, reinstall and uninstall. It checks that profile files, an existing driver registration and a portable copy's sign-in entry survive and that Setup removes the installed copy's own entry. Driver installation, Windows elevation and physical controllers need separate Windows checks.

## Optional public download check

The normal test suite uses local release data. To test the live GitHub release endpoint, HTTPS redirects and checksums without writing a package or running an installer, run the following command from the repository root. It reads the published stable Windows setup or Linux Debian package, according to the host system. The Rust app ignores PadRelay Legacy releases.

```sh
cargo test --manifest-path rust/Cargo.toml --locked --lib public_asset_stream -- --ignored
```
