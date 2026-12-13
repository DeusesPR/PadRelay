# PadRelay

**Use your 2026 Steam Controller in Windows games without installing or running Steam.**

[**Download for Windows x64**](https://github.com/DeusesPR/PadRelay/releases/latest/download/PadRelay-Setup-x64.exe) · [Watch the 30-second demo](https://deusespr.github.io/PadRelay/#trailer) · [Explore the editor](https://deusespr.github.io/PadRelay/editor.html) · [Player guide](docs/guide.md)

PadRelay makes your controller appear as an Xbox 360 controller. Play games with Xbox controller support without adding them to Steam. Your games can still require their own launchers.

- **Plug in and play.** Connect over USB-C, a paired puck or Bluetooth. Standalone is the default. [Steam Input](docs/guide.md#steam-input) is optional.
- **Remap buttons and set actions.** Click a control on the front or back, or press it on the controller. [Test your changes](docs/guide.md#test-a-button) before saving, even with the controller disconnected.
- **Play together.** Use [one to four controllers](docs/guide.md#play-together) in Standalone. Each player gets a separate Xbox controller in games that support local multiplayer.
- **Keep controls for each game.** Find installed Steam, Epic, GOG and Xbox games. PadRelay [switches profiles](docs/guide.md#game-profiles) when you bring a game to the front.
- **Use the whole controller.** Aim with gyro, turn a trackpad into a mouse or put jump on a rear paddle. Switch between [action sets](docs/guide.md#switch-controls-during-play) with vibration, a pop-up or a custom sound.
- **Share one file.** Choose **Layouts → Export** to send your setup and optional sounds to a friend. They can [import and test it](docs/guide.md#share-a-layout) on their own PC.

[![PadRelay’s native Windows editor showing B mapped to Xbox X](docs/media/PadRelay-4K.png)](https://deusespr.github.io/PadRelay/editor.html)

## Start playing

1. [Download PadRelay](https://github.com/DeusesPR/PadRelay/releases/latest/download/PadRelay-Setup-x64.exe) on Windows 10 version 1903 or later or Windows 11 x64. Keep **Standalone** selected. Setup checks the USB/IP driver and installs it if needed. Windows may ask for administrator permission or a restart.
2. [Connect your controller](docs/guide.md#connect-your-controller) and open PadRelay. Use the default layout or edit the controls, try **Test** and choose **Save changes**.
3. Choose **Minimize to play** and start your game. Click the PadRelay icon near the clock to return. Game input pauses while the editor is open.

**The 1.0.1 installer is unsigned.** Windows may show a warning. Get the installer from [GitHub Releases](https://github.com/DeusesPR/PadRelay/releases/latest) and [check your download](docs/guide.md#verify-your-download). [Code signing policy](docs/signing.md) · [Privacy policy](docs/signing.md#privacy-policy)

## Performance

In five Windows tests of version 1.0.0, the PadRelay test process used a median **1.87% of one logical CPU** with one simulated controller and **1.95% with four** on a Ryzen 9 9900X. Each controller supplied 1,000 input events per second. All 125,000 button changes reached the simulated reader.

With one controller, the relay mapped 99% of decoded events within **15.5 µs** in the median run. The test excludes wireless, driver, game and display delays. [See the delivery times, slowest samples, 4K editor memory and raw data](https://deusespr.github.io/PadRelay/performance.html).

## Help and development

[Get help](docs/guide.md#troubleshooting) · [Check for updates](docs/guide.md#updates-and-firmware) · [Report a problem](https://github.com/DeusesPR/PadRelay/issues/new/choose) · [Fork PadRelay](https://github.com/DeusesPR/PadRelay/fork) · [Contribute](CONTRIBUTING.md)

To build on Windows x64, install Git, Go 1.27.2 or newer, LLVM-MinGW UCRT x64, CMake and Ninja. With the tools on your PATH, run

```powershell
git clone --recurse-submodules https://github.com/DeusesPR/PadRelay.git
Set-Location PadRelay
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\installer\Build.ps1 -Dev
```

The [developer build](docs/development.md) runs tests and produces native previews without opening Steam or installing a driver. The [complete source ZIP](https://github.com/DeusesPR/PadRelay/releases/download/padrelay-v1.0.1/PadRelay-v1.0.1-source.zip) includes SDL and the Go dependencies.

## License

Free software under the [GNU GPL version 3 or later](LICENSE.txt). Based on [SISR](https://github.com/Alia5/SISR) and [VIIPER](https://github.com/Alia5/VIIPER) by Peter Repukat. See [credits and third-party notices](NOTICE.md). PadRelay is independent of Valve and Microsoft.
