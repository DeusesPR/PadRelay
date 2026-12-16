# PadRelay Legacy for Linux · Desktop preview 0.3.0

For the Rust editor shared with Windows, see [PadRelay](https://github.com/DeusesPR/PadRelay/tree/rust-next/rust).

Use a 2026 Steam Controller as an Xbox controller without running Steam. This x86-64 preview includes a graphical editor and offline testing. Physical controllers and games still need field testing.

[**Ubuntu / Debian (.deb)**](https://github.com/DeusesPR/PadRelay/releases/download/linux-v0.3.0/PadRelay-linux-x86_64.deb) · [**Fedora (.rpm)**](https://github.com/DeusesPR/PadRelay/releases/download/linux-v0.3.0/PadRelay-linux-x86_64.rpm) · [Portable archive](https://github.com/DeusesPR/PadRelay/releases/download/linux-v0.3.0/PadRelay-linux-x86_64.tar.gz)

## Start playing

1. Open the package for your distribution in its software installer. Choose **Install** and approve the system prompt. The package sets up controller permissions. Reconnect your controller or puck after installation.
2. Open **PadRelay** from Applications. Plug in via USB-C, use your wireless puck or pair via Bluetooth. You can edit and test offline.
3. Click a control on either side of the controller. Choose an Xbox, keyboard, mouse or PadRelay action. For an alternate set, click the button you want to hold, choose **Switch sets**, then **While held** and **Edit buttons**. Change any controls in the new set.
4. Open **Test**. Press buttons on your controller or click and hold a control on the diagram. Check **Active set** and **Mapped action**. Game output stays paused while editing and testing.
5. Choose **Save & play** or **Minimize to play**, then start the game. Restore PadRelay to edit. Closing the app stops the relay.

![PadRelay desktop with front and back controls](../docs/media/linux.png)

**Add game** starts a profile from your default controls. Save it to activate automatic switching while you play. PadRelay checks running games locally. On X11 it can use window focus with python3-xlib. On Wayland, close one game before opening another or choose **Tools → Player profiles** to select a saved profile for each controller.

**Layouts & sharing** saves reusable controls and exchanges Linux profiles and compatible Windows JSON layouts. Check conversion warnings before applying a layout. Use JSON to share between Windows and Linux. Try the layout in **Test** before saving, especially if it can send keyboard or mouse input.

Open **Tools → Calibration & diagnostics** to measure stick drift, trigger travel or gyro bias. **Tools → Restore a backup** brings a previous save back into the editor. Use **Vibration & alerts** for action set feedback and battery warnings.

![Button editor](../docs/media/linux-edit.png)
![Offline testing](../docs/media/linux-test.png)

If your software installer cannot open a downloaded package, run `sudo apt install ./PadRelay-linux-x86_64.deb` or `sudo dnf install ./PadRelay-linux-x86_64.rpm` from the download folder. Packages target modern x86-64 desktop systems with Python 3.10+, GTK 3 and glibc 2.35+. Choose **Tools → Check setup** for permissions or **Updates** for Linux releases. Stop any earlier PadRelay terminal relay or user service before using the desktop app.

## How it works

PadRelay for Linux is a lightweight, native C++20 relay built against the repository's pinned SDL3 source (with PadRelay's Steam Controller reconnect and Steam-button timing patches) and the Linux kernel `uinput` subsystem.

## Key Features

- **No Steam required** — reads the 2026 Steam Controller directly over USB-C (`28de:1302`), the wireless puck (`28de:1304` / `28de:1305`), or Bluetooth LE (`28de:1303`) via HIDAPI `hidraw`.
- **Standard Xbox 360 virtual controllers** — exposes each connected controller via `/dev/uinput` as a Linux `xpad`-compatible `Microsoft X-Box 360 pad` (`045e:028e`), including force-feedback rumble forwarded back to the controller.
- **Hotplug & multiplayer** — plug, unplug, or wake up to 4 controllers dynamically. Virtual Xbox controllers are created and destroyed automatically.
- **No root at runtime** — a single one-time udev rule grants the active desktop user session (`uaccess`) access to `/dev/uinput` and Valve's `hidraw` interfaces.
- **Interactive terminal menu and commands** — remap face buttons, rear paddles (`l4`, `r4`, `l5`, `r5`), Quick Access (`quick`), trackpad clicks/directions, sticks, triggers, gyro-to-stick, Rapid, toggle modes, action sets, and rumble strength. Changes live-reload automatically.
- **Offline mapping simulator** — verify remappings deterministically with `padrelay simulate` even without hardware connected.

## Portable archive and terminal options

Extract the downloaded `PadRelay-linux-x86_64.tar.gz` archive:

```bash
tar -xzf PadRelay-linux-x86_64.tar.gz
cd PadRelay-linux-x86_64
```

### 1. One-time permission setup (requires `sudo` once)

The package is built on Ubuntu 24.04 x86-64. Run the relay as your regular desktop user. The rules let processes in your active session create virtual input devices. Install them only on a computer where you trust the local applications. You can try `./bin/padrelay simulate` without installing the rules.

```bash
sudo ./packaging/setup-udev.sh
```

This installs `/etc/udev/rules.d/60-padrelay.rules` and `/etc/modules-load.d/padrelay-uinput.conf`, loads `uinput`, and triggers udev. If your controller or puck was already plugged in, unplug and reconnect it once.

To remove those system rules later:

```bash
sudo ./packaging/setup-udev.sh --uninstall
```

Run `./padrelay-gui` for the desktop editor. The portable version requires GTK 3, PyGObject and Cairo. The remaining commands are optional.

### 2. Optional user-space install (no root)

```bash
./install.sh                  # installs ~/.local/bin/padrelay
./install.sh --with-service   # also installs ~/.config/systemd/user/padrelay.service
```

### 3. Verify setup without root

```bash
./bin/padrelay doctor
```

### 4. Start relaying

```bash
./bin/padrelay run
```

Connect your 2026 Steam Controller over USB-C, wireless puck, or Bluetooth. Check the game's input settings for the virtual Xbox 360 controller.

To run automatically in the background as your normal user (if installed with `--with-service`):

```bash
systemctl --user daemon-reload
systemctl --user enable --now padrelay.service
```

## Remapping & Configuration

Profile path defaults to `$XDG_CONFIG_HOME/padrelay/profile.conf` (usually `~/.config/padrelay/profile.conf`). Saving changes updates a running `padrelay run` automatically (or send `SIGHUP`).

### Interactive Terminal Configuration UI

```bash
padrelay configure
```

- `Up`/`Down` (or `j`/`k`): select control
- `Left`/`Right`/`Enter`: change Xbox output or axis target
- `m`: cycle button mode (`held`, `toggle`, `rapid`) and `+`/`-` for rapid rate (`1..25 Hz`)
- `Tab`: switch between **Buttons** and **Axes & Rumble**
- `s`: save profile, `r`: reset defaults, `q`: quit

### Scriptable CLI

```bash
# Map rear paddles to jump / crouch / stick click
padrelay map l4 a
padrelay map r4 b
padrelay map l5 ls

# Rapid (12 Hz) on R5 -> Xbox X
padrelay map r5 x --mode rapid --rate 12

# Configure sticks, trackpads, or gyro-to-stick aiming
padrelay axis left-stick --deadzone 12 --curve precision
padrelay axis left-pad --target d-pad
padrelay axis gyro --target right-stick --activation lt --sensitivity 120

# Scale game rumble to 60%
padrelay rumble 60

# Inspect, test offline, or reset
padrelay show
padrelay simulate
padrelay devices
padrelay reset
```

### Action Sets (Shift Layers)

Edit `~/.config/padrelay/profile.conf` to add hold or toggle layers:

```ini
[set.shift]
trigger = l5
toggle = false
a = y
b = x
```

Holding `L5` switches to the `shift` layer; releasing `L5` returns cleanly to the base layout.

## Building from Source (Ubuntu x86_64)

Only trusted standard Ubuntu build tools and the repository's pinned `deps/SDL` submodule are needed:

```bash
sudo apt-get update
sudo apt-get install -y build-essential cmake ninja-build pkg-config libudev-dev rpm cpio desktop-file-utils xvfb xauth python3-gi python3-gi-cairo python3-cairo gir1.2-gtk-3.0

git submodule update --init --depth 1 deps/SDL
bash linux/scripts/build-package.sh
bash linux/tests/run_preview_tests.sh dist/linux/build/padrelay
xvfb-run -a python3 -B -m unittest discover -s linux/tests
bash linux/scripts/package-desktop.sh dist/linux/PadRelay-linux-x86_64
```

This prepares a temporary patched copy of `deps/SDL` (keeping the submodule clean), compiles `padrelay` statically against SDL3, runs all C++ unit tests, SDL Triton reconnect tests, and simulated CLI mapping tests, verifies shared-library dependencies, and writes:

- `.deb` and `.rpm` desktop packages with SHA-256 checksums
- `dist/linux/PadRelay-linux-x86_64.tar.gz`
- `dist/linux/PadRelay-linux-x86_64.tar.gz.sha256`

## License & Notices

Free software under **GPL-3.0-or-later**. See `licenses/PadRelay/LICENSE.txt`, `licenses/PadRelay/NOTICE.md`, and `NOTICE-LINUX.md` inside the archive.
