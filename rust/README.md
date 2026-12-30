# PadRelay

One Rust and Slint editor for the 2026 Steam Controller on Windows and Linux. Use the same controls, saved layouts and mapping engine on either system.

[**Stable PadRelay 2.3.2**](https://github.com/DeusesPR/PadRelay/releases/tag/padrelay-next-v2.3.2) · [Build for Windows or Linux](#build-from-source) · [PadRelay Legacy downloads](https://github.com/DeusesPR/PadRelay#padrelay-legacy)

Quit any running copy before installing. The Windows installer is unsigned. Look for **PadRelay** in Start or your application menu. Upgrading from RC1 or RC2 keeps your saved controls. The file names, profile folder and package IDs still use `PadRelay-Next` or `padrelay-next` for compatibility with earlier installations.

The original Windows and Linux editions are called **PadRelay Legacy** on GitHub. Their installed shortcuts still say **PadRelay**. Quit Legacy before using a controller with PadRelay 2. [Copy your controls](#switch-computers-or-bring-over-a-layout) to keep your original profiles.

![PadRelay with the upper left paddle set to repeat X](docs/binding.png)

Click any button on the picture, or press it on the controller, and choose what it should do. Buttons you changed have a coral outline and a label. **Changed** lists them, and **All buttons** lists the rest.

## Optional 3D controller

[Download the free PadRelay display model](https://deusespr.github.io/PadRelay/controller/model/PadRelay-3D.zip) or [view it online](https://deusespr.github.io/PadRelay/#controller). For measurements or printing, use [Valve’s original STL, STEP and drawing](https://github.com/DeusesPR/PadRelay/releases/tag/controller-2026-v1). Both downloads use [CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/).

Quit PadRelay from the tray. Extract `PadRelay-3D.zip` and copy the whole `controller-3d` folder to `%APPDATA%\PadRelay-Next` on Windows or `~/.config/PadRelay-Next` on Linux (`$XDG_CONFIG_HOME/PadRelay-Next` for custom settings). Reopen PadRelay.

With the local model installed, **Controls** opens in 3D. Drag to rotate. Choose **3D front** or **3D back** to reset the camera, then click a control to edit it. **Photos** returns to the original pictures. You can also select controls from **All buttons** or with the controller.

The GPL-3.0-only desktop app includes the viewer code. The optional model is a separate adaptation of [Valve’s exterior CAD](https://gitlab.steamos.cloud/SteamHardware/SteamController), © 2026 Valve Corporation. The model is for noncommercial use. Keep its credits and license, identify changes and share adaptations under the same license. Valve does not sponsor or endorse this project.

For a personal build, download Valve’s `sc_solid_stl_20260429.stl` and `license.txt` into a separate directory. From the repository root, run the following command with [uv](https://docs.astral.sh/uv/), replacing both paths.

```text
uv run --no-project --python 3.12 tools/controller_mesh.py "path/to/Valve" "path/to/desktop-executable-folder"
```

The viewer projects PadRelay’s original 2720 × 1530 front and back images onto the simplified exterior. Each stick turns inside a fixed rim. A curved cover continues below the rim so the case stays still. The converter also adds the shell joint, a recessed USB-C port, seven screw heads and model-wide markings. It uses the bundled Inter font for the small print. The hidden surfaces, port interior, screw profiles and finish are estimates for display. Keep Valve’s originals for measurements.

The current viewer can still read earlier packs. Rerun the converter to generate the new geometry and markings. An older viewer will show the regular pictures if it cannot read the new pack.

The editor looks for `controller-3d/controller.mesh` in your settings folder first. Portable builds also support a copy next to the executable. Leave the Linux installer's program directory unchanged so upgrades and removal keep working. If no valid model is found, PadRelay uses the original pictures. To remove the model, move its folder away and reopen PadRelay.

## Play without Steam

Leave **PadRelay** on in the tray. You can turn on your 2026 Steam Controller while playing. PadRelay connects it automatically. For games that only look for controllers at startup, connect the controller before opening the game. Steam can stay closed.

One switch at the top turns PadRelay **On** or **Off**. While it’s on, your controls work in every game and app. They pause while PadRelay itself is in front and continue as soon as you go back. **Off** gives the controller back to Steam and other apps.

### Prevent double input

PadRelay tries to keep other apps from reading the same controller. If you change A to B, the game should get just B. You can still open games from their usual shortcuts or launchers.

If one press does two things, open **Settings → Fix a problem → One press does two things**. It shows how the last session went and can turn this protection off. Quitting PadRelay or turning it off releases the controller.

- **Windows** uses the bundled controller reader. If another app already has the controller open, close that app and turn PadRelay off and on again.
- **Linux** uses a small on-demand service installed by the desktop packages or the portable setup script. It requires systemd and the cgroup v2 device controller. On connection and reconnection, PadRelay checks access before announcing the new Xbox controller to games. If the service is unavailable, you can still play with shared access. The rule covers new device opens for your account, including other games and controller tools. Existing readers keep their handles.

If one press still does two things, choose only **Xbox 360 Controller** in the game’s own settings. A game that already has the physical controller open may need to restart to release it. The same page has two more ways to start a game.

- **A game without Steam.** Choose the game’s file, then **Start the game**. Do this each time you play. Adding a game under **Games** only gives it its own controls.
- **A Steam game.** Choose **Copy the text** and paste it into that game’s **Properties → General → Launch Options** in Steam. Keep a copy of any options that are already there. Leave Steam Input off for this game. Remove the text before you move or uninstall PadRelay.

The Steam option checks whether PadRelay is on when the game starts. If PadRelay is off, closed or using Steam’s controls, the game starts with its usual settings. Games that read devices directly, or start through a launcher that discards these settings, may still need the in-game choice.

From a terminal, use `padrelay-next launch -- /path/to/game [arguments]` on Linux or `PadRelay-Next-CLI.exe launch -- "C:\Games\My Game\game.exe" [arguments]` on Windows while PadRelay is on.

## Remap your first button

1. Click the **L4** paddle on the back of the controller, or choose **Pick with controller** (**Press to pick** in a small window) and press it.
2. Choose **A**. From now on L4 does the same as A. There is nothing to save.
3. Choose **Test controls** and press L4. The list shows each button and what the game would get. Games don’t get these presses. Choose **Done** or hold **B** to finish.

Changed your mind? **Undo** takes back one step at a time. **Reset** restores just that button. The **…** menu can put every button back to normal, or go back to how the controls were before.

**How it presses** turns a press into a toggle, turbo, a long press and more. **Second action** sends something else with the same press. **Keyboard**, **Mouse** and **Apps** have keys, clicks, media keys, the on-screen keyboard and Steam Big Picture.

A **button set** is optional. Use one when a button needs a second job. Open **…**, choose **Add a second button set…** and press the button that turns it on. The new set starts with the same controls, and you change only what should be different.

You can start the app with `--offline` to look around without connecting to a controller.

## Switch between a game and the editor

Just switch windows. Changes save themselves, and the game gets them as soon as it’s in front.

- To give one game its own controls, choose **Games → Add a game**, or open the list next to **Controls for**. Every other game keeps using **All games**.
- PadRelay notices which game is in front on Windows and on supported X11 and Sway desktops. Other Linux desktops can’t say, so there PadRelay looks for a running native, Wine or Proton game.
- Closing the window keeps PadRelay working in the tray. Open it again from the tray, the app shortcut or your controller. **Settings → App & updates → Quit** stops it.

### Make the Steam button open something

In **Controls**, check the game at the top. Pick **Steam button** under **Quick setup** or click the center button in the picture. The **Apps** tab opens for the default Xbox Guide assignment. Select it manually if you previously assigned a key.

- **Open PadRelay** brings up Controls. Press Steam again to return to the game.
- **Steam Overlay** sends Shift+Tab in games with the overlay enabled. **Xbox Game Bar** sends Win+G on Windows. If you use another shortcut, choose **Keyboard** and press it.
- On Windows, **Open app or shortcut…** lets you choose a trusted local program (`.exe`) or a Windows shortcut (`.lnk`). Review the target and options before confirming. The button works independently of sign-in startup. Shared layouts leave that button unassigned.

Leave PadRelay on and switch back to your game to try it. **Test controls** will not launch an app. Choose **Reset** to restore Xbox Guide.

When a controller connects while you play, a corner message such as **Pad 1 connected** appears. If something is wrong, the bar under the tabs says what, with a button to fix it.

## If the controller moves the mouse in a game

In **Controls**, choose **Use Xbox controls** and return to your game. If several controllers are connected, open **Settings → Controller → Players** to choose a pad. **Use my layout** restores its usual controls. Turning PadRelay off, switching input sources or quitting also clears the override. Your saved layouts stay intact.

If you see **Games can’t see Pad 1**, choose **Try again**. PadRelay retries failed Windows connections automatically. Quick (•••) switches modes only in layouts that assign it to that action. With controller sign-in enabled it can open the keyboard instead.

## Make it yours

- **Games** lists every game with its own controls. The **…** next to a game copies, renames or removes it, or picks **ready-made controls**.
- **Settings → Controller** has calibration, vibration and alerts, sounds, **Find my controller** and **Players**, where up to four players can each use different controls until you quit.
- **Settings → App & updates** has updates, starting with your PC, the **OLED** theme, filling the screen and less motion. Automatic update checks are optional and run every 24 hours. You choose when to install.
- **Settings → Fix a problem → Check everything** looks at the driver, the controller and what games can see.

### Use PadRelay with the controller (Experimental)

With PadRelay in front, the **D-pad** moves between buttons, **A** selects and **B** goes back. Selecting a button on the controller picture takes you to its actions, and **B** returns to that button. You can also aim: the right pad moves the pointer, **R2** clicks and the left pad scrolls. On Windows, the **…** button opens the on-screen keyboard. **R2** and **A** do nothing until you move or aim, so pressing them to look them up won’t click anything. The pointer never clicks in other apps. While testing, hold **B** to leave.

This is on by default on Windows. If Steam already moves the pointer with your controller, PadRelay leaves it to Steam. PadRelay can’t check that on Linux, so turn it on in **Settings → Experimental** if you want it.

### Aim with the mouse

Click **Gyro**, a trackpad or a stick and choose **Mouse**. Start with the normal speed and try it in a game. **Test controls** shows the movement without moving the pointer.

- **Gyro** moves the pointer as you tilt the controller. If the pointer creeps while the controller lies still, run **Settings → Controller → Calibrate → Gyro** on a flat surface.
- **Trackpads** move the pointer by the distance you swipe. Lift your finger to start again from another place.
- **Sticks** control the speed. If the stick moves the pointer when you let go, open **Fine tuning** and raise the deadzone.

Existing layouts keep their saved numbers.

### Choose when gyro is active

1. Click **Gyro** and choose **Mouse**, **Left stick** or **Right stick**.
2. Under **When it works**, choose **Always**, **While L2 is held** or **Touching right pad**. **Choose a button…** takes any other button, key or mouse button, on the picture or from a list.
3. With more than one button, choose **All of them together** or **Any one of them**. They can work **While held**, as **Press for on and off** or as **Pause while held**.

The buttons keep doing what they did before. Keyboard and mouse actions on the same controller work too. Physical keyboards and mice are shared by all players on Windows and local Linux X11 desktops. PadRelay filters out its own simulated presses, so if another player uses the same key, release it before pressing it again.

On Wayland, choose controller inputs or map the key or mouse button to your controller. On X11, side buttons require XInput 2. Windows desktop restrictions can prevent key detection, for example when playing with elevated permissions. Use a controller shortcut if your game blocks desktop input.

**Save for PadRelay Legacy…** explains any changes before it writes the file, and turns off gyro in sets with shortcuts that Legacy can’t use.

For the terminal, try `axis gyro --target mouse --activation "lt+rpad-touch"`. Use `+` for all, `|` for any, and an optional `toggle:` or `pause:` prefix. Run `controls` to find input names and key IDs.

### Use a touchpad as a stick

Click a trackpad and choose what it moves: either stick, the mouse, the D-pad, or the D-pad while clicked. The two pads can do different things. **Click** and **Touch** can each have their own action.

## Find a controller and try sounds

1. Wake the controller and open **Settings → Controller → Find my controller**. With more than one, choose its **Pad** at the top.
2. Choose **Find Pad 1**. The phone ring repeats for up to 30 seconds. Only that controller plays it.
3. Press **Steam** on it to stop. That press does nothing else.

Use **Preview once** to compare built-in sounds or a saved clip on the controller. **Listen on PC** plays the melody or recording through the computer. Choose **Import audio…** to trim your own recording. Saving a clip from Find keeps your automatic sounds unchanged.

The controller has to be awake and connected. With Steam’s controls the search uses vibration. If Steam takes the Steam button, choose **Stop**.

### Controller sounds

Open **Settings → Controller → Sounds**. All three start off. Choose one, pick a sound, listen to it and turn it on.

- **On connect** plays on the controller or this PC when a pad connects while PadRelay is running.
- **Steam hold** plays a goodbye of up to 1.5 seconds when you hold Steam alone for three seconds. A Steam button assignment takes priority. PadRelay skips the cue if the layout uses that button for an action, a set shortcut or gyro activation. The cue does not power off the controller.
- **On disconnect** plays on the PC. Losing the wireless connection can trigger it too.

**Import audio…** accepts local WAV, MP3, FLAC, Ogg Vorbis, M4A (AAC or ALAC) and AIFF files up to 64 MiB. Choose mono or stereo, up to 10 minutes at 48 kHz or 5 minutes at 96 kHz stereo. Click the waveform to set a start point, adjust **Length** and choose **Save clip**. The library holds up to 24 clips of up to 30 seconds each. You can also open a recording with `--review-sound "recording.mp3"`. Opening it starts a review without playing or saving the file.

Melodies and recordings use the controller’s haptic motors. Playback is experimental. Simple notes work best. Try USB-C first, especially if wireless playback sounds rough. The original file stays intact. Controller sounds, Find preferences and clip names stay on this computer and out of shared layouts. The controller's firmware and factory power sounds stay unchanged. **Vibration and alerts** has separate short WAV cues for button sets.

## Keep a favorite layout

Under **Controls → … → Share or copy controls**, select a layout and choose **Add to favorites**. Give it a name and choose **Save favorite**. For your current controls, enter the name first. The **Favorites** tab keeps that copy on this computer even if its source changes. Choose **Use these controls** to apply a favorite. **Remove…** deletes just the favorite.

## Switch computers or bring over a layout

**Ready-made controls** are a quick start for a couch or desktop PC: **Xbox and mouse**, **Game and PC in one**, **Mouse and media remote** and **Plain Xbox controller**. Find them in the **…** menu next to **Test controls** and change whatever you like afterwards. From a terminal, use `padrelay-next preset list` or `padrelay-next preset NAME [--apply]`.

To give your controls to a friend or a second computer, open **…** and choose **Share or copy controls…**.

1. Choose **Save as a file…** and send the file. Its own menu has **Save for PadRelay Legacy…** for a friend who still uses that.
2. On the other computer, choose **Open a file…**. Steam Input layouts (VDF) work too. Read the notes about anything that can’t be copied.
3. Look at what changes, then choose **Use these controls**. **Undo** brings the old ones back.

To copy controls from PadRelay Legacy, open **Settings → Fix a problem → Copy controls from PadRelay Legacy**. It brings over button-set vibration and alerts, including settings kept separately by the earlier Linux app. The originals stay in place. Game files, battery alerts and calibration belong to the computer where you play.

PadRelay keeps `preferences.json` under `%APPDATA%\PadRelay-Next` on Windows or `$XDG_CONFIG_HOME/PadRelay-Next` (normally `~/.config/PadRelay-Next`) on Linux. It also keeps dated copies there. **Settings → Fix a problem → Go back to earlier controls** opens one of them, and you can undo that too.

## Connect a controller

Use USB-C, a paired puck or Bluetooth. **Settings → Controller → Connect a controller** shows how to pair each one. Steam can stay closed. Turn off Steam Input for the same game to avoid double presses.

<details>
<summary>Use Steam’s controls instead</summary>

- **Copy a Steam layout.** Open its VDF file through **Share or copy controls…**. PadRelay then runs the controls itself, without Steam.
- **Let Steam handle the controller.** Open **Settings → Fix a problem → Use Steam’s controls instead** and choose **Watch setup** for the illustrated [shortcut](https://help.steampowered.com/en/faqs/view/4B8B-9697-2338-40EC) and [controller layout](https://store.steampowered.com/news/group/45479024/view/508485755865138098) steps. Use Space to pause or play, the arrow keys to step through and Esc to go back. Choose **PadRelay** on the same page to switch back.

This choice lasts until you quit. The guide never starts Steam or changes your settings.

</details>

| Platform | Live Xbox output | Terminal tools |
| --- | --- | --- |
| Windows x64 | Native Rust output uses usbip-win2. Interactive Setup offers the pinned driver if missing, and **Settings → Fix a problem → Check everything** can add it later. [First-use guide](packaging/windows/FIRST-USE-GUIDE.txt) | `PadRelay-Next-CLI.exe help` |
| Linux x86-64 | The .deb and .rpm include the controller and uinput access rules. Run PadRelay as your desktop user. [Player guide](packaging/linux/PLAYER-GUIDE.md) | `padrelay-next help` |

### Windows sign-in and lock screen (Experimental)

Turn on **Settings → App & updates → Start with this PC**, then **Settings → Experimental → Use the controller to sign in to Windows**. If you already use it, choose **Update service** when offered and approve the Windows prompt. Keep a physical keyboard nearby for the first test. You need the usbip-win2 driver and administrator approval for the sign-in service. Connect your controller with the puck, Bluetooth or USB-C. PadRelay detects the connection automatically.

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

**After unlock**, PadRelay closes the sign-in keyboard and mouse connection and resumes your saved mappings. With the sign-in service running, the stock **All games** layout in direct mode also gives you a right trackpad mouse, right pad click or **R4** for left click, left pad scrolling and right click, and **Quick** for the keyboard. A and the triggers resume their Xbox controls. Custom layouts stay as saved. Choose the ready-made **Xbox and mouse** if you also want **Steam** to open Big Picture.

After a PadRelay update, the service in Program Files may still be running the earlier version. Open **Settings → Fix a problem → Check everything** and choose **Update service…**. If the service is already up to date but stopped, choose **Start service…**. Approve the Windows permission prompt. PadRelay stays open and checks the result. If you cancel or Windows reports an error, the message appears on the card.

The isolated `PadRelaySignIn` service runs from `C:\Program Files\PadRelay-Next\service` and never loads user profiles or macros. You can also run `PadRelay-Next-CLI.exe sign-in status`, `enable` or `disable`.

### Start playing from the couch (Experimental)

In Windows, open **Settings → Experimental**. You can use each part separately.

1. **Wake from sleep with the Steam button** checks connected Steam Controller hardware when you open the page. Plug the puck directly into a motherboard USB port and choose **Check again** if needed. When Windows offers a wake control, choose **Enable wake** and approve the Windows prompt. PadRelay checks the matching devices again before reporting the result. It leaves unrelated keyboards, mice, USB hubs and power plans alone.
2. **Use the controller to sign in to Windows** enables [controller input at the Windows lock screen](#windows-sign-in-and-lock-screen-experimental). You enter your own PIN or password. PadRelay never saves it. Keep a keyboard nearby for the first test.
3. Under **Open an app after sign-in**, select **Choose app**. Pick a trusted local Windows app (`.exe`) or a shortcut (`.lnk`) to one. Check its target and launch options before you confirm. This also enables **Start with this PC** if needed. Disable the other app’s own Windows startup option to avoid two launch requests.
4. Use **Open now** to test your choice. Turn off **Also open after unlock or wake** if you only want the app at sign-in. With it on, PadRelay also opens the app after you unlock Windows or wake without a lock screen, including with a keyboard.

You can choose a game launcher, media center, your own app or, for example, [Playnite Fullscreen](https://api.playnite.link/docs/manual/gettingStarted/playniteFullscreenMode.html). Nothing else needs to be installed for app selection.

- For a plain app, PadRelay tries to bring an existing window forward. Windows can limit focus changes.
- To keep your own setup, choose a Windows shortcut with the launch options and **Start in** folder you use. A shortcut sends that command each time, even when its target is already running. This can reopen an app that hides in the system tray. Choose the shortcut again if you change its target, arguments or working folder. Only local, non-elevated Windows executables are supported.
- **Change** selects another app. **Turn off** forgets the choice. Disabling **Start with this PC** pauses automatic opening. Use **Resume** to turn startup back on. The setting belongs to this Windows account and installation. If you used a portable preview, choose the app again in the installed copy. Shared layouts cannot set it.

### Wake a Windows PC from sleep

Connect the controller and open **Settings → Fix a problem → Check everything**. Look for **Wake from sleep** next to your connection. This read-only check uses [Windows device power information](https://learn.microsoft.com/en-us/windows/win32/power/device-power-management). A missing entry means PadRelay could not match a device. A wake-enabled entry means Windows has enabled wake for a matching device. Only a sleep test confirms whether the Steam button works.

1. Start with the puck plugged directly into a motherboard USB port. A wired controller can use USB wake too. Bluetooth depends on the PC's radio and driver.
2. The PC must supply standby power to the port and support [USB wake](https://learn.microsoft.com/en-us/windows-hardware/drivers/usbcon/remote-wakeup-of-usb-devices). Wake is a Windows device setting and stays in effect if you remove PadRelay. To undo it, clear **Device Manager → device properties → Power Management → Allow this device to wake the computer** on the matching device.
3. Choose **Sleep**, wait for the PC to settle, then press **Steam**. Keep the PC's power button within reach for the first test. After waking, `powercfg /lastwake` can help identify what woke Windows.

**Starting after a full shutdown** needs motherboard support, standby power to the USB port and a compatible receiver. Check your motherboard manual for USB power-on from S5. Windows cannot verify that the Steam button will start the machine from that state. PadRelay leaves the BIOS alone. If the board supports it, save your work, try a full shutdown and test the button separately. Otherwise use Sleep.

On Windows, PadRelay 2's installer automatically detects an older **PadRelay Legacy** installation and offers to remove it cleanly (keeping your Legacy profiles in `%APPDATA%\PadRelay` and keeping `usbip-win2` installed) so only one copy of PadRelay is installed. If you keep it, PadRelay asks once whether to remove it, and **Check everything → Remove Legacy** does it later.

## Build from source

Use a current stable Rust toolchain. The [2.3.2 source ZIP](https://github.com/DeusesPR/PadRelay/releases/download/padrelay-next-v2.3.2/PadRelay-v2.3.2-source.zip) includes the pinned SDL source. Extract it and skip to the Windows or Linux steps below. For a Git checkout, use the commands here. The [development workspace](../tools/PadRelay.code-workspace) includes build, test and packaging tasks.

The ZIP also includes the locked Windows and Linux crate archives in `dependency-sources/`. Cargo uses its own registry cache by default. For an offline build, you need the crates.io index metadata already cached. Copy the `.crate` files to the matching crates.io directory under `$CARGO_HOME/registry/cache/` and set `CARGO_NET_OFFLINE=true`. The default Cargo home is `.cargo` in your home directory.

```sh
git clone --branch padrelay-next-v2.3.2 https://github.com/DeusesPR/PadRelay.git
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
