# PadRelay for Linux (preview)

This x86-64 preview uses a terminal menu. The Windows graphical editor and its JSON layouts are not included. Real controller and game compatibility still needs testing.

**Use your 2026 Steam Controller in Linux games as a standard Xbox 360 controller without Steam.**

PadRelay for Linux is a lightweight, native C++20 relay built against the repository's pinned SDL3 source (with PadRelay's Steam Controller reconnect and Steam-button timing patches) and the Linux kernel `uinput` subsystem.

## Key Features

- **No Steam required** — reads the 2026 Steam Controller directly over USB-C (`28de:1302`), the wireless puck (`28de:1304` / `28de:1305`), or Bluetooth LE (`28de:1303`) via HIDAPI `hidraw`.
- **Standard Xbox 360 virtual controllers** — exposes each connected controller via `/dev/uinput` as a Linux `xpad`-compatible `Microsoft X-Box 360 pad` (`045e:028e`), including force-feedback rumble forwarded back to the controller.
- **Hotplug & multiplayer** — plug, unplug, or wake up to 4 controllers dynamically. Virtual Xbox controllers are created and destroyed automatically.
- **No root at runtime** — a single one-time udev rule grants the active desktop user session (`uaccess`) access to `/dev/uinput` and Valve's `hidraw` interfaces.
- **Interactive terminal menu and commands** — remap face buttons, rear paddles (`l4`, `r4`, `l5`, `r5`), Quick Access (`quick`), trackpad clicks/directions, sticks, triggers, gyro-to-stick, Rapid, toggle modes, action sets, and rumble strength. Changes live-reload automatically.
- **Offline mapping simulator** — verify remappings deterministically with `padrelay simulate` even without hardware connected.

## Quick Start (Prebuilt Archive)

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

Connect your 2026 Steam Controller over USB-C, wireless puck, or Bluetooth. Games (native Linux, Proton/Wine, RetroArch, etc.) will immediately see an Xbox 360 controller.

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
sudo apt-get install -y build-essential cmake ninja-build pkg-config libudev-dev

git submodule update --init --depth 1 deps/SDL
bash linux/scripts/build-package.sh
```

This prepares a temporary patched copy of `deps/SDL` (keeping the submodule clean), compiles `padrelay` statically against SDL3, runs all C++ unit tests, SDL Triton reconnect tests, and simulated CLI mapping tests, verifies shared-library dependencies, and writes:

- `dist/linux/PadRelay-linux-x86_64.tar.gz`
- `dist/linux/PadRelay-linux-x86_64.tar.gz.sha256`

## License & Notices

Free software under **GPL-3.0-or-later**. See `licenses/PadRelay/LICENSE.txt`, `licenses/PadRelay/NOTICE.md`, and `NOTICE-LINUX.md` inside the archive.
