# PadRelay

One Rust and Slint editor for the 2026 Steam Controller on Windows and Linux. Use the same controls, saved layouts and mapping engine on either system.

[**Stable PadRelay 2.0.10**](https://github.com/DeusesPR/PadRelay/releases/tag/padrelay-next-v2.0.10) · [Build for Windows or Linux](#build-from-source) · [PadRelay Legacy downloads](https://github.com/DeusesPR/PadRelay#padrelay-legacy)

Quit any running copy before installing. The Windows installer is unsigned. Look for **PadRelay** in Start or your application menu. Upgrading from RC1 or RC2 keeps your saved controls. The file names, profile folder and package IDs still use `PadRelay-Next` or `padrelay-next` for compatibility with earlier installations.

The original Windows and Linux editions are called **PadRelay Legacy** on GitHub. Their installed shortcuts still say **PadRelay**. Quit Legacy before using a controller with PadRelay 2. [Copy your controls](#switch-computers-or-bring-over-a-layout) to keep your original profiles.

![PadRelay with the left rear paddle selected and Xbox X set to repeat ten times a second](docs/binding.png)

Hover over a label or a control in the photo to see its white outline. Click to select it in coral. Live input lights up in mint. Each line stops at the edge of the control, even as it moves. A label shows what you mapped it to, or a small dot when space is tight. A diamond marks a set shortcut.

## Play without Steam

Launch **PadRelay**. Connect your 2026 Steam Controller, choose **Play**, then start your game. **PadRelay input** is the default on Windows and Linux. Steam can stay closed.

### Prevent double input

Choose **Play** first, then open the game normally. **Prevent double input automatically** is on by default for PadRelay input. PadRelay tries to keep other apps from reading the same physical pad. If you map A to B, the game should receive just B. You can still open games from their usual shortcuts or launchers.

Open **Tools → Controller input → Fix double input** to check the last session or turn this off. Returning to the editor, disconnecting the pad or quitting the relay releases access. Steam Input uses its own controller route.

- **Windows** uses the bundled controller reader. If another app already has the pad open, close it and choose **Play** again. PadRelay leaves the other app running.
- **Linux** uses a small on-demand service installed by the desktop packages or the portable setup script. It requires systemd and the cgroup v2 device controller. On connection and reconnection, PadRelay checks access before announcing the new Xbox controller to games. If the service is unavailable, you can still play with shared access. The rule covers new device opens for your account, including other games and controller tools. Existing readers keep their handles.

If your game was already open, restart it after choosing **Play**. If one press still triggers two actions, select only **Xbox 360 Controller** in the game. The same panel has two optional fallbacks for SDL games.

- **Standalone games** — Click **Choose game**, select the local game executable, then click **Play & launch**. **Save & launch** also saves your edits. Use this button each time you want the filter. Adding a game profile by itself only associates controls with a game.
- **Steam games** — Click **Copy option** and paste it into that game’s **Properties → General → Launch Options** in Steam. Keep a copy of any existing options. Choose **Play** with **PadRelay input**, then start the game in Steam. Keep Steam Input off for this game if it is applying a second layout. Remove the option before moving or uninstalling PadRelay.

The Steam option checks for an active PadRelay input session when the game starts. If PadRelay is paused, closed or using Steam Input, the game starts with its usual settings. To change this extra filter, close and relaunch the game. This extra filter applies only to that launch. Games that read devices directly or start through a launcher that discards these settings may still need the in-game selector.

From a terminal, start Play first and use `padrelay-next launch -- /path/to/game [arguments]` on Linux or `PadRelay-Next-CLI.exe launch -- "C:\Games\My Game\game.exe" [arguments]` on Windows.

## Remap your first button

Want to try it without changing anything? Choose **Guide → Try a remap**. Click a rear paddle, choose an Xbox button, then try it on the picture. Practice uses the real mapper and leaves your settings untouched. You can also start the app with `--offline` to leave connected devices alone.

1. Under **Controls for**, leave **All games** selected. To change just one game, choose **Add game** and select its executable. **All other games** is the shared layout for games without their own controls.
2. Click the **L4** paddle on the back of the controller or click its label. Choose **Xbox → A**. Pressing L4 will now do the same thing as pressing A.
3. Open **Test** and press L4, or click its label to simulate a press. Look for **Xbox A**. Click again to release it. Test keeps game, keyboard and mouse output paused. **Release all & reset** clears simulated presses and toggles.
4. **Save** keeps the editor open. **Save & play** saves and minimizes it for live play.

A **button set** is optional. Use one when the same paddle needs a second action. For example, select **L5 → Use as a set shortcut**, keep **While held**, and choose **Edit buttons**. Map **L4 → Xbox → X** in the new set. L4 sends X while you hold L5 and A when you release it. Use **Button set to edit** to go back to **Base controls**. Test lets you check the shortcut and both actions.

## Switch between a game and the editor

**Play** works with any game. By default, switching from PadRelay to a game you added and saved also starts play. PadRelay minimizes and uses your last saved controls. Other apps, including screenshot tools, leave the editor open. Return from the taskbar, tray, app shortcut or a controller button to continue the same draft.

To start play yourself every time, turn off **Settings → Play when I switch to a saved game**. Automatic play needs the focused game's executable. Windows, supported X11 desktops and Sway can provide that information. On desktops that cannot, choose **Play**.

On Windows, **Minimize** keeps PadRelay on the taskbar. With the tray icon available, the **X** on the window or its taskbar preview hides the editor and keeps game input running. Reopen it from the tray, the app shortcut or your controller. Choose **Quit** in the tray or in **Settings** to stop game input.

When you close to the tray, minimize or use the controller shortcut with unsaved edits, choose what happens next.

- **Save & play** saves all your edits and uses them now.
- **Keep draft & play** uses your last saved controls. Reopen the editor to continue your draft before you quit.
- **Discard & play…** asks for confirmation. Once Play starts, the editor clears unsaved edits and undo history across all profiles. Your saved controls stay the same.
- **Cancel** returns to editing. For a reversible reset, choose **Tools → Restore a backup → Undo all**.

If you turn on your controller during play, a corner message such as **Pad 1 connected** appears before you press a button. A brief message on your first deliberate input tells you whether game input is active or paused. **Test**, calibration, practice, recording a shortcut, Advanced input and open prompts stay paused when you switch windows. On Windows and X11, click the **Test mode** reminder to resume with saved controls and keep your draft. From the couch, touch the right trackpad to position the pointer inside the reminder. Keep your thumb there while you squeeze and release R2. Press a controller button again to bring back a missed reminder. Holding a button won't repeat it.

## Make it yours

- **Press to edit** finds a control from a physical press. Select **More…** for a tap, hold, double press, press or release action, or a second output. Sticks, trackpads, gyro and triggers have their own tuning controls.
- **Keyboard** bindings include **Left/Right Win**, **Volume Mute/Down/Up**, and **Media Next/Previous/Stop/Play/Pause**. Under **PadRelay**, you can also bind **On-Screen Keyboard** (Windows `Win+Ctrl+O` toggle) and **Open Steam Big Picture** (`steam://open/bigpicture`).
- The **Steam button** normally sends Xbox Guide, which can open Game Bar on Windows. Select **Steam → PadRelay → Open PadRelay editor**. If Steam already changes sets immediately, add a hold delay to that shortcut first. Tap Steam to edit during play and tap again to return. Game input pauses only when the editor comes to the front. If the game stays in front, keep playing or press **Alt+Tab** to switch to PadRelay.
- **Add game** starts a profile for an installed game. **Games** lets you rename it or change which files use it. Automatic selection follows the active game on Windows and supported X11 and Sway desktops. Linux can also match a running native, Wine or Proton game when desktop focus is unavailable.
- **Player profiles** in the tray lets up to four players choose different saved controls without stopping play. **All automatic** clears these choices. They last for the session and leave saved profiles alone.
- **Settings → Reduce motion** makes the rear paddles switch instantly between pressed and released on the map. PadRelay also follows the Windows animation setting and the GNOME setting where available. This setting only changes the artwork. Input processing runs independently of the animation.
- **Tools** also contains **Calibration**, **Vibration & alerts** and **Check setup**. **Settings** has updates, startup and display options. Automatic update checks are optional. When enabled, the app checks for new releases every 24 hours while running and shows when it last did. You choose when to download, verify and open an update. **Check now** looks for stable PadRelay releases on GitHub and skips PadRelay Legacy. Install release candidates manually. The build ID beside the version identifies the exact revision you are running.

### Use PadRelay with the controller (Experimental)

With PadRelay in front, the **D-pad** moves between buttons, **A** selects and **B** goes back. Selecting a button on the controller picture takes you to its actions, and **B** returns to that button. You can also aim: the right pad moves the pointer, **R2** clicks and the left pad scrolls. On Windows, the **…** button opens the on-screen keyboard. **R2** and **A** do nothing until you move or aim, so pressing them to look them up won’t click anything. The pointer never clicks in other apps. In **Test**, hold **B** to leave.

This is on by default on Windows. If Steam already moves the pointer with your controller, PadRelay leaves it to Steam. PadRelay can’t check that on Linux, so turn it on in **Settings → Experimental features** if you want it.

### Aim with the mouse

In **Controls**, select **Gyro**, a trackpad or a stick and choose **Mouse movement**. Start with **Linear** and **100%** sensitivity. Use **Play** to try it in a game. **Test** previews your controls without moving the system pointer.

- **Gyro** moves the pointer as you turn the controller. Use **Activate gyro** to aim only while holding a button or touching a control. If the pointer creeps while the pad is still, run **Tools → Calibration → Gyro** on a flat surface. Increase **Stillness threshold** only as needed. The default is 1°/s.
- **Trackpad** moves the pointer by the distance you swipe. Lift your finger to reposition it. Increase **Touch noise filter** if the pointer shakes under a resting finger.
- **Stick** controls speed. Increase **Deadzone** if the stick moves the pointer when released. **Sensitivity** sets the speed at full travel.

Existing layouts keep their saved numbers. For mouse movement, the gyro now uses 0.25°/s per stored deadzone step and the trackpad filters around your finger anywhere on the pad. A layout tuned to compensate for the older response may need lower sensitivity. Virtual stick output keeps its original settings.

### Choose when gyro is active

1. In **Controls → Gyro**, set **Gyro output** to **Mouse movement**, **Xbox left stick** or **Xbox right stick**.
2. In **Activate gyro**, choose one control or select **More…** to combine inputs. To aim while touching the right trackpad and pulling the left trigger, add **R pad touch** and **L2**. Choose **All inputs together**. Choose **Any one input** if either should work on its own.
3. Choose **Hold to aim**, **Press to toggle** or **Pause while held**. Toggle resets when you start Play, reconnect or switch to a set with a different gyro shortcut or output. If the shortcut is already held, release it and press it again to toggle. Choose **Clear inputs** to go back to always on.

Click a button on the diagram to add it to the shortcut. Choose a touch or a trigger stage from the list. A soft pull keeps the gyro shortcut active through a full squeeze until you ease below the soft stage. This leaves the trigger’s own soft and full actions independent. In **Test → Movement**, check that the gyro indicator switches on and off before trying it in a game.

The controls keep their existing actions. Keyboard and mouse actions mapped on the same controller also work as shortcuts. Physical keyboards and mice are shared by all players on Windows and local Linux X11 desktops. PadRelay filters out its own simulated presses, so if another player maps the same key, release it before pressing it again. Games can still respond to these keys.

On Wayland, choose controller inputs or map the key or mouse button to your controller. On X11, side buttons require XInput 2. Windows desktop restrictions can prevent key detection, for example when playing with elevated permissions. Use a controller shortcut if your game blocks desktop input.

Use **Export…** to share a combination between updated versions. **Export for Legacy** explains any changes before export and turns off gyro in sets with unsupported shortcuts. Legacy accepts a single held controller input. Stick and trackpad directions require a D-pad output in that set. Legacy also interprets gyro and trackpad mouse thresholds differently, so check those controls after import.

For the terminal, try `axis gyro --target mouse --activation "lt+rpad-touch"`. Use `+` for all, `|` for any, and an optional `toggle:` or `pause:` prefix. Run `controls` to find input names and key IDs.

### Use a touchpad as a stick

Select **L pad** or **R pad**, open **Move** and change **Send movement to**. Each pad can control either Xbox stick, mouse movement, the D-pad or the D-pad while clicked. The two pads can have different targets. Their clicks and touches have separate bindings.

## Find a controller and try sounds

1. Wake the controller and choose its **Pad** in the editor. Open **Tools → Find controller**.
2. Click **Find Pad 1** (or the number you picked). The phone ring repeats for up to 30 seconds. Only the selected controller plays it.
3. Press **Steam** on that pad to stop and return to the editor. That press is used only for the search. The next press follows your normal mapping. **Stop** ends the search from the computer.

Use **Preview once** to compare built-in sounds or a saved clip on the controller. **Listen on PC** plays the melody or recording through the computer. Choose **Import audio…** to trim your own recording. Saving a clip from Find keeps your automatic sounds unchanged.

The controller has to be awake and connected. In **Steam Input** mode the search uses vibration. If Steam takes the Steam button, click **Stop**. If the app can't play a sound in **PadRelay input** mode it also tries vibration.

### Controller sounds

Open **Tools → Controller sounds**. All three events start off. Choose an event, pick a sound, preview it and check the box to enable it.

- **On connect** plays on the controller or this PC when a pad connects while PadRelay is running.
- **Steam hold** plays a goodbye of up to 1.5 seconds when you hold Steam alone for three seconds. A Steam button assignment takes priority. PadRelay skips the cue if the layout uses that button for an action, a set shortcut or gyro activation. The cue does not power off the controller.
- **On disconnect** plays on the PC. Losing the wireless connection can trigger it too.

**Import audio…** accepts local WAV, MP3, FLAC, Ogg Vorbis, M4A (AAC or ALAC) and AIFF files up to 64 MiB. Choose mono or stereo, up to 10 minutes at 48 kHz or 5 minutes at 96 kHz stereo. Click the waveform to set a start point, adjust **Length** and choose **Save clip**. The library holds up to 24 clips of up to 30 seconds each. You can also open a recording with `--review-sound "recording.mp3"`. Opening it starts a review without playing or saving the file.

Melodies and recordings use the controller’s haptic motors. Playback is experimental. Simple notes work best. Try USB-C first, especially if wireless playback sounds rough. The original file stays intact. Controller sounds, Find preferences and clip names stay on this computer and out of shared layouts. The controller's firmware and factory power sounds stay unchanged. **Vibration & alerts** has separate short WAV cues for button sets.

## Switch computers or bring over a layout

To start fast on a couch or desktop PC without cluttering the default Xbox layout, open **Guide → Starter presets** or **Layouts → Presets**. PadRelay includes four editable starter layouts (**Couch + Xbox (Hybrid)**, **Couch Mode (Toggle Set)**, **Desktop & Media Remote**, and **Xbox 360 (Stock)**). Review the controls, test them, or load one into the editor to customize anything you like. From a terminal, use `padrelay-next preset list` or `padrelay-next preset NAME [--apply]`.

Choose **Guide → Legacy profiles** to review controls from PadRelay Legacy before saving them. The picker brings over button-set vibration and alerts, including settings kept separately by the earlier Linux app. To bring over custom audio, turn on **Use custom sounds**. When adding several games, you can choose once for the whole group. Missing sounds use the built-in chime. The originals stay in place. Game executables, battery alerts and device calibration belong to the computer where you play.

For a friend or a second computer, use **Layouts**.

1. Select a layout and choose **Export…** to keep all your settings. If your friend uses PadRelay Legacy and the layout includes newer options, choose **Export for Legacy…** and review what will change.
2. On the other computer, choose **Import…** and select the layout file. You can also import supported Steam Input VDF layouts. Review any conversion notes.
3. Compare **Changes** or **All controls**, then choose **Try in Test** or **Use in editor**. Save when ready. You can keep a separate copy in **My layouts**.

PadRelay keeps `preferences.json` under `%APPDATA%\PadRelay-Next` on Windows or `$XDG_CONFIG_HOME/PadRelay-Next` (normally `~/.config/PadRelay-Next`) on Linux. **Tools → Restore a backup** opens one of up to three recent saves as a draft. You can test it before saving.

## Connect a controller

**PadRelay input** is the Standalone mode from PadRelay Legacy. It uses USB-C, a paired puck or Bluetooth and works with Steam closed. Turn off Steam Input for the same game to avoid duplicate controls. See **Guide → How to connect** for pairing.

If another source is active, open **Tools → Controller input → Use PadRelay input**. This works even if Steam has quit.

<details>
<summary>Advanced input options</summary>

- **Use a saved Steam layout**. Import its VDF file through **Layouts**. Check the conversion notes, test it and save. After that, PadRelay runs the supported controls itself.
- **Have Steam run the layout**. Use this option if you want Steam to handle the layout during play. Open **Tools → Controller input → Advanced → Watch setup** for the illustrated [shortcut](https://help.steampowered.com/en/faqs/view/4B8B-9697-2338-40EC) and [controller layout](https://store.steampowered.com/news/group/45479024/view/508485755865138098) steps. The offline guide pauses when you switch apps. Use Space to pause or play, the arrow keys to step through it and Esc to go back. **Copy app path** copies the path only when you click it.
- **Release controllers**. Give another app control while keeping PadRelay open for offline editing.

Advanced input choices last for this session. Opening the tutorial never starts Steam or changes your settings.

</details>

| Platform | Live Xbox output | Terminal tools |
| --- | --- | --- |
| Windows x64 | Native Rust output uses usbip-win2. Interactive Setup offers the pinned driver if missing, and **Tools → Check setup → Install driver** adds it later. [First-use guide](packaging/windows/FIRST-USE-GUIDE.txt) | `PadRelay-Next-CLI.exe help` |
| Linux x86-64 | The .deb and .rpm include the controller and uinput access rules. Run PadRelay as your desktop user. [Player guide](packaging/linux/PLAYER-GUIDE.md) | `padrelay-next help` |

### Windows sign-in and lock screen (Experimental)

In **Settings**, turn on **Start with your computer** so PadRelay starts minimized in Play mode, then turn on **Use the controller at the Windows sign-in screen** under **Experimental features**. If you already use it, choose **Update service** when offered and approve the Windows prompt. Keep a physical keyboard nearby for the first test. You need the usbip-win2 driver and administrator approval for the sign-in service. Connect your controller with the puck, Bluetooth or USB-C. PadRelay detects the connection automatically.

**At the lock screen**

- Point with the right trackpad or left stick. Hold the D-pad for smaller movements.
- Click with **A**, **R2**, **R4** or the right trackpad. The first completed click requests the Windows On-Screen Keyboard. After that, clicking a key leaves the keyboard open. **Quick (…)** toggles it at any time. If Windows ignores the shortcut, use the pointer to choose **Accessibility → On-Screen Keyboard**.
- **L4** deletes one character. **Start** or **R5** sends Enter. **B**, **Back** or **L5** sends Escape.

PadRelay sends fixed mouse and keyboard controls while locked. It never reads the focused field, so the first click can request the keyboard even outside the PIN box. Windows controls the keyboard's appearance. Another active gamepad can still bring up Windows' controller keypad.

**For direct PIN entry**, click the left trackpad. A rumble confirms the change. Each press sends one key, even when held.

| Controller input | Key |
| --- | --- |
| D-pad up, right, down, left | 1, 2, 3, 4 |
| Y, B, A, X | 5, 6, 7, 8 |
| LB, RB | 9, 0 |
| LT or L4 | Backspace |
| RT, Start or R5 | Enter |
| Back or left trackpad click | Return to pointer controls |

**After unlock**, PadRelay closes the sign-in keyboard and mouse connection and resumes your saved mappings. With the sign-in service running, the stock **All games** layout in direct mode also gives you a right trackpad mouse, right pad click or **R4** for left click, left pad scrolling and right click, and **Quick** for the keyboard. A and the triggers resume their Xbox controls. Custom layouts stay as saved. Choose **Guide → Starter presets → Couch + Xbox (Hybrid)** if you also want **Steam** to open Big Picture.

After a PadRelay update, the service in Program Files may still be running the earlier version. Open **Tools → Check setup** and choose **Update service…**. If the service is already up to date but stopped, choose **Start service…**. Approve the Windows permission prompt. PadRelay stays open and checks the result. If you cancel or Windows reports an error, the message appears on the card.

The isolated `PadRelaySignIn` service runs from `C:\Program Files\PadRelay-Next\service` and never loads user profiles or macros. You can also run `PadRelay-Next-CLI.exe sign-in status`, `enable` or `disable`.

### Wake a Windows PC from sleep

Connect the controller and open **Tools → Check setup**. Look for **Wake from sleep** next to your connection. This read-only check uses [Windows device power information](https://learn.microsoft.com/en-us/windows/win32/power/device-power-management). A missing entry means PadRelay could not match a device. A wake-enabled entry means Windows has enabled wake for a matching device. Only a sleep test confirms whether the Steam button works.

1. Start with the puck plugged directly into a motherboard USB port. A wired controller can use USB wake too. Bluetooth depends on the PC's radio and driver.
2. If Windows offers a wake setting, check **Device Manager → device properties → Power Management → Allow this device to wake the computer** on the matching device. The PC must supply standby power to the port and support [USB wake](https://learn.microsoft.com/en-us/windows-hardware/drivers/usbcon/remote-wakeup-of-usb-devices).
3. Choose **Sleep**, wait for the PC to settle, then press **Steam**. Keep the PC's power button within reach for the first test. After waking, `powercfg /lastwake` can help identify what woke Windows.

After a full shutdown, PadRelay is no longer running. Power-on from that state requires separate firmware or hardware support.

On Windows, PadRelay 2's installer automatically detects an older **PadRelay Legacy** installation and offers to remove it cleanly (keeping your Legacy profiles in `%APPDATA%\PadRelay` and keeping `usbip-win2` installed) so only one copy of PadRelay is installed. If you keep it, PadRelay asks once whether to remove it, and **Tools → Check setup → Remove Legacy** does it later.

## Build from source

Use a current stable Rust toolchain. The [2.0.10 source ZIP](https://github.com/DeusesPR/PadRelay/releases/download/padrelay-next-v2.0.10/PadRelay-v2.0.10-source.zip) includes the pinned SDL source. Extract it and skip to the Windows or Linux steps below. For a Git checkout, use the commands here. The [development workspace](../tools/PadRelay.code-workspace) includes build, test and packaging tasks.

The ZIP also includes the locked Windows and Linux crate archives in `dependency-sources/`. Cargo uses its own registry cache by default. For an offline build, you need the crates.io index metadata already cached. Copy the `.crate` files to the matching crates.io directory under `$CARGO_HOME/registry/cache/` and set `CARGO_NET_OFFLINE=true`. The default Cargo home is `.cargo` in your home directory.

```sh
git clone --branch padrelay-next-v2.0.10 https://github.com/DeusesPR/PadRelay.git
cd PadRelay
git submodule update --init deps/SDL
cargo test --manifest-path rust/Cargo.toml --locked --no-default-features
```

### Windows

Use Rust MSVC, Visual Studio C++ build tools, CMake, Ninja and LLVM-MinGW, including `x86_64-w64-mingw32-clang` and `llvm-readobj` on PATH.

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File rust/Build.ps1
.\dist\rust-next\PadRelay-Next.exe --offline
```

Use `-RebuildSDL` to refresh the cached SDL DLL. The build script installs no driver. The optional `-LegacyBridge` comparison build also requires Go and stages the [older adapter](bridge/README.md) separately.

### Linux

Use Bash, Git, CMake, Ninja, a C/C++ toolchain, pkg-config and desktop libraries. Ubuntu development packages include `libudev-dev`, `libfontconfig1-dev`, `libasound2-dev`, `libpulse-dev` and `libpipewire-0.3-dev`. Include `libxkbcommon-x11-0` for X11.

```sh
bash rust/build-linux.sh
./dist/rust-next-linux/padrelay-next --offline
```

### Verification

See the [test and packaging guide](qa/README.md) for Windows and Linux package checks, editor screenshot comparisons, scripted four-player sessions, Linux kernel tests and [delivery measurements](qa/results/README.md). These tests exercise simulated controllers. Physical wireless reconnection, in-game input, Windows driver attachment and actual motor feedback still need hardware checks. The portable core can be tested on macOS. There is no macOS controller output backend.

The Rust package uses GPL-3.0-only. See the [license](../LICENSE.txt), [project notices](../NOTICE.md) and [dependency notices](packaging/notices/README.md).
