# PadRelay

**Play with your 2026 Steam Controller on Windows or Linux without running Steam.** PadRelay presents an Xbox 360 controller to your game. You can remap buttons, use the trackpads and gyro for aiming, and share the same layouts between systems.

## Download PadRelay 2.0.10 (stable)

| System | Download |
| --- | --- |
| Windows x64 | [Windows Setup](https://github.com/DeusesPR/PadRelay/releases/download/padrelay-next-v2.0.10/PadRelay-Next-Setup-x64.exe) |
| Ubuntu or Debian x86-64 | [DEB package](https://github.com/DeusesPR/PadRelay/releases/download/padrelay-next-v2.0.10/PadRelay-Next-linux-x86_64.deb) |
| Fedora or compatible x86-64 | [RPM package](https://github.com/DeusesPR/PadRelay/releases/download/padrelay-next-v2.0.10/PadRelay-Next-linux-x86_64.rpm) |
| Other Linux x86-64 | [Portable archive](https://github.com/DeusesPR/PadRelay/releases/download/padrelay-next-v2.0.10/PadRelay-Next-linux-x86_64.tar.gz) · [Setup guide](rust/packaging/linux/PLAYER-GUIDE.md) |

[Release notes](https://github.com/DeusesPR/PadRelay/releases/tag/padrelay-next-v2.0.10) · [SHA-256 checksums](https://github.com/DeusesPR/PadRelay/releases/download/padrelay-next-v2.0.10/SHA256SUMS.txt) · [Player guide](rust/README.md)

**Upgrading from 2.0.0–2.0.9, RC1 or RC2?** Choose **Tools → Updates & startup → Check now** in the version you have, or just run the new package. Later versions keep updates in **Settings**. On Windows, Setup closes a running PadRelay for you and reopens it after an in-app update. Look for **PadRelay** in your application menu. Your saved controls stay in place. The filenames still include `Next` so existing installations can update. On Windows, Setup detects PadRelay Legacy and offers to remove it while keeping your Legacy profiles in `%APPDATA%\PadRelay` and `usbip-win2` installed. If games can't see the controller because the driver is missing, open **Tools → Check setup** and choose **Install driver**. If you use the experimental Windows sign-in controller, the same page offers **Update service** or **Start service** when needed.

## Start playing

1. Install PadRelay. Windows may warn about the unsigned installer. Keep **Install** selected if Setup offers the **usbip-win2** driver. Games need it to see the controller. You can use the editor and **Test** without it.
2. Open **PadRelay**. Connect the controller by USB-C, a paired puck or Bluetooth. Quit any other controller relay.
3. Choose **Play**, then open your game as usual. [Automatic double input protection](rust/README.md#prevent-double-input) helps games see just the remapped controller.

![PadRelay with the left rear paddle mapped to repeat Xbox X](rust/docs/binding.png)

## Make the controls yours

- **[Remap a button](rust/README.md#remap-your-first-button)** by clicking it on the controller diagram. Start with **All games**. Add a game when it needs different controls.
- **[Aim with a touchpad](rust/README.md#aim-with-the-mouse)** by selecting **L pad** or **R pad**, then **Move → Send movement to**. Choose the mouse, either Xbox stick or a D-pad.
- **[Set up gyro](rust/README.md#choose-when-gyro-is-active)** with a button, touch, trigger or combination. Hold to aim, toggle on a press or pause while held. You can also use physical keys and mouse buttons on Windows and local X11.
- **[Share a layout](rust/README.md#switch-computers-or-bring-over-a-layout)** with another player or between Windows and Linux. Check a new mapping in **Test** before saving it.
- **[Find a controller](rust/README.md#find-a-controller-and-try-sounds)** or choose a sound for connecting and disconnecting. PadRelay leaves the controller firmware alone.
- **[Unlock Windows from the couch](rust/README.md#windows-sign-in-and-lock-screen-experimental)** with the optional controller keyboard and pointer. Open **Settings → Experimental features**. After sign-in the default All games layout keeps the right pad working as a mouse. You can also check [Steam button wake support](rust/README.md#wake-a-windows-pc-from-sleep).

[Get help with a control](https://github.com/DeusesPR/PadRelay/issues/new?template=controls.md) · [Report a problem](https://github.com/DeusesPR/PadRelay/issues/new/choose) · [Build from source](rust/README.md#build-from-source) · [Test and package](rust/qa/README.md) · [Contribute](CONTRIBUTING.md)

## Verify your download

Download [SHA256SUMS.txt](https://github.com/DeusesPR/PadRelay/releases/download/padrelay-next-v2.0.10/SHA256SUMS.txt) from the same release. In your downloads folder, run `Get-FileHash -Algorithm SHA256 .\PadRelay-Next-Setup-x64.exe` in PowerShell or `sha256sum --check --ignore-missing SHA256SUMS.txt` on Linux. The Windows hash should match the line for the installer. On Linux, look for your package name followed by `OK`.

[Code signing policy](docs/signing.md) · [Privacy policy](docs/signing.md#privacy-policy)

## PadRelay Legacy

The earlier Windows and Linux editions remain available. They install separately and may still be called **PadRelay** on your computer. Quit Legacy before using PadRelay 2. Choose **Guide → Legacy profiles** in PadRelay to copy your controls while keeping the originals.

[Windows 1.2.2](https://github.com/DeusesPR/PadRelay/releases/tag/padrelay-v1.2.2) · [Linux 0.3.1](https://github.com/DeusesPR/PadRelay/releases/tag/linux-v0.3.1) · [Legacy Windows guide](docs/guide.md) · [Legacy Linux guide](linux/README.md) · [Legacy editor tour](https://deusespr.github.io/PadRelay/editor.html) · [Legacy builds](docs/development.md)

## License

PadRelay source is available under the [GNU GPL version 3 or later](LICENSE.txt). The Rust edition ships under GPL version 3 with Slint. See the [Windows notices](rust/packaging/windows/THIRD-PARTY-NOTICES.txt) and [Linux notices](rust/packaging/linux/NOTICE-LINUX.md).

Based on [SISR](https://github.com/Alia5/SISR) and [VIIPER](https://github.com/Alia5/VIIPER) by Peter Repukat. See [credits and third-party notices](NOTICE.md). PadRelay is independent of Valve and Microsoft.
