# PadRelay for Linux · 2.3.0

PadRelay maps a 2026 Steam Controller to Xbox controls, a keyboard or a mouse on x86-64 Linux. It is packaged as **padrelay-next**. The PadRelay Legacy Linux package, its menu entry, its udev rules, and its user service stay in place.

The program runs as your desktop user. It is not an elevated app. It loads `libSDL3.so.0` from the same directory as the `padrelay-next` executable. Keep those two files together.

## Launch

- Installed package: open **PadRelay** in the application menu, or run `padrelay-next`.
- Portable archive: run `./padrelay-next` from the extracted folder.
- Offline editor, without opening a controller: `padrelay-next --offline`.

Quit any other controller relay first.

Settings are stored in `PadRelay-Next/preferences.json` under `$XDG_CONFIG_HOME` (usually `~/.config`). The PadRelay Legacy profile directory is left alone.

Connect your controller. When PadRelay says **Working**, open your game. Steam can stay closed. The switch at the top turns PadRelay **On** or **Off**.

Your controls work in every game and app. They pause while PadRelay is in front and continue as soon as you go back. Changes save themselves. On X11 and Sway, a game you added under **Games** gets its own controls when it is in front. Other desktops can’t say which window that is, so PadRelay looks for a running native, Wine or Proton game.

PadRelay prepares the Xbox controller and asks its local service to keep other apps in your desktop session from opening the physical one. It waits for this check before showing the Xbox controller to games, including after a reconnect. If the service is unavailable, play continues with shared access. Turning PadRelay off, disconnecting the controller or quitting releases access. A game that already opened the controller may need a restart. **Settings → Fix a problem → One press does two things** shows the last session and can turn this off.

If one press still does two things, choose only **Xbox 360 Controller** in the game. If that isn’t enough, the same page can start a native game for you. For Steam and Proton games, choose **Copy the text** and follow the steps there. Remove the text before moving or uninstalling PadRelay.

A corner message such as **Pad 1 connected** identifies a controller that joins during play. To open PadRelay with the Steam button, choose **Controls → Quick setup → Steam button → Open PadRelay**. The same button goes back to the game. If your game stays in front, keep playing or switch with **Alt+Tab**.

## Device permissions

The `.deb` and `.rpm` packages install the udev rule, `uinput` module-load snippet and socket-activated `padrelay-access` helper. The portable archive includes `packaging/setup-udev.sh`. Run that script once as root to install those files under `/etc` and `/usr/local/lib`. Run the editor as your normal desktop user.

Automatic protection needs systemd, a regular user session and a cgroup v2 kernel that supports temporary device rules. If the helper is unavailable, your mapped controls still work. Choose the Xbox controller in the game, or use the options above, if needed.

The rule grants the active desktop session access to `/dev/uinput` and the 2026 Steam Controller hidraw interfaces: USB-C `28de:1302`, wireless puck `28de:1304` and `28de:1305`, and Bluetooth LE `28de:1303`. Install it only on a computer where you trust the local applications. If the controller was already plugged in, unplug it and connect it again. You can still edit with `--offline` before the rule is installed.

A per-user `./install.sh` copies the editor into your account and does not change device permissions or copy the root setup script into your home directory.

## Try your controls

1. Connect your 2026 Steam Controller by USB-C, paired puck or Bluetooth.
2. Choose **Test controls** and press a button. **Movement** shows the sticks and triggers, and **Speed** shows live events. Games don’t get these presses.
3. Click a button on the picture, or choose **Pick with controller** (**Press to pick** in a small window) and press it. Choose what it should do. **Undo** takes back one step at a time.
4. The **…** menu next to **Test controls** has button sets, ready-made controls and sharing. You can open a Windows or Linux layout or a Steam file and see what changes before you use it.
5. Open **Settings → App & updates** to check for updates, change the theme or start PadRelay with your PC.

If you turn on **Start with this PC**, turn it off before removing the app. Your controls remain on this computer.

## Find a controller

Open **Settings → Controller → Find my controller** and choose **Find**. Press **Steam** on that controller to stop. The search stops after 30 seconds. If Steam handles the button, choose **Stop** in PadRelay.

Use **Preview once** to compare sounds. Choose **Import audio…** to trim a local WAV, MP3, FLAC, Ogg Vorbis, M4A or AIFF recording to 30 seconds or less. **Listen on PC** plays the clip through the computer. Custom playback through the controller motors is experimental. Try USB-C first.

**Settings → Controller → Sounds** offers optional connection and disconnection sounds. A three-second Steam hold can play a 1.5-second goodbye if the button is free. Your Steam mappings take priority. Factory startup and shutdown sounds stay unchanged. Controller sounds stay on this PC.

## Mouse and gyro

Click a trackpad and choose either stick, the mouse or the D-pad. Lift your finger to start again from another place.

Click **Gyro** and choose what tilting moves. Under **When it works**, choose always, while L2 is held, while you touch the right pad, or any other button. Physical keys and mouse buttons require a local X11 session. Controller buttons and the keys and mouse buttons they send work on Wayland too.

## Test coverage

The Linux kernel tests exercise four virtual controllers, keyboard, mouse and the rumble path using simulated controller input. Physical controller input, in-game output, wireless reconnection and motor feedback still need end-to-end checks on hardware.

## Source and licenses

`SOURCE-REVISION.txt` records the PadRelay commit, the package version `2.3.0`, and the pinned SDL revision. `NOTICE-LINUX.md` and the `licenses` directory carry the GPL text, project credits, SDL and HIDAPI notices, and the Rust component list.

This binary is GPL-3.0-only because it includes Slint under GPL-3.0-only. PadRelay project source is GPL-3.0-or-later. SDL3 in this package is the patched shared library built beside the executable, under the zlib license.

PadRelay is based on SISR by Peter Repukat (Alia5). PadRelay is an independent project and is not affiliated with Valve Corporation or Microsoft Corporation. Steam, Steam Controller, and Xbox are trademarks of their owners.
