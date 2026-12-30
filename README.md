<p align="center"><img src="docs/media/padrelay.svg" width="88" alt=""></p>
<h1 align="center">PadRelay</h1>
<p align="center"><strong>Your 2026 Steam Controller, without Steam.</strong><br>
Remap every button, aim with gyro and give each game its own controls. Free for Windows and Linux.</p>
<p align="center"><a href="https://deusespr.github.io/PadRelay/">Website</a> · <a href="rust/README.md">Guide</a> · <a href="https://github.com/DeusesPR/PadRelay/releases/latest">What’s new</a> · <a href="https://github.com/DeusesPR/PadRelay/issues/new/choose">Get help</a></p>

![PadRelay with the upper left paddle set to repeat X](rust/docs/binding.png)

## Download

| System | Get PadRelay |
| --- | --- |
| **Windows** 64-bit | [Setup](https://github.com/DeusesPR/PadRelay/releases/latest/download/PadRelay-Next-Setup-x64.exe) |
| **Ubuntu, Debian** x86-64 | [DEB package](https://github.com/DeusesPR/PadRelay/releases/latest/download/PadRelay-Next-linux-x86_64.deb) |
| **Fedora** x86-64 | [RPM package](https://github.com/DeusesPR/PadRelay/releases/latest/download/PadRelay-Next-linux-x86_64.rpm) |
| **Other Linux** x86-64 | [Portable archive](https://github.com/DeusesPR/PadRelay/releases/latest/download/PadRelay-Next-linux-x86_64.tar.gz) · [How to set it up](rust/packaging/linux/PLAYER-GUIDE.md) |

**Optional 3D files · [CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/)** — [Try the viewer](https://deusespr.github.io/PadRelay/#controller), [download the simplified PadRelay model](https://deusespr.github.io/PadRelay/controller/model/PadRelay-3D.zip) or [get Valve’s original STL, STEP and drawing](https://github.com/DeusesPR/PadRelay/releases/tag/controller-2026-v1). Both downloads are for noncommercial use. Already have the model? Update the app to see the improved grip texture in 2.3.2.

Already have it? Open **Settings → App & updates → Check now**. In 2.2, look under **Settings → PadRelay**. In 2.1 the button is right under **Settings**, in 2.0 under **Tools → Updates & startup**. Your controls stay in place.

## Start playing

1. **Install.** Windows may warn about an unknown publisher because Setup isn’t signed yet. Keep the **usbip-win2** driver selected. Games need it to see your controller.
2. **Connect** your controller with USB-C, the wireless puck or Bluetooth.
3. **Play.** Open PadRelay, then switch to your game. PadRelay pauses input for all players while you edit and resumes it when you switch back.

If a game reacts twice to one press, see [Prevent double input](rust/README.md#prevent-double-input).

## What you can do

- **[Remap any button](rust/README.md#remap-your-first-button)** to Xbox, keyboard or mouse, with one click on the picture.
- **[Aim with gyro](rust/README.md#choose-when-gyro-is-active)** or [a touchpad](rust/README.md#aim-with-the-mouse), as a mouse or a stick.
- **[Give each game its own controls](rust/README.md#switch-between-a-game-and-the-editor)** and [share a layout](rust/README.md#switch-computers-or-bring-over-a-layout) between Windows and Linux.
- **Play with four controllers**, each with its own controls.
- **Stay on the couch.** Under **Settings → Experimental**, the controller can [work PadRelay’s window](rust/README.md#use-padrelay-with-the-controller-experimental) and [sign in to Windows](rust/README.md#windows-sign-in-and-lock-screen-experimental). On supported Windows PCs, [wake from sleep and open your own app or shortcut](rust/README.md#start-playing-from-the-couch-experimental).

PadRelay leaves the controller’s firmware alone. Quit it and the controller works with Steam as before.

## Verify your download

Get [SHA256SUMS.txt](https://github.com/DeusesPR/PadRelay/releases/latest/download/SHA256SUMS.txt), then run this in your downloads folder and compare the result.

```powershell
Get-FileHash -Algorithm SHA256 .\PadRelay-Next-Setup-x64.exe   # Windows
```

```sh
sha256sum --check --ignore-missing SHA256SUMS.txt              # Linux
```

[Code signing policy](docs/signing.md) · [Privacy policy](docs/signing.md#privacy-policy)

## Help build it

[Build from source](rust/README.md#build-from-source) · [Test and package](rust/qa/README.md) · [Contribute](CONTRIBUTING.md) · [Report a problem](https://github.com/DeusesPR/PadRelay/issues/new/choose)

## PadRelay Legacy

The first Windows and Linux editions are still here. Quit Legacy before you use PadRelay 2, then choose **Settings → Fix a problem → Copy controls from PadRelay Legacy**.

[Windows 1.2.2](https://github.com/DeusesPR/PadRelay/releases/tag/padrelay-v1.2.2) · [Linux 0.3.1](https://github.com/DeusesPR/PadRelay/releases/tag/linux-v0.3.1) · [Windows guide](docs/guide.md) · [Linux guide](linux/README.md) · [Editor tour](https://deusespr.github.io/PadRelay/editor.html) · [Builds](docs/development.md)

## License

**Software.** PadRelay’s code is licensed under the [GNU GPL version 3 or later](LICENSE.txt) (GPL-3.0-or-later). The Rust app ships under GPL-3.0-only with Slint. See the [Windows](rust/packaging/windows/THIRD-PARTY-NOTICES.txt) and [Linux](rust/packaging/linux/NOTICE-LINUX.md) notices.

**3D controller files.** [Original CAD and drawings](https://gitlab.steamos.cloud/SteamHardware/SteamController/-/tree/e10919b4b86249817aaca1160aa136ef5622c533) © 2026 Valve Corporation. These files, [PadRelay’s adapted app and web model](https://deusespr.github.io/PadRelay/controller/model/CREDITS.txt) and the earlier [Blender study](tools/blender/MODEL-CREDITS.txt) are separately licensed under [CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/). Use them only for noncommercial purposes. Keep the credits and license, identify changes and share adaptations under the same terms. Valve does not sponsor or endorse PadRelay.

Based on [SISR](https://github.com/Alia5/SISR) and [VIIPER](https://github.com/Alia5/VIIPER) by Peter Repukat. See [credits and third-party notices](NOTICE.md). PadRelay is independent of Valve and Microsoft.
