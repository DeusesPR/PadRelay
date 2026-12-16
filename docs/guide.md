# PadRelay Legacy player guide

This guide covers the original Windows app. For the Rust preview, see the [PadRelay guide](https://github.com/DeusesPR/PadRelay/tree/rust-next/rust).

[Download for Windows x64](https://github.com/DeusesPR/PadRelay/releases/download/padrelay-v1.2.1/PadRelay-Setup-x64.exe) · [Play together](#play-together) · [Test a button](#test-a-button) · [Game profiles](#game-profiles) · [Share controls](#share-a-layout) · [Steam Input](#steam-input) · [Troubleshooting](#troubleshooting)

## Start playing

Use a **2026 Steam Controller** with two sticks and two trackpads, and a PC running Windows 10 version 1903 or later or Windows 11 (x64). The original 2015 controller is outside the Standalone device list.

PadRelay makes your controller appear as an Xbox 360 controller. Standalone runs without Steam installed, signed in or running. A game may still require its own launcher.

1. Run **PadRelay-Setup-x64.exe**. Keep **Standalone** selected to play without Steam. Leave advanced settings off for your first game.
2. If needed, Setup downloads and verifies the USB/IP driver so games can see the controller. The driver setup can also install the Visual C++ runtime. Approve the Windows prompt and restart if asked.
3. Connect your controller by USB-C, a paired puck or Bluetooth. Leave **Open PadRelay** checked at Finish or open PadRelay from Start.
4. Choose **Minimize to play**. Launch a game that supports Xbox controllers. Select **Xbox 360 controller** if asked. The default controls work without any remapping.

At the welcome screen, choose **Customize controls** to start editing or **Open Test** to try the default controls. Choose **Tools ? Getting started** to see these steps again.

**Paused while editing** means you can edit or test without sending actions to your game or desktop. Minimize or close the editor to resume with your last saved controls.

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

Players follow the same game by default. Choose **Player profiles** from the tray to override any slot. Each pad has independent sticks, buttons, action sets, toggles and vibration. Windows shares one keyboard and mouse, so use Xbox mappings for independent players. **Press to edit**, shortcut recording, **Test** and vibration previews follow the pad you select. Unplugging one pad leaves the others active.

[XInput has four shared slots](https://learn.microsoft.com/en-us/windows/win32/xinput/getting-started-with-xinput#multiple-controllers). If a player is missing, disconnect unused gamepads or close other controller emulators before launching the game. We tested the four-pad path with simulated controllers and a local virtual bus. A physical four-player game is still unverified.

### Battery and signal

When the controller reports its battery level, it appears next to the connection type. The puck can also show signal strength in dBm. A number closer to zero means a stronger signal. A missing reading does not mean the battery is empty.

To get a low-battery pop-up while playing, open **Vibration & alerts → Battery alert (all games)** and choose a threshold from 5% to 50%. Try **Preview alert**, choose **Use settings** and save in the editor. Alerts start off. Each controller warns once when it reaches or drops below the threshold on battery power.

### Verify your download

PadRelay Legacy 1.2.1 is unsigned. See the [Code signing policy](signing.md). Windows may identify the publisher as unknown. Use the [project release page](https://github.com/DeusesPR/PadRelay/releases/tag/padrelay-v1.2.1) and check the installer against its **SHA256SUMS.txt** file. In PowerShell, from the folder where you saved the installer, run

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath .\PadRelay-Setup-x64.exe
```

Compare all 64 characters with the installer entry. A match confirms the download matches the published file. It does not authenticate the publisher. If the values differ, do not run the file.

Setup can also use the original [USBip-0.9.8.1-x64.exe](https://github.com/vadimgrn/usbip-win2/releases/download/v.0.9.8.1/USBip-0.9.8.1-x64.exe) placed beside the PadRelay installer for an offline install. Windows still needs permission for driver installation.

## Test a button

Try assigning a rear paddle to jump in a game that uses A.

1. In **Default profile → Base controls**, click **R5** on the back of the controller. You can also choose **Press to edit** and press the paddle, or press **Ctrl+F** for a list.
2. Choose **Xbox → A**. Leave **Normal** selected. The original A button still works.
3. Open **Test** (**Ctrl+T**). Press R5 on your controller or hold R5 on the picture. Look for **Xbox A** under **Mapped action**. Test uses your draft. It keeps button, keyboard and mouse actions inside the preview.
4. Choose **Back to editing** to make changes. When the controller is ready, **Save & play** saves your edits and minimizes the editor so you can play.

**Save** (**Ctrl+S**) applies changes across all edited profiles and keeps the editor open. It reads **Save changes** when the controller is offline. **Undo all** or **Undo changes** discards all edits since the last save, including other games. If you minimize with unsaved edits, **No** keeps the draft open and plays with the last saved controls.

**Both** shows the front and back together. Click a control or its label. A dot marks a changed mapping. A diamond marks a button used in a set shortcut. Hover over a control for its action or choose **Front** or **Back** for a closer look.

Use **Expand** or double-click the title bar for a larger editor. Windows display scaling also changes the editor size.

### Reading the timing

Move a real stick or press a button. **Average** and **Peak** cover up to 64 events from the last three seconds. PadRelay times input queuing and mapping only. Wireless, virtual controller, game and display delays are excluded. Simulated presses have no timing. The [performance report](https://deusespr.github.io/PadRelay/performance.html) shows a separate lab test that starts with decoded events. Its numbers will differ from the live meter.

## Tools for each player

Open **Tools → Player profiles** in the editor or **Player profiles** in the tray. Choose a saved profile for each player or leave **Automatic** on to follow the game in front. **All Automatic** clears every override. These choices last for this session. Only the selected player can dismiss the editor with a controller button.

**Tools → Calibration & diagnostics** shows sticks, trigger travel, gyro and input timing. Select the player first. Leave the sticks centered and set the controller on a steady surface for drift and gyro measurements. For trigger calibration, release both triggers and then squeeze them fully. Review the results before applying and saving. Calibration follows the player slot across games. Check it again if controllers change order. Layout exports leave calibration on this PC.

**Tools → Check setup** checks the virtual controller driver, possible conflicts and recent keyboard or mouse output failures. It never closes other programs. Timing gaps reflect events seen by PadRelay. A controller at rest can send fewer events.

## Editing safely

Use **Tools → Undo** or **Ctrl+Z** to step back one change. **Ctrl+Y** redoes it. While typing, the text box handles its own shortcuts. Save to use your changes in a game.

**Tools → Restore a backup** lets you review up to three recent local saves. Restoring brings a copy into the editor. Save after checking it in **Test**. If the profiles file cannot be read, PadRelay can offer recovery when you open the editor.

Reopening the minimized editor from your controller follows the active game. If another profile has unsaved edits, PadRelay keeps your draft open.

## Game profiles

1. Choose **Add game** and search your local Steam, Epic Games, GOG or Xbox libraries.
2. Select a game. Under **Start with**, choose the profile to copy. The editor suggests your current profile. Choose **Add game** to create an independent copy. **Open profile** opens a game you already set up. **Link files** adds another game file to that profile.
3. Remap the controls and choose **Save & play**. Your game uses this profile while its window is in front. Other windows use **Default profile** unless they have their own profile.

If you own a game in multiple stores, **All stores** groups the copies. Choose **Add copies** to give them one profile or **Link copies** to use a profile you already have. Confirm the choice with the button at the bottom of the window. To keep them separate, select one store at a time before adding the game. PadRelay keeps existing separate profiles intact.

If you change windows while holding a control, release it before trying its new action. Center the sticks, release the triggers and lift your fingers off the trackpads. This helps prevent accidental key presses or clicks in the window you just opened.

**Add manually** lets you select a specific game file. Pick the `.exe` that stays open while you play. PadRelay matches full file paths, so an unrelated program with the same name won't activate your game profile. If you move a game, add it from the new location using your existing profile as the starting point.

## Save or reuse a layout

| What you want | Where to go |
| --- | --- |
| Play with your changes | Choose **Save & play** in the editor when connected |
| Keep a named copy | Open **Layouts & sharing → Save a copy**, enter a name and choose **Save copy** |
| Reuse controls in another profile | Pick the destination, open **Layouts & sharing → My layouts** or **Other profiles**, then choose **Use in editor** |
| Try a Steam layout | Choose **Steam layouts** for local copies or **Import** for a VDF file |
| Share a file | Choose **Export layout** in the current draft or **Export selection** above a saved layout |

**Use in editor** replaces the draft for the selected game. The game association stays in place. Check the preview for skipped Steam actions, then use **Test** before saving. Steam layers, timing and gyro behavior can differ.

**Import** opens local PadRelay `.json` files up to 8 MiB and Steam `.vdf` files up to 4 MiB. If you received a link or a file in a shared folder, save a copy in **Downloads** first. Select the file itself, avoiding shortcuts and online-only copies.

## Share a layout

**Moving between Windows and Linux?** Export a JSON layout from **Layouts & sharing**, send the file and import it on the other computer. Review any conversion warnings, try the controls in **Test**, then save. Choose the game locally on each PC. [Linux setup and screenshots](../linux/README.md)

Choose **Layouts & sharing → Community** to [browse shared controls](https://github.com/DeusesPR/PadRelay/issues?q=is%3Aissue%20label%3Alayout). To [post your own](https://github.com/DeusesPR/PadRelay/issues/new?template=layout.md), review your export before sharing it publicly. Only import files from sources you trust. Inspect keyboard and mouse actions and try them in **Test** before saving.

**On your PC**

1. Choose a profile and open **Layouts & sharing**. You can export the current draft or select a saved copy.
2. Choose **Export layout** or **Export selection** above the preview, name the file and pick where to save it. This also works without a controller.
3. If prompted, choose **Yes** to include your custom sounds. **No** substitutes a built-in chime in the exported file. Your own sounds stay unchanged. The file limit is 8 MiB.
4. Send your friend the single `.json` file.

**On your friend’s PC**

1. Select **Default profile** or add the game on this PC.
2. Choose **Layouts & sharing → Import**, select the JSON and review the mappings. Use files from people you trust. Layouts can send keys and mouse clicks.
3. Choose **Use in editor**. If audio is included, this saves the sounds locally.
4. Try the controls in **Test**. Save in the editor to apply them. Undo discards all unsaved edits.

**Privacy.** Export leaves out your installation paths, game title, original Steam file and import notes. Your chosen filename, action set names, mappings and any sounds you include travel with the file. Check them before sending. A local copy in **My layouts** can contain the full Steam file, including account information. Use **Export** for sharing.

## Tune your controls

| Goal | Try this |
| --- | --- |
| Jump with a rear paddle | If A jumps, choose **Back → R5 → Xbox → A**. For a keyboard game, try **Keyboard → Press a key** and press Space. |
| Use a trackpad as a mouse | Choose **Move → Mouse movement**. **Touch** and **Click** have separate actions. |
| Map stick or pad directions | Choose **Move → Direction buttons**, then assign each direction. **Directions on click** requires a pad press. |
| Reduce stick drift | Increase **Deadzone** slightly. Test small movements after each change. |
| Aim with motion | Choose **Gyro → Xbox right stick**. Set **Activate with** to **Right stick touch**. |
| Use two trigger actions | Select **L2** or **R2**, then **Soft pull** and **Full pull**. Choose **More** to set the two thresholds. |

**Analog** sends the amount you squeeze. Check the **Analog** button on the pull page to see whether that continuous signal is also on. Mapping an unrelated button to a fresh trigger turns the default analog output off. You can turn it back on.

**More** includes **Also press** to send a second action at the same time and **Press behavior** for timed actions. **Double press** sends two pulses from one press. **Clear** removes the selected action.

Choose **Rapid** and adjust **Presses per second** from 1 to 25. Hold to repeat and release to stop. **More → Press behavior → Rapid (toggle)** starts on one press and stops on the next. In **Test**, the action name stays visible as the press count goes up. Release the button to see the final count briefly. A matching Rapid trigger action takes over from the analog signal while it repeats.

## Open the editor with a controller button

1. In Standalone mode, choose the game profile and **Base controls**.
2. Click **Steam** on the front view, or pick another button. Choose **PadRelay → Open PadRelay editor**. This replaces that button’s usual output.
3. Choose **Save & play**. Press the button to open the active game’s controls. If the editor is minimized, it restores your existing draft. Game input pauses while you edit. Press the same physical button again to minimize PadRelay and return to play. If you have unsaved changes, choose whether to save them, keep your draft or cancel. Test and button assignment keep the editor open.

**Already using that button to switch sets?** If the switch is immediate, choose **Edit switch shortcut → After holding for 250 ms → Edit buttons** first. Return to **Base controls** and assign the editor action. Tap and release before the delay to open PadRelay, or keep holding to switch sets.

**Test** shows the action name without opening a window. You can also verify the hold shortcut there before saving.

## Switch controls during play

An action set is a group of changes to **Base controls**. For example, you might want a second set while flying a vehicle. You only have to edit the controls that change.

1. Click the button you want to hold, such as **L4**. Choose **Switch sets**.
2. Choose **Create a new set** and enter a name such as **Flight**. Or select an existing set to change its shortcut. Check the old shortcut shown before replacing it.
3. Choose **While held** and **Immediately**. This uses the button for switching. To keep its normal short tap, choose **After holding for 250 ms** instead. For a switch that stays on until you press again, choose **Toggle**.
4. Choose **Edit buttons**. Confirm the name under **Editing set**, then click each control you want to change. **Use base** restores an inherited mapping.
5. Open **Test**. Hold the shortcut and watch **Active set**. Try a changed button, release the shortcut and try it again. Toggle shortcuts need a second press to return. Test plays the pop-up, sound and vibration you chose for that set.
6. Choose **Save & play** when ready.

**For a two-button shortcut**, choose **New set**. Hold the pair together on the selected controller, or click the first button on either picture, choose **Second (optional)** and click the second button. Choose **Edit buttons** when done. **Shortcut** next to the set name lets you change the pair or set an exact delay later.

**To test with a mouse**, pick the set under **Set to test** and click a control to preview its mapping. Choose **Hold shortcut** to simulate the actual switch, including a delay or both buttons of a pair. Click other controls while it’s held. Choose **Release shortcut** to let go. The **Active set** row shows which controls apply now. **Automatic** lets you use the pictured buttons directly. A real controller always follows its own shortcuts.

### Sounds and vibration

In **Vibration & alerts**, adjust **Game vibration** separately from action set cues. Pick a set, then choose a pop-up corner, a haptic preset, vibration strength, motor balance, pulse length and sounds for switching on and returning to Base. Turn off any cues you do not need. Preview with **Try switching on** and **Try switching off**. Choose **Use settings**, then save in the editor.

Sounds play through Windows. Choose **Built-in chime** or a local mono or stereo WAV up to **3 seconds** and **3 MB** (PCM or 32-bit float, 8–96 kHz). PadRelay stores a local copy. To carry these sounds to another PC, include them when you [export the layout](#share-a-layout).

## Steam Input

**Return to PadRelay** by opening PadRelay from Start and choosing **Yes** to switch to Standalone and open your saved profiles. You can also click the PadRelay icon near the Windows clock and choose **Switch to Standalone mode**. This works while Steam is closed, starting, waiting for login or unavailable. Opening PadRelay with Steam Input saved leaves a closed Steam client alone.

Prefer editing in Steam? Finish playing, sign in to Steam and turn off **Standalone mode** in the tray. Keep Steam running. Switching modes restarts PadRelay and briefly disconnects the virtual controller.

PadRelay adds a **PadRelay Marker** shortcut to Steam. If the tray offers **Restart Steam to set up Steam Input**, save your game first. If you confirm, PadRelay closes Steam and starts it with local browser debugging enabled so it can create the shortcut. PadRelay remembers this permission for later launches of Steam. Choose **Edit layout in Steam** from the tray. Choose **Switch to Standalone mode** for PadRelay profiles and Test.

If a game sees extra controllers, check whether Steam is also mapping the virtual Xbox controller. In Steam Input mode, when Windows supplies only a generic Xbox slot with no physical identity, PadRelay skips a new slot that matches an output it is already creating or using. Connect any other physical Xbox controllers first or use Standalone for the Steam Controllers.

## Updates and firmware

Select **Updates** at the bottom of the editor. If a new version is available, the button changes to **Update** and stays highlighted even if you miss the Windows notification. Choose **Review update** to see the installation prompt.

- **PadRelay** — Choose **Check for updates** to look for a new version on GitHub. You decide whether to install it. Checking for PadRelay updates never opens Steam.
- **Controller and puck** — Connect the device, choose **Open Steam Settings**, then **Controller**. Steam shows available firmware updates. Follow [Valve’s instructions](https://help.steampowered.com/en/faqs/view/33E8-5EDF-24E6-4CFB) and leave the device connected until it finishes.

Both actions are also available by right-clicking the tray icon. **Check for PadRelay updates automatically** checks GitHub 30 seconds after startup if due, then once every 24 hours while PadRelay stays open. Restarting keeps the last automatic check time. A failed attempt also counts. Open **Updates** to see the last automatic attempt and when the next one is due. You can always check manually. The [PadRelay Legacy installer](https://github.com/DeusesPR/PadRelay/releases/tag/padrelay-v1.2.1) is also available directly from GitHub.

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
