# PadRelay

**Use your 2026 Steam Controller on Windows or Linux without installing or running Steam.**

[**PadRelay 2.0 RC2**](https://github.com/DeusesPR/PadRelay/releases/tag/padrelay-next-v2.0.0-rc.2) adds automatic double input protection on Windows and Linux. Quit PadRelay Legacy, choose **Play** in the preview, then open your game as usual. [See how it works](https://github.com/DeusesPR/PadRelay/tree/padrelay-next-v2.0.0-rc.2/rust#prevent-double-input).

[**Download RC2 for Windows or Linux**](https://github.com/DeusesPR/PadRelay/releases/tag/padrelay-next-v2.0.0-rc.2) · [Remap your first button](https://github.com/DeusesPR/PadRelay/tree/padrelay-next-v2.0.0-rc.2/rust#remap-your-first-button) · [Bring over your controls](https://github.com/DeusesPR/PadRelay/tree/padrelay-next-v2.0.0-rc.2/rust#switch-computers-or-bring-over-a-layout)

## PadRelay Legacy

The original Windows and Linux editions are now **PadRelay Legacy**. The downloads below still show **PadRelay** on your computer. Existing installations and saved profiles keep working.

[**Download for Windows x64 · 1.2.1**](https://github.com/DeusesPR/PadRelay/releases/download/padrelay-v1.2.1/PadRelay-Setup-x64.exe) · [**Linux .deb · 0.3.0**](https://github.com/DeusesPR/PadRelay/releases/download/linux-v0.3.0/PadRelay-linux-x86_64.deb) · [**Linux .rpm · 0.3.0**](https://github.com/DeusesPR/PadRelay/releases/download/linux-v0.3.0/PadRelay-linux-x86_64.rpm) · [Watch the 30-second demo](https://deusespr.github.io/PadRelay/#trailer) · [Explore the editor](https://deusespr.github.io/PadRelay/editor.html) · [Player guide](docs/guide.md)

PadRelay Legacy makes your controller appear as an Xbox 360 controller. Play games with Xbox controller support without adding them to Steam. Your games can still require their own launchers.

**Linux desktop preview** · [Install and get started](linux/README.md) with clickable front and back views, per-player profiles, keyboard and mouse actions, offline testing and JSON layouts shared with Windows. Hardware feedback is welcome.

## Windows features

- **Edit with confidence.** Undo or redo a change, restore recent saves, calibrate each player slot and [check your setup](docs/guide.md#tools-for-each-player).
- **Plug in and play.** Connect over USB-C, a paired puck or Bluetooth. Standalone is the default. [Steam Input](docs/guide.md#steam-input) is optional.
- **Remap buttons and set actions.** Click a control on the front or back, or press it on the controller. Add **Rapid** repeats or choose **Switch sets** on any button to hold or toggle another set. [Test your changes](docs/guide.md#test-a-button) and simulated shortcuts before saving, even with the controller disconnected.
- **Play together.** Use [one to four controllers](docs/guide.md#play-together) in Standalone. Each player gets a separate Xbox controller in games that support local multiplayer. Use **Player profiles** in the tray to pick different controls for each person.
- **Keep controls for each game.** Find installed Steam, Epic, GOG and Xbox games. PadRelay [switches profiles](docs/guide.md#game-profiles) when you bring a game to the front.
- **Use the whole controller.** Aim with gyro, turn a trackpad into a mouse or put jump on a rear paddle. Switch between [action sets](docs/guide.md#switch-controls-during-play) with a held button, a two-button shortcut, vibration, a pop-up or a custom sound.
- **Save and share layouts.** Open **Layouts & sharing** to save reusable copies in **My layouts** or export one JSON file with optional sounds. A friend can [import and test it](docs/guide.md#share-a-layout) on their own PC. [Browse community layouts](https://github.com/DeusesPR/PadRelay/issues?q=is%3Aissue%20label%3Alayout) or [share your own](https://github.com/DeusesPR/PadRelay/issues/new?template=layout.md).

[![PadRelay’s native Windows editor showing B mapped to Xbox X](docs/media/PadRelay-4K.png)](https://deusespr.github.io/PadRelay/editor.html)

## Start playing

1. [Download PadRelay Legacy](https://github.com/DeusesPR/PadRelay/releases/download/padrelay-v1.2.1/PadRelay-Setup-x64.exe) on Windows 10 version 1903 or later or Windows 11 x64. Keep **Standalone** selected. Setup checks the USB/IP driver and installs it if needed. Windows may ask for administrator permission or a restart.
2. [Connect your controller](docs/guide.md#connect-your-controller) and open PadRelay. Use the default controls or edit them, then try **Test**. Choose **Save & play** to save and minimize, or **Save** (**Save changes** while offline) to keep editing.
3. With default controls, choose **Minimize to play** and start your game. Click the PadRelay icon near the clock to return. Game input pauses while the editor is open.

**Stuck in Steam Input on Windows?** Install 1.2.1 over your copy, open PadRelay from Start and choose **Yes** to return to Standalone with your saved profiles.

**The 1.2.1 installer is unsigned.** Windows may show a warning. Get the installer from [GitHub Releases](https://github.com/DeusesPR/PadRelay/releases/tag/padrelay-v1.2.1) and [check your download](docs/guide.md#verify-your-download). [Code signing policy](docs/signing.md) · [Privacy policy](docs/signing.md#privacy-policy)

## Performance

In five synthetic Windows runs of version 1.1.0 across **499,996 events**, the PadRelay test process used a median **2.19% of one logical CPU** with one active simulated controller and **2.42% with four** on a Ryzen 9 9900X. All **124,999 button changes** reached the simulated reader.

With one simulated controller, the relay mapped 99% of decoded events within **20.4 µs** in the median run. The slowest simulated reader delivery across all runs took **50.43 ms**. These synthetic results exclude physical hardware, wireless, driver, game and display delays. [See the performance report](https://deusespr.github.io/PadRelay/performance.html) and [raw relay data](docs/benchmarks/relay.csv).

## Help and development

[Get help](docs/guide.md#troubleshooting) · [Help with a control or layout](https://github.com/DeusesPR/PadRelay/issues/new?template=controls.md) · [Check for updates](docs/guide.md#updates-and-firmware) · [Report a problem](https://github.com/DeusesPR/PadRelay/issues/new/choose) · [Fork PadRelay](https://github.com/DeusesPR/PadRelay/fork) · [Contribute](CONTRIBUTING.md)

Stuck setting up a control? [Tell us what you want it to do](https://github.com/DeusesPR/PadRelay/issues/new?template=controls.md).

To build PadRelay Legacy on Windows x64, install Git, Go 1.27.2 or newer, LLVM-MinGW UCRT x64, CMake and Ninja. With the tools on your PATH, run

```powershell
git clone --recurse-submodules https://github.com/DeusesPR/PadRelay.git
Set-Location PadRelay
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\installer\Build.ps1 -Dev
```

The [developer build](docs/development.md) runs tests and produces native previews without opening Steam or installing a driver. The [complete source ZIP](https://github.com/DeusesPR/PadRelay/releases/download/padrelay-v1.2.1/PadRelay-v1.2.1-source.zip) includes SDL and the Go dependencies.

## License

Free software under the [GNU GPL version 3 or later](LICENSE.txt). Based on [SISR](https://github.com/Alia5/SISR) and [VIIPER](https://github.com/Alia5/VIIPER) by Peter Repukat. See [credits and third-party notices](NOTICE.md). PadRelay is independent of Valve and Microsoft.
