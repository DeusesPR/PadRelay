# PadRelay player guide

[Download for Windows x64](https://github.com/DeusesPR/PadRelay/releases/latest/download/PadRelay-Setup-x64.exe) · [Play together](#play-together) · [Test a button](#test-a-button) · [Game profiles](#game-profiles) · [Share controls](#share-a-layout) · [Steam Input](#steam-input) · [Troubleshooting](#troubleshooting)

## Start playing

Use a **2026 Steam Controller** with two sticks and two trackpads, and a PC running Windows 10 version 1903 or later or Windows 11 (x64). The original 2015 controller is outside the Standalone device list.

PadRelay makes your controller appear as an Xbox 360 controller. Standalone runs without Steam installed, signed in or running. A game may still require its own launcher.

1. Run **PadRelay-Setup-x64.exe**. Keep **Standalone** selected to play without Steam. Leave advanced settings off for your first game.
2. If needed, Setup downloads and verifies the USB/IP driver so games can see the controller. The driver setup can also install the Visual C++ runtime. Approve the Windows prompt and restart if asked.
3. Connect your controller by USB-C, a paired puck or Bluetooth. Leave **Open PadRelay** checked at Finish or open PadRelay from Start.
4. Choose **Minimize to play**. Launch a game that supports Xbox controllers. Select **Xbox 360 controller** if asked. The default controls work without any remapping.

The first time you open the editor, **Open Test** lets you try a button. Choose **Skip** to start editing. **Guide** at the top brings the steps back anytime.

**Game input paused** means you can edit or test without sending actions to your game or desktop. Minimize or close the editor to resume with your last saved controls.

PadRelay stays near the clock, sometimes under the arrow. Click its icon to reopen the Standalone editor. Right-click for **Start with Windows**, mode changes or **Quit**. Starting with Windows runs PadRelay in the background.

### Optional installer settings

Under **Startup and updates**, clear **Check GitHub for updates** if you prefer to check manually. Automatic checks are on by default. Setup preserves your choices during an upgrade.

You can leave both advanced options off. Hover over **?**, click it or use **Tab** and **Space** to read the explanation without changing your choices.

- **Steam at sign-in** enables local debugging for the Steam Input layout editor and turns off graphics acceleration for Steam web pages. This can increase CPU use. Standalone works with this option off.
- **Keep USB devices awake** may help if a puck or wired controller disconnects after sitting idle. This affects all USB devices on the current power plan and can shorten laptop battery life.

### Connect your controller

Start with the controller off. **How to connect** in the editor also shows these steps.

| Connection | What to do | Light |
| --- | --- | --- |
| USB-C | Connect the controller directly to the PC using a data cable. | Green |
| Paired puck | Connect the puck to the PC. Hold **A + R1 + Steam** to select the default puck slot. | White |
| Bluetooth | Hold **B + R1 + Steam** through two chimes. When the light flashes blue, add **Steam Ctrl** in Windows Bluetooth settings. | Blue |

For the second wireless slot, substitute L1 for R1. [Valve’s connection guide](https://help.steampowered.com/en/faqs/view/33E8-5EDF-24E6-4CFB) covers pairing a replacement puck through Steam. If you’re setting up without Steam, USB-C is the simplest first test.

### Play together

Use **one, two, three or four 2026 Steam Controllers** in Standalone. Each gets a separate Xbox controller in Windows. [Valve supports four controllers on a puck](https://help.steampowered.com/en/faqs/view/0EAC-1316-D74B-6E04). Pair the controllers you want to use or connect them by USB.

1. Connect the controllers. With multiple pads connected, a **Pad** menu appears beside the signal and battery readings.
2. Select each pad and press **A** in **Test**. Confirm the matching input, then **Minimize to play**. Editing pauses all players.
3. Start a game that supports local multiplayer. Use its join screen to assign players. Pad numbers help you identify controllers in PadRelay. Windows and the game choose the player order.

Everyone uses the same game profile. Each pad has independent sticks, buttons, action sets, toggles and vibration. Windows shares one keyboard and mouse, so use Xbox mappings for independent players. **Press to edit**, shortcut recording, **Test** and vibration previews follow the pad you select. Unplugging one pad leaves the others active.

[XInput has four shared slots](https://learn.microsoft.com/en-us/windows/win32/xinput/getting-started-with-xinput#multiple-controllers). If a player is missing, disconnect unused gamepads or close other controller emulators before launching the game. We tested the four-pad path with simulated controllers and a local virtual bus. A physical four-player game is still unverified.

### Battery and signal

When the controller reports its battery level, it appears next to the connection type. The puck can also show signal strength in dBm. A number closer to zero means a stronger signal. A missing reading does not mean the battery is empty.

To get a low-battery pop-up while playing, open **Feedback → Battery alert (all games)** and choose a threshold from 5% to 50%. Try **Preview alert**, then **Use settings → Save changes**. Alerts start off. Each controller warns once when it reaches or drops below the threshold on battery power.

### Verify your download

PadRelay 1.0.1 is unsigned. See the [Code signing policy](signing.md). Windows may identify the publisher as unknown. Use the [project release page](https://github.com/DeusesPR/PadRelay/releases/latest) and check the installer against its **SHA256SUMS.txt** file. In PowerShell, from the folder where you saved the installer, run

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath .\PadRelay-Setup-x64.exe
```

Compare all 64 characters with the installer entry. A match confirms the download matches the published file. It does not authenticate the publisher. If the values differ, do not run the file.

Setup can also use the original [USBip-0.9.8.1-x64.exe](https://github.com/vadimgrn/usbip-win2/releases/download/v.0.9.8.1/USBip-0.9.8.1-x64.exe) placed beside the PadRelay installer for an offline install. Windows still needs permission for driver installation.

## Test a button

Try mapping B to X. This gives you two ways to press X without changing the original X button.

1. In **Default profile → Base controls**, click **B** on the picture. Or choose **Press to edit** and press B. Right-click the picture or use **Ctrl+F** for a list.
2. Under **Map to**, choose **Xbox**. Set **Action** to **Xbox X**. Leave **Second action** at **None** and **Behavior** at **While pressed**.
3. Open **Test** (**Ctrl+T**). Press B on your controller or hold B on the picture without one. Check for **Xbox X** under **Mapped action**. Test previews your draft without sending actions to the game or desktop.
4. Choose **Back to editing** to adjust it. **Save changes** (**Ctrl+S**) saves all edited profiles. Choose **Minimize to play** when ready.

**Undo changes** discards all unsaved edits. The window’s minimize button keeps your draft and resumes the last saved controls. Save before signing out of Windows.

**Both** shows the front and back together. Click a control on the picture or a matching button beside it. Choose **Front** or **Back** to enlarge that side. Hover over a button to identify it.

Use **Expand** or double-click the title bar for a larger editor when there is space. Windows display scaling also changes the editor size.

### Reading the timing

Move a real stick or press a button. **Average** and **Peak** cover up to 64 events from the last three seconds. PadRelay times input queuing and mapping only. Wireless, virtual controller, game and display delays are excluded. Simulated presses have no timing. The [performance report](https://deusespr.github.io/PadRelay/performance.html) shows a separate lab test that starts with decoded events. Its numbers will differ from the live meter.

## Game profiles

1. Start with a profile you like. Choose **Add game** to search local Steam, Epic Games, GOG and Xbox installations.
2. Pick a title and choose **Add game**, or double-click a single game. PadRelay finds its game files automatically. **Open profile** edits an existing profile. If the game has new files, choose **Link files** to use that profile for them.
3. Customize the controls, **Save changes** and minimize PadRelay. The game uses its own copy of your controls when its window is in front. Other windows use **Default profile**.

If you own a game in multiple stores, **All stores** groups the copies. Choose **Add copies** to give them one profile or **Link copies** to use a profile you already have. Confirm the choice with the button at the bottom of the window. To keep them separate, select one store at a time before adding the game. PadRelay keeps existing separate profiles intact.

If you change windows while holding a control, release it before trying its new action. Center the sticks, release the triggers and lift your fingers off the trackpads. This helps prevent accidental key presses or clicks in the window you just opened.

**Add manually** lets you select a specific game file. Pick the `.exe` that stays open while you play. PadRelay matches full file paths, so an unrelated program with the same name won't activate your game profile. If you move a game, add it from the new location using your existing profile as the starting point.

## Save or reuse a layout

| What you want | Where to go |
| --- | --- |
| Play with your changes | **Save changes** in the editor, then **Minimize to play** |
| Keep a named copy for later | **Layouts → Save a layout**, enter a name and choose **Save layout** |
| Copy controls into another profile | Select the destination, open **Layouts → My layouts** or **Other profiles** and choose **Use layout** |
| Try a Steam layout | **Layouts → Steam layouts** for local copies, or **Import** for a VDF file |
| Send your controls to someone | **Layouts → Export** for one portable JSON file |

**Use layout** replaces the current draft. The game association stays in place. Check the preview for skipped Steam actions, then use **Test** and **Save changes**. Steam layers, timing and gyro behavior can differ.

**Import** opens local PadRelay `.json` files up to 8 MiB and Steam `.vdf` files up to 4 MiB. If you received a link or a file in a shared folder, save a copy in **Downloads** first. Select the file itself, avoiding shortcuts and online-only copies.

## Share a layout

**On your PC**

1. Choose a profile and open **Layouts**. You can export the current draft or select a saved copy.
2. Choose **Export**, name the file and pick where to save it. This also works without a controller.
3. If prompted, choose **Yes** to include your custom sounds. **No** substitutes a built-in chime in the exported file. Your own sounds stay unchanged. The file limit is 8 MiB.
4. Send your friend the single `.json` file.

**On your friend’s PC**

1. Select **Default profile** or add the game on this PC.
2. Choose **Layouts → Import**, select the JSON and review the mappings. Use files from people you trust. Layouts can send keys and mouse clicks.
3. Choose **Use layout**. If audio is included, this saves the sounds locally.
4. Try the controls in **Test**. **Save changes** applies them, and **Undo changes** discards all unsaved edits.

**Privacy.** Export leaves out your installation paths, game title, original Steam file and import notes. Your chosen filename, action set names, mappings and any sounds you include travel with the file. Check them before sending. A local copy in **My layouts** can contain the full Steam file, including account information. Use **Export** for sharing.

## Tune your controls

| Goal | Try this |
| --- | --- |
| Jump with a rear paddle | If A jumps, choose **Back → R5 → Xbox → Xbox A**. For a keyboard game, try **Keyboard → Space**. |
| Use a trackpad as a mouse | Choose **Move → Mouse movement**. **Touch** and **Click** have separate actions. |
| Map stick or pad directions | Choose **Move → Direction buttons**, then assign each direction. **Directions on click** requires a pad press. |
| Reduce stick drift | Increase **Deadzone** slightly. Test small movements after each change. |
| Aim with motion | Choose **Gyro → Xbox right stick**. Set **Activate with** to **Right stick touch**. |
| Use two trigger actions | Open L2 or R2 on **Back**. Set **Soft pull** below **Full pull**. Turn **Analog output** off for button-only pulls. |

For keyboard mappings, use **Press a key**. A second action sends two outputs together. **Double press** sends two pulses from one press. Adjust how long to wait for a tap or a long press.

To repeat any assigned button, choose **Behavior → Rapid**. Adjust **Presses per second** from 1 to 25. Hold to repeat and release to stop. **Rapid (toggle)** starts on one press and stops on the next. Check the result in **Test**.

## Switch controls during play

Choose **New set** and give it a name. Click a control on either picture or press the button on the selected controller. You can also use **First button**. For a pair, hold both buttons together in order, or choose **Second (optional)** and click the second control. Choose **None** in the second list to go back to one button.

Choose **Back to map**. Each set inherits **Base controls**. Edit only what changes. **Use base** restores an inherited mapping.

For example, name a set **Driving** and choose **L4**, **350 ms** and **Toggle on / off**. Hold L4 to switch, then repeat to return. A shorter tap keeps the original mapping. **Only while held** makes the switch temporary. In **Test**, use the shortcut and watch **Active set**.

To try a set without a controller, choose it under **On-screen set** in Test and click a button on the picture. **Automatic** lets you try the shortcut yourself. Physical controller input always uses the real shortcut.

### Sounds and vibration

In **Feedback**, adjust **Game vibration** separately from action set cues. Pick a set, then choose a pop-up corner, vibration strength, pulse length and sounds for switching on and returning to Base. Turn off any cues you do not need. Preview with **Try switching on** and **Try switching off**. Choose **Use settings**, then **Save changes**.

Sounds play through Windows. Choose **Built-in chime** or a local mono or stereo WAV up to **3 seconds** and **3 MB** (PCM or 32-bit float, 8–96 kHz). PadRelay stores a local copy. To carry these sounds to another PC, include them when you [export the layout](#share-a-layout).

## Steam Input

Prefer editing in Steam? Finish playing, sign in to Steam and turn off **Standalone mode** in the tray. Keep Steam running. Switching modes restarts PadRelay and briefly disconnects the virtual controller.

PadRelay adds a **PadRelay Marker** shortcut to Steam. If the tray offers **Restart Steam to set up Steam Input**, save your game first. If you confirm, PadRelay closes Steam and starts it with local browser debugging enabled so it can create the shortcut. PadRelay remembers this permission for later launches of Steam. Choose **Edit layout in Steam** from the tray. Turn **Standalone mode** back on for PadRelay profiles and Test.

If a game sees extra controllers, check whether Steam is also mapping the virtual Xbox controller. In Steam Input mode, when Windows supplies only a generic Xbox slot with no physical identity, PadRelay skips a new slot that matches an output it is already creating or using. Connect any other physical Xbox controllers first or use Standalone for the Steam Controllers.

## Updates and firmware

Select **Updates** at the bottom of the editor.

- **PadRelay** — Choose **Check for updates** to look for a new version on GitHub. You decide whether to install it. Checking for PadRelay updates never opens Steam.
- **Controller and puck** — Connect the device, choose **Open Steam Settings**, then **Controller**. Steam shows available firmware updates. Follow [Valve’s instructions](https://help.steampowered.com/en/faqs/view/33E8-5EDF-24E6-4CFB) and leave the device connected until it finishes.

Both actions are also available by right-clicking the tray icon. **Check for PadRelay updates automatically** checks at startup at most once a day. The [latest installer](https://github.com/DeusesPR/PadRelay/releases/latest) is also available directly from GitHub.

## Troubleshooting

| Problem | What to try |
| --- | --- |
| Test works but the game ignores input | Save, minimize and bring the game to the front. Check its controller selection and profile path. |
| Xbox output offline | PadRelay can see the physical controller. It retries the virtual connection automatically. If you just installed the driver, restart Windows. If the message persists, run Setup again. |
| Standalone cannot see the controller | Exit Steam fully and reconnect. Try a USB cable. For the puck, a reading closer to zero indicates a stronger signal. |
| Steam does not list a device for firmware updates | Save edits, quit PadRelay and reconnect the device. In Steam Settings, choose **Controller** again. |
| USB devices fall asleep | Setup’s optional USB setting keeps devices awake on the active power plan. This may reduce battery life. |
| Setup cannot replace PadRelay.exe | Choose **Close PadRelay** and answer the save prompt. If necessary, right-click the icon by the clock, choose **Quit** and retry. |

Choose **Open log folder** in the tray for `%APPDATA%\PadRelay\data`. Check `PadRelay.log` and `crash.log`. In PowerShell, run `.\PadRelay.exe --diagnose` from the install folder to create `diagnose.txt`. Review files for personal details before sharing excerpts.

## Backups and privacy

Exit PadRelay before backing up `standalone-profiles.json` and the `layouts` and `sounds` folders in that data directory. Settings live in `padrelay.json`. Use [Export and Import](#share-a-layout) to transfer controls to a different PC.

**Add game** reads local library information. It does not upload your installed game list. Setup can contact GitHub for the driver and PadRelay contacts GitHub to check for app updates. You can disable **Check for PadRelay updates automatically** in the tray. See the [privacy policy](signing.md#privacy-policy).

## Uninstall

Choose **Quit**, then **Windows Settings → Apps → Installed apps → PadRelay → Uninstall**. Setup can also remove the USB/IP driver it installed. Profiles, saved layouts and custom sounds remain in the data folder. Back them up before removing leftover files. If you used Steam Input, you can remove **PadRelay Marker** from your Steam library.
