# Code signing policy

**PadRelay 2.2.0 and PadRelay Legacy 1.2.2 are unsigned.** Windows may show “Unknown publisher.” Download the installer from [GitHub Releases](https://github.com/DeusesPR/PadRelay/releases) and [check its SHA-256 hash](../README.md#verify-your-download). A matching hash tells you that the file matches the published download. It does not establish who signed a file.

[DeusesPR](https://github.com/DeusesPR) is the sole maintainer, committer, reviewer and release approver. The maintainer reviews contributions and build changes, checks the release commit and approves each signing request individually. The [Legacy Windows build](https://github.com/DeusesPR/PadRelay/actions/workflows/windows.yml) runs on a GitHub-hosted machine and produces unsigned builds. It cannot publish a release.

If the project is accepted by the [SignPath Foundation](https://signpath.org/terms), the following credit will apply to releases signed through the program.

> Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/)

Only PadRelay’s own application and installer are candidates for signing. Third-party drivers and libraries retain their own publishers and licenses. No release currently carries a SignPath signature.

## Privacy policy

**PadRelay keeps controller activity, game detection, profiles and logs on your PC by default.** The app has no usage analytics or automatic crash uploads.

### PadRelay 2.0 for Windows and Linux

- **Updates.** Automatic checks start off. Turn them on in **Settings** for a daily check while the app runs, or use **Check now**. GitHub receives your IP address and the PadRelay version. You choose whether to download a package and whether to open it. Windows Setup can also offer to download and verify the separate usbip-win2 driver.
- **Controller and game detection.** The app checks local controller access, game libraries, running games and possible input conflicts. Game profiles, executable paths, calibration, sound files and backups stay on your computer. Standalone play works with Steam closed. Choosing Steam Input lets Steam handle the controller and its layout.
- **Gyro shortcuts.** Selecting keyboard or mouse inputs lets PadRelay check their current state while you play or use Test controls. Windows checks the selected controls with `GetAsyncKeyState`. Reading that API can affect other programs that rely on its “pressed since last check” bit. On local X11 desktops a worker queries key and pointer state about every 4 ms and keeps only the selected bits. Physical shortcuts are unavailable on Wayland. PadRelay does not record typed text or install keyboard hooks.
- **Local connections.** The Windows Xbox output uses a USB/IP connection on the local computer. If you opt into **Settings → Experimental → Use the controller to sign in to Windows**, the `PadRelaySignIn` local service runs only while Windows is at sign-in or locked with fixed keyboard and mouse controls over local loopback USB/IP. The service reads no personal profiles or macros. On Linux a systemd socket starts an access helper on demand for automatic double-input protection. While PadRelay is on, the helper limits new opens of the selected physical controller for your account. The restriction ends when you turn PadRelay off, disconnect the controller or quit. See [Prevent double input](../rust/README.md#prevent-double-input).
- **Sharing.** Export creates a local file. Check the layout name, mappings and any sound attachments before sharing. Only send diagnostic information or original Steam files after checking for identifying details.

### PadRelay Legacy for Windows

- **Local checks.** At startup and when you choose **Settings → Fix a problem → Check everything**, PadRelay checks for the virtual controller driver and compares running program names with a list of possible controller conflicts. It does not save or upload the process list. Profile backups and calibration stay on this PC.
- **Game matching.** Add game reads local game libraries. With game profiles configured, PadRelay checks which application is in front to choose the active controls. It does not send your game list to a server.
- **Updates.** A new installation offers automatic checks by default. When enabled, PadRelay checks GitHub daily while running, at most once every 24 hours. GitHub receives your IP address and the PadRelay version. Clear the option during setup or right-click PadRelay near the clock and turn off **Check for PadRelay updates automatically**. You can still check manually. PadRelay asks before downloading an app update.
- **Setup and drivers.** Setup can download the USB/IP driver from GitHub if it is missing or out of date. It verifies the installer before asking Windows to run it. The driver setup can also install the Microsoft Visual C++ runtime. [Offline setup](guide.md#verify-your-download) is available.
- **Steam.** Standalone works without Steam. Optional Steam Input uses a local connection to Steam and adds a PadRelay Marker shortcut. The optional Steam sign-in setting changes how Steam starts. Opening Steam Settings for a firmware update hands control to Steam.
- **Connections.** The bundled controller service runs on the local PC. If you configure an external VIIPER server, input goes to the server you choose. Optional keyboard and mouse forwarding can send those events there too.
- **Sharing.** Export writes a file to the location you choose. Review the mapping names, bindings and any included audio before sharing. Local profiles, imported Steam layouts and logs can contain paths or account information. [Review the files](guide.md#backups-and-privacy) before sending reports or posting to GitHub.

### External services

GitHub hosts the website, source code and downloads. These services have their own privacy policies, including [GitHub](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement), [Steam](https://store.steampowered.com/privacy_agreement/) and [Microsoft](https://www.microsoft.com/en-us/privacy/privacystatement).

[PadRelay guide](../rust/README.md) · [Legacy Windows guide](guide.md) · [Remove Legacy data](guide.md#uninstall) · [Licenses and credits](../NOTICE.md)
