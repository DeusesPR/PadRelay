# Contributing to PadRelay

A useful first contribution can be as small as describing where you got stuck, testing a game or correcting a step in the [player guide](rust/README.md).

## Report a problem

[Start an issue](https://github.com/DeusesPR/PadRelay/issues/new/choose). Include the PadRelay version, operating system, input mode, connection type and the shortest steps that reproduce the problem. For visual bugs, include display scaling and a native-resolution crop. For controls, say what **Test** showed and what the game did.

Review screenshots and logs before sharing. Remove account information, private file paths and device identifiers. Steam layout exports can contain personal details. Describe just the controls needed to reproduce the problem. Please leave your personal profile and audio files out of reports, tests and pull requests.

## Send a change

1. [Fork PadRelay](https://github.com/DeusesPR/PadRelay/fork), clone your fork with `--recurse-submodules` and create a branch from `main`.
2. Follow the [Windows or Linux build instructions](rust/README.md#build-from-source). Run the [tests](rust/qa/README.md). The [older Windows build](docs/development.md) covers Legacy. Most tests work without Steam, a driver or a controller.
3. Keep the change focused. Add a regression test for a fix. From `rust/`, run `cargo fmt --check` and `cargo test --locked`. For Legacy changes, use the tests for that platform. For UI changes, inspect the native previews at 100% and 200% scaling.
4. Open a pull request against `main`. Describe what improves for players, how you tested it and any hardware still needed to confirm it.

Please preserve license notices, document new dependencies and keep generated builds, logs, player profiles and private configuration out of Git. Contributions to PadRelay use the [same license](LICENSE.txt) as the project.

For changes to the input loop, [run the measurements](rust/qa/results/README.md) and describe the workload, machine and any timing tradeoffs.

## Good places to start

- Improve instructions with an example from a game you play.
- Add an anonymized test fixture for an installation the game picker missed.
- Reproduce a mapping error offline in Test, then add a failing test for that gesture.
- Check text and controller highlights on another screen size or display scaling setting.
