# PadRelay for Linux · 2.0.10

PadRelay maps a 2026 Steam Controller to Xbox controls, a keyboard or a mouse on x86-64 Linux. It is packaged as **padrelay-next**. The PadRelay Legacy Linux package, its menu entry, its udev rules, and its user service stay in place.

The program runs as your desktop user. It is not an elevated app. It loads `libSDL3.so.0` from the same directory as the `padrelay-next` executable. Keep those two files together.

## Launch

- Installed package: open **PadRelay** in the application menu, or run `padrelay-next`.
- Portable archive: run `./padrelay-next` from the extracted folder.
- Offline editor, without opening a controller: `padrelay-next --offline`.

Quit any other controller relay before choosing **Play**. Test keeps game, keyboard, and mouse output paused. With a controller and `/dev/uinput` available, **Save & play** starts the relay.

Settings are stored in `PadRelay-Next/preferences.json` under `$XDG_CONFIG_HOME` (usually `~/.config`). The PadRelay Legacy profile directory is left alone.

**PadRelay input** is the default. Connect your controller, choose **Play** and open your game. Steam can stay closed. If another source is active, choose **Tools → Controller input → Use PadRelay input**. The optional Steam guide is under **Advanced → Watch setup**.

Choose **Play** before opening the game normally. **Prevent double input automatically** is on by default. PadRelay prepares the Xbox controller and asks its local service to keep other apps in your desktop session from opening the physical pad. It waits for this check before showing the Xbox controller to games, including after a reconnect. If the service is unavailable, play continues with shared access. Returning to the editor, disconnecting the controller or quitting the relay releases access. A game that already opened the controller may need a restart. Open **Tools → Controller input → Fix double input** to check the last session or turn this off.

If one press still triggers two actions, select only **Xbox 360 Controller** in the game. If that isn’t enough, the same panel offers **Play & launch** for a native executable. For Steam and Proton games, use **Copy option** and follow the steps there. Remove the option before moving or uninstalling PadRelay.

Choose **Guide → Try a remap** to practice without changing your controls. Under **Controls for**, choose a shared layout or **Add game** to set up one game. A button set is optional.

**Play** works on any supported desktop. On X11 and Sway, switching from PadRelay to a game you added and saved can start play automatically. Other apps leave the editor open. On desktops that cannot identify the focused game, choose **Play**. To switch manually every time, turn off **Play when I switch to a saved game** in **Settings**.

A corner message such as **Pad 1 connected** identifies a controller that joins during play. If you map **Steam → PadRelay → Open PadRelay editor**, tap Steam to edit and tap it again to return. If your game stays in front, keep playing or switch to PadRelay with **Alt+Tab**.

If asked to save, **Cancel** returns to editing. **Keep draft & play** uses saved controls and keeps your edits until you quit. **Discard & play…** asks before clearing unsaved edits and undo history across all profiles. **Save & play** applies your edits.

**Test** stays paused when you switch apps. On X11, click the Test mode reminder to resume with saved controls and keep your draft. You can also touch the right trackpad to aim inside the reminder and keep your finger there while you squeeze and release R2. Press a controller button again to bring back a missed reminder. On Wayland, choose **Play** in PadRelay.

## Device permissions

The `.deb` and `.rpm` packages install the udev rule, `uinput` module-load snippet and socket-activated `padrelay-access` helper. The portable archive includes `packaging/setup-udev.sh`. Run that script once as root to install those files under `/etc` and `/usr/local/lib`. Run the editor as your normal desktop user.

Automatic protection needs systemd, a regular user session and a cgroup v2 kernel that supports temporary device rules. If the helper is unavailable, Play still sends mapped controls. Use the in-game controller selector or the SDL options above if needed.

The rule grants the active desktop session access to `/dev/uinput` and the 2026 Steam Controller hidraw interfaces: USB-C `28de:1302`, wireless puck `28de:1304` and `28de:1305`, and Bluetooth LE `28de:1303`. Install it only on a computer where you trust the local applications. If the controller was already plugged in, unplug it and connect it again. You can still edit with `--offline` before the rule is installed.

A per-user `./install.sh` copies the editor into your account and does not change device permissions or copy the root setup script into your home directory.

## Try your controls

1. Connect your 2026 Steam Controller by USB-C, paired puck or Bluetooth.
2. Choose **Test** and press a button. Try **Movement** for both sticks and triggers, or **Timing** for live events.
3. In **Controls**, click a control on the picture or choose **Press to edit**. Use **Save & play** to save and minimize. Reopen PadRelay to make changes.
4. In **Layouts**, try a Windows or Linux layout, a Steam file or a profile from a previous release. Check the review before you save. Test keeps keyboard, mouse and Xbox output inside the editor.
5. **Tools** includes player profiles, calibration, backups and setup checks. **Settings** has startup, display options and optional daily update checks.

If you turn on **Start with your computer**, turn it off before removing the app. Your personal profiles remain on this computer.

## Find a controller

Choose the connected pad in the editor, then **Tools → Find controller → Find**. Press **Steam** on that pad to return to the editor. The search stops after 30 seconds. Steam Input uses vibration. If Steam handles the button, click **Stop** in PadRelay.

Use **Preview once** to compare sounds. Choose **Import audio…** to trim a local WAV, MP3, FLAC, Ogg Vorbis, M4A or AIFF recording to 30 seconds or less. **Listen on PC** plays the clip through the computer. Custom playback through the controller motors is experimental. Try USB-C first.

**Tools → Controller sounds** offers optional connection and disconnection sounds. A three-second Steam hold can play a 1.5-second goodbye if the button is free. Your Steam mappings take priority. Factory startup and shutdown sounds stay unchanged. Controller sounds stay on this PC.

## Mouse and gyro

In **Controls**, choose **L pad** or **R pad**, then **Move**. Choose either Xbox stick, mouse movement or a D-pad. For mouse movement, try **Linear** at **100%**. Lift your finger before repositioning it.

Choose **Gyro** and an output. Under **Activate gyro**, use **More…** for shortcuts. Hold, toggle or pause with a single input, all inputs together or any one input. Physical keys and mouse buttons require a local X11 session. Controller controls and the keys and mouse buttons they send work on Wayland too.

## Test coverage

The Linux kernel tests exercise four virtual controllers, keyboard, mouse and the rumble path using simulated controller input. Physical controller input, in-game output, wireless reconnection and motor feedback still need end-to-end checks on hardware.

## Source and licenses

`SOURCE-REVISION.txt` records the PadRelay commit, the package version `2.0.10`, and the pinned SDL revision. `NOTICE-LINUX.md` and the `licenses` directory carry the GPL text, project credits, SDL and HIDAPI notices, and the Rust component list.

This binary is GPL-3.0-only because it includes Slint under GPL-3.0-only. PadRelay project source is GPL-3.0-or-later. SDL3 in this package is the patched shared library built beside the executable, under the zlib license.

PadRelay is based on SISR by Peter Repukat (Alia5). PadRelay is an independent project and is not affiliated with Valve Corporation or Microsoft Corporation. Steam, Steam Controller, and Xbox are trademarks of their owners.
