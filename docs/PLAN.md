# Experimental couch startup

- [x] Match connected Steam Controller hardware, offer one-click Windows sleep wake setup and verify the result. Test the filter and the read-only CLI. Explain shutdown limits.
- [x] Connect the existing controller sign-in feature to a per-user choice of app or Windows shortcut. Preserve custom launch options. Test local paths, session checks and repeated events.
- [x] Check the rendered Experimental page, run the Windows suite and check Linux. Document a physical test for sleep, shutdown, PIN entry and return to the app.

Run `python -B rust/qa/windows_couch.py` for the native picker, failed startup rollback, saved custom launch options, session timing and duplicate launch checks. Run `python -B rust/qa/windows_signin.py` for controller input and handoff. The private Windows desktop tests use simulated session state, controller hardware and a local test launcher. The [hardware checklist](../rust/README.md#start-playing-from-the-couch-experimental) still needs a real PC and controller.
