# Controller file licensing

Keep GPL software terms separate from Valve’s CC BY-NC-SA 4.0 controller files. Preserve the model geometry and download paths.

- [x] Trace the CAD archive, site, app mesh and earlier Blender study in [the asset audit](RESEARCH.md#model-sources-and-licenses-checked-2026-12-30). Compare the PDF and mesh bytes.
- [x] Check the website, viewer and guides for distinct download labels and attribution. Inspect mobile and desktop layouts.
- [x] Verify that Blender exports carry the study credits and that the existing downloadable files and checksums are unchanged.

# PadRelay 2.3.2

1. Match the rear grip texture in the desktop and web viewers. Compare the outer grip and the four button edges at the same camera angle and exposure.
2. Keep the existing model and CAD downloads. Build Windows and Linux packages from one clean commit and check the updater against the staged release.
3. Verify the public downloads, update offer and live site after publishing.

# PadRelay 2.3.1

1. Ship the reconnect, favorites and 3D viewer changes with the existing updater filenames. Check both platforms and older clients against the staged feed.
2. Keep the optional model, drawing and display assets in the website’s separately licensed directory. Offer the original CAD separately and distinguish its extents from the listed dimensions.
3. Check both shoulder seams, the mobile viewer, ZIP contents and download paths. Verify the published release digests, updater and site.

# Restore game input after reconnecting

1. Treat “Preparing Xbox input” as an endpoint still connecting. Check recovery after a failed attach, give an actionable status if it stays unavailable and keep a healthy Xbox device connected.
2. Give players an explicit, reversible Xbox-only choice in Controls. Use plain gamepad mapping in memory, including after reconnect or Windows unlock. Leave saved controls, calibration, sign-in settings and other players intact.
3. Test Quick opening the keyboard, gamepad output after switching, reconnect, restoring the layout, delayed Xbox startup and the real Windows UI in isolation.

# Optional 3D controller

1. Convert Valve’s 2026 exterior STL locally into a smaller mesh with control IDs, shading and a separate credit and license. Keep the asset outside GPL builds.
2. Use that mesh in Controls for rotation, front and back views, live input and click-to-edit. Keep the existing pictures and accessible lists available. Fall back to pictures if the pack fails validation.
3. Check the original dimensions, picking and bad files, run the Rust suite and exercise the portable build on an isolated Windows desktop.
4. Correct how the renderer shades surfaces hidden in both photos, especially the sockets under the sticks. Compare native crops at the reported angle, around the case and with moving controls. Recheck photo alignment, picking and frame cost.
5. Checked the black 2026 unit against Valve’s drawing and close photographs. The preview adds a recessed USB-C port, shell joint, screw heads and verified model-wide print. Checked 18 views, moving controls, legacy packs and fallback on Windows. Keep the software and model in separate archives.

# Experimental couch startup

- [x] Match connected Steam Controller hardware, offer one-click Windows sleep wake setup and verify the result. Test the filter and the read-only CLI. Explain shutdown limits.
- [x] Connect the existing controller sign-in feature to a per-user choice of app or Windows shortcut. Preserve custom launch options. Test local paths, session checks and repeated events.
- [x] Check the rendered Experimental page, run the Windows suite and check Linux. Document a physical test for sleep, shutdown, PIN entry and return to the app.

Run `python -B rust/qa/windows_couch.py` for the native picker, failed startup rollback, saved custom launch options, session timing and duplicate launch checks. Run `python -B rust/qa/windows_signin.py` for controller input and handoff. The private Windows desktop tests use simulated session state, controller hardware and a local test launcher. The [hardware checklist](../rust/README.md#start-playing-from-the-couch-experimental) still needs a real PC and controller.

## Steam button and app shortcuts

1. Open the Steam button on actions instead of the Xbox grid. Show Open PadRelay first, Steam Overlay, Windows Game Bar, a local app or shortcut and Big Picture. Keep Guide and the existing button, keyboard, mouse and media choices. Show how to test outside the focused window and which game the edit affects.
2. Save overlay presets as ordinary key pairs. Reuse the Windows app picker and consent checks independently of sign-in startup. Bind each chosen app to its button and set in private preferences. Export an unassigned button and reject imported launch commands. Recheck the target and unlocked, non-elevated desktop on a new physical press in play mode.
3. Test the actual picker, undo, persistence, profile sharing, held inputs, virtual controller reports, small and large windows, and the packaged editor. Keep the build local.

### Finding your way around PadRelay

- The current screen opens on an empty list of changes and repeats instructions. Games hides editing in a menu, and similar-looking Settings rows are hard to scan.
- A new owner should be able to sit down, find a control by name or picture and see what a press will do.
- Keep the existing profiles, controller navigation, high contrast, small windows and single-click editing.
- Check a first edit, switching back to Xbox Guide, undo, making a per-game layout and finding updates in the rendered Windows app.
- Leave drivers, account settings, the live installation and the public release alone.

A setup wizard would help the first session but slow down repeat edits. A searchable table would suit experts but lose the controller picture. Keep the controller as the main workspace and put common tasks next to it, with visible edit actions in Games and recognizable categories in Settings. The full list stays one click away. This gives up some density so choices are easier to pick out.
