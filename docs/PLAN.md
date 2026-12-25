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
