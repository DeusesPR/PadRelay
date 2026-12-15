//! Process test of the real `padrelay --relay` binary against a fake SDL3.
//!
//! The library's script, cursor file, and rumble log are documented in
//! `tests/fixtures/fake_sdl.rs`. This test never sends `Play`. It only uses
//! monitor, pause, and simulated feedback. It points the settings environment at the
//! temp directory so a mistake cannot open the user's store.

#[cfg(feature = "editor")]
mod driver {
    use padrelay::relay::Notice;
    use std::fs::{self, OpenOptions};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, ExitStatus, Stdio};
    use std::sync::{Arc, Mutex};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    const ID_A: u32 = 11;
    const ID_B: u32 = 12;
    const ID_C: u32 = 13;
    const ID_D: u32 = 14;
    const ID_E: u32 = 22;
    const NOW_TWO: u64 = 1_000_000_000;
    const NOW_THREE: u64 = 1_200_000_000;
    const NOW_FOUR: u64 = 1_400_000_000;
    const TAP_DOWN_NS: u64 = 1_500_000_000;
    const TAP_UP_NS: u64 = 1_750_000_000;
    const NOW_TAP: u64 = 1_800_000_000;
    const NOW_DROP: u64 = 2_100_000_000;
    const NOW_BACK: u64 = 2_300_000_000;
    const INTERVAL_NS: u64 = TAP_UP_NS - TAP_DOWN_NS;
    const PHASE: Duration = Duration::from_secs(8);
    const SENTINEL: &str = "padrelay-fake-sdl-private-path";

    struct Relay {
        child: Option<Child>,
        stdin: Option<std::process::ChildStdin>,
        lines: Arc<Mutex<Vec<String>>>,
        stderr: Arc<Mutex<String>>,
        threads: Vec<JoinHandle<()>>,
    }

    impl Relay {
        fn send(&mut self, line: &str) -> Result<(), String> {
            let stdin = self.stdin.as_mut().ok_or("relay stdin is closed")?;
            stdin
                .write_all(line.as_bytes())
                .and_then(|_| stdin.write_all(b"\n"))
                .and_then(|_| stdin.flush())
                .map_err(|_| "relay stdin closed while writing a command".to_string())
        }

        fn close_and_wait(&mut self, limit: Duration) -> Result<ExitStatus, String> {
            drop(self.stdin.take());
            let child = self.child.as_mut().ok_or("relay already dropped")?;
            let deadline = Instant::now() + limit;
            loop {
                match child.try_wait() {
                    Ok(Some(status)) => return Ok(status),
                    Ok(None) if Instant::now() >= deadline => {
                        let _ = child.kill();
                        return Err("relay did not exit before the deadline".into());
                    }
                    Ok(None) => thread::sleep(Duration::from_millis(10)),
                    Err(err) => return Err(err.to_string()),
                }
            }
        }

        fn dump(&self) -> String {
            let lines = self
                .lines
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .join("\n");
            let err = self
                .stderr
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .clone();
            format!("stdout:\n{lines}\nstderr:\n{err}")
        }
    }

    impl Drop for Relay {
        fn drop(&mut self) {
            drop(self.stdin.take());
            if let Some(child) = self.child.as_mut()
                && matches!(child.try_wait(), Ok(None))
            {
                let _ = child.kill();
                let deadline = Instant::now() + Duration::from_secs(2);
                while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(10));
                }
            }
            for thread in self.threads.drain(..) {
                let _ = thread.join();
            }
        }
    }

    fn run_bounded(
        cmd: &mut Command,
        limit: Duration,
    ) -> Result<(ExitStatus, String, String), String> {
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| err.to_string())?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let mut out_handle = Some(thread::spawn(move || read_to_string(stdout)));
        let mut err_handle = Some(thread::spawn(move || read_to_string(stderr)));
        let join = |handle: &mut Option<JoinHandle<String>>| {
            handle
                .take()
                .map(|job| job.join().unwrap_or_default())
                .unwrap_or_default()
        };
        let deadline = Instant::now() + limit;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let stdout = join(&mut out_handle);
                    let stderr = join(&mut err_handle);
                    return Err(format!("command exceeded {limit:?}\n{stdout}\n{stderr}"));
                }
                Ok(None) => thread::sleep(Duration::from_millis(10)),
                Err(err) => return Err(err.to_string()),
            }
        };
        Ok((status, join(&mut out_handle), join(&mut err_handle)))
    }

    fn read_to_string(pipe: Option<impl Read>) -> String {
        let Some(pipe) = pipe else {
            return String::new();
        };
        let mut text = String::new();
        let _ = pipe.take(64 * 1024).read_to_string(&mut text);
        text
    }

    fn compile_fixture(temp: &Path) -> Result<(), String> {
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake_sdl.rs");
        let out = temp.join(if cfg!(windows) {
            "SDL3.dll"
        } else {
            "libSDL3.so.0"
        });
        let mut cmd = Command::new("rustc");
        cmd.current_dir(temp)
            .arg("--edition=2024")
            .arg("--crate-type=cdylib")
            .arg("--crate-name=sdl3")
            .arg("-Dwarnings")
            .arg("-Cpanic=abort")
            .arg("-Cdebuginfo=0")
            .arg(&src)
            .arg("-o")
            .arg(&out);
        // Rebuilds of the same fake DLL should have the same bytes. Otherwise
        // the PE timestamp changes each run and every load is a cold start.
        #[cfg(all(windows, target_env = "msvc"))]
        cmd.arg("-Clink-arg=/Brepro");
        let (status, _stdout, stderr) = run_bounded(&mut cmd, Duration::from_secs(60))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("fake SDL failed to compile\n{stderr}"))
        }
    }

    fn script() -> String {
        format!(
            "\
poll {NOW_TWO}
add {ID_A} 0x28de 0x1302
add {ID_B} 0x28de 0x1303
state {ID_A} path {SENTINEL}
add 77 0x28de 0x1304
state 77 steam 9090
state 77 button 0 1
add 78 0x045e 0x028e
state 78 steam 9091
end
poll {NOW_THREE}
add {ID_C} 0x28de 0x1302
end
poll {NOW_FOUR}
add {ID_D} 0x28de 0x1302
end
poll {NOW_TAP}
button {ID_A} 0 1 {TAP_DOWN_NS}
button {ID_A} 0 0 {TAP_UP_NS}
gyro {ID_A} 1 -2 0.5 {TAP_UP_NS}
state {ID_A} axis 0 16000
state {ID_A} axis 1 -8000
state {ID_C} button 0 1
end
poll {NOW_DROP}
remove {ID_B}
end
poll {NOW_BACK}
add {ID_E} 0x28de 0x1303
end
"
        )
    }

    fn set_cursor(path: &Path, index: usize) -> Result<(), String> {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|err| err.to_string())?;
        file.write_all(format!("{index:04}\n").as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|err| err.to_string())
    }

    fn spawn_relay(temp: &Path, options: &[&str]) -> Result<Relay, String> {
        spawn_script(temp, options, &script())
    }

    mod finder {
        include!("fixtures/finder.rs");
    }

    mod sounds {
        include!("fixtures/sounds.rs");
    }

    fn spawn_script(temp: &Path, options: &[&str], script: &str) -> Result<Relay, String> {
        let source = PathBuf::from(env!("CARGO_BIN_EXE_padrelay"));
        let exe_name = source.file_name().ok_or("relay binary has no file name")?;
        let exe = temp.join(exe_name);
        if !exe.exists() {
            fs::copy(&source, &exe)
                .map_err(|err| format!("could not copy the relay binary: {err}"))?;
        }
        let script_path = temp.join("session.script");
        let cursor_path = temp.join("session.cursor");
        let rumble_path = temp.join("session.rumble");
        fs::write(&script_path, script).map_err(|err| err.to_string())?;
        set_cursor(&cursor_path, 0)?;
        let mut cmd = Command::new(&exe);
        cmd.arg("--relay").args(options);
        cmd.current_dir(temp)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("PADRELAY_SDL_SCRIPT", &script_path)
            .env("PADRELAY_SDL_CURSOR", &cursor_path)
            .env("PADRELAY_SDL_RUMBLE", &rumble_path)
            .env("APPDATA", temp)
            .env("LOCALAPPDATA", temp)
            .env("USERPROFILE", temp)
            .env("HOME", temp)
            .env("XDG_CONFIG_HOME", temp)
            .env("XDG_DATA_HOME", temp)
            .env("XDG_CACHE_HOME", temp);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW. The copied console binary must not open a desktop window.
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd
            .spawn()
            .map_err(|err| format!("could not start relay: {err}"))?;
        let stdin = child.stdin.take().ok_or("relay stdin was not piped")?;
        let stdout = child.stdout.take().ok_or("relay stdout was not piped")?;
        let stderr = child.stderr.take().ok_or("relay stderr was not piped")?;
        let lines = Arc::new(Mutex::new(Vec::new()));
        let stderr_buf = Arc::new(Mutex::new(String::new()));
        let lines_reader = Arc::clone(&lines);
        let err_reader = Arc::clone(&stderr_buf);
        let threads = vec![
            thread::spawn(move || collect_lines(stdout, lines_reader)),
            thread::spawn(move || collect_text(stderr, err_reader)),
        ];
        Ok(Relay {
            child: Some(child),
            stdin: Some(stdin),
            lines,
            stderr: stderr_buf,
            threads,
        })
    }

    fn collect_lines(pipe: impl Read, lines: Arc<Mutex<Vec<String>>>) {
        let mut reader = BufReader::new(pipe);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if buf.last() == Some(&b'\n') {
                        buf.pop();
                    }
                    if buf.last() == Some(&b'\r') {
                        buf.pop();
                    }
                    let line = String::from_utf8_lossy(&buf).into_owned();
                    let mut guard = lines.lock().unwrap_or_else(|err| err.into_inner());
                    if guard.len() < 500 {
                        guard.push(line);
                    } else if guard.len() == 500 {
                        guard.push("TOO_MANY_LINES".into());
                    }
                }
            }
        }
    }

    fn collect_text(mut pipe: impl Read, dest: Arc<Mutex<String>>) {
        let mut buf = [0u8; 1024];
        let mut total = 0usize;
        loop {
            match pipe.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if total >= 64 * 1024 {
                        continue;
                    }
                    let take = n.min(64 * 1024 - total);
                    dest.lock()
                        .unwrap_or_else(|err| err.into_inner())
                        .push_str(&String::from_utf8_lossy(&buf[..take]));
                    total += take;
                }
            }
        }
    }

    fn snapshot(lines: &Mutex<Vec<String>>) -> Vec<String> {
        lines.lock().unwrap_or_else(|err| err.into_inner()).clone()
    }

    fn wait_line(
        relay: &mut Relay,
        expected: &str,
        pred: impl Fn(&str) -> bool,
    ) -> Result<String, String> {
        // Loading a newly linked DLL on Windows can take longer than a
        // controller step. Only allow the extra time before the first report.
        let start = Instant::now();
        loop {
            let lines = snapshot(&relay.lines);
            let limit = if cfg!(windows) && lines.is_empty() {
                Duration::from_secs(30)
            } else {
                PHASE
            };
            if lines.iter().any(|line| line == "TOO_MANY_LINES") {
                return Err("relay produced too many JSON lines".into());
            }
            if let Some(line) = lines.iter().find(|line| line.contains("{\"Error\"")) {
                return Err(format!("relay returned an error: {}", redact(line)));
            }
            if let Some(line) = lines.into_iter().find(|line| pred(line)) {
                return Ok(line);
            }
            if let Some(status) = relay
                .child
                .as_mut()
                .unwrap()
                .try_wait()
                .map_err(|e| e.to_string())?
            {
                return Err(format!("relay exited with {status} before {expected}"));
            }
            if start.elapsed() >= limit {
                return Err(format!(
                    "timed out waiting for {expected} while relay was running"
                ));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn has_number(line: &str, key: &str, value: u64) -> bool {
        let needle = format!("\"{key}\":{value}");
        line.match_indices(&needle).any(|(index, _)| {
            line.as_bytes()
                .get(index + needle.len())
                .is_none_or(|byte| !byte.is_ascii_digit())
        })
    }

    fn has_ids(line: &str, ids: &str) -> bool {
        line.contains(&format!("\"ids\":[{ids}]"))
    }

    fn redact(text: &str) -> String {
        let mut out = text.to_string();
        for key in ["USERPROFILE", "HOME", "APPDATA", "LOCALAPPDATA"] {
            let Ok(value) = std::env::var(key) else {
                continue;
            };
            if value.len() < 4 {
                continue;
            }
            let forward = value.replace('\\', "/");
            out = out
                .replace(&value, "<private>")
                .replace(&forward, "<private>");
        }
        out.replace(SENTINEL, "<sentinel>")
    }

    fn assert_no_private_paths(text: &str, temp: &Path) -> Result<(), String> {
        if text.contains(SENTINEL) {
            return Err("relay output leaked the fake device path".into());
        }
        if text.contains("PadRelay-Next") {
            return Err("relay output leaked the settings folder name".into());
        }
        let temp_text = temp.to_string_lossy();
        if text.contains(temp_text.as_ref()) {
            return Err("relay output leaked the test directory".into());
        }
        let forward_temp = temp_text.replace('\\', "/");
        if text.contains(&forward_temp) {
            return Err("relay output leaked the test directory".into());
        }
        for key in ["USERPROFILE", "HOME", "APPDATA"] {
            let Ok(value) = std::env::var(key) else {
                continue;
            };
            if value.len() >= 4
                && (text.contains(&value) || text.contains(&value.replace('\\', "/")))
            {
                return Err(format!("relay output leaked {key}"));
            }
        }
        Ok(())
    }

    fn wait_rumble(path: &Path) -> Result<(), String> {
        let deadline = Instant::now() + PHASE;
        let expected = format!("{ID_A} 1000 4000 250");
        loop {
            if let Ok(text) = fs::read_to_string(path)
                && text.lines().any(|line| line == expected)
            {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err("mock rumble was not recorded".into());
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn run() -> Result<(), String> {
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        compile_fixture(temp.path())?;
        let mut relay = spawn_relay(temp.path(), &[])?;
        let cursor = temp.path().join("session.cursor");
        let rumble = temp.path().join("session.rumble");
        let outcome = exercise(&mut relay, &cursor, &rumble);
        if let Err(err) = outcome {
            let dump = redact(&relay.dump());
            drop(relay);
            return Err(format!("{err}\n{dump}"));
        }
        let status = match relay.close_and_wait(PHASE) {
            Ok(status) => status,
            Err(err) => {
                let dump = redact(&relay.dump());
                return Err(format!("{err}\n{dump}"));
            }
        };
        let dump = relay.dump();
        drop(relay);
        if !status.success() {
            return Err(format!(
                "relay exited with {status} after stdin closed\n{}",
                redact(&dump)
            ));
        }
        assert_no_private_paths(&dump, temp.path())?;
        if let Ok(log) = fs::read_to_string(&rumble) {
            assert_no_private_paths(&log, temp.path())?;
        }
        let mut single = spawn_relay(temp.path(), &["--max-players", "1"])?;
        wait_line(&mut single, "one controller", |line| {
            has_ids(line, "11,null,null,null")
        })?;
        set_cursor(&cursor, 2)?;
        single.send(r#"{"Monitor":0}"#)?;
        wait_line(&mut single, "additional devices ignored", |line| {
            has_ids(line, "11,null,null,null") && has_number(line, "time_ms", 1400)
        })?;
        if !single.close_and_wait(PHASE)?.success() {
            return Err("Single player relay did not shut down.".into());
        }
        // Same script and binary. The Steam reader must see just the
        // translated Triton, never the physical pads or our Xbox output.
        let mut relay = spawn_relay(temp.path(), &["--steam-input"])?;
        let line = wait_line(&mut relay, "Steam Input only", |line| {
            has_ids(line, "77,null,null,null")
        })?;
        if !line.contains(r#""product":4607"#)
            || !line.contains(r#""buttons":1,"#)
            || line.contains("9090")
        {
            return Err("invalid Steam metadata or a leaked Steam handle".into());
        }
        finder::steam_input(&mut relay, temp.path())?;
        if !relay.close_and_wait(PHASE)?.success() {
            return Err("Steam reader did not release controllers on EOF".into());
        }
        assert_no_private_paths(&relay.dump(), temp.path())?;
        if temp.path().join("PadRelay-Next").exists() {
            return Err("relay created a settings folder".into());
        }
        Ok(())
    }

    fn exercise(relay: &mut Relay, cursor: &Path, rumble: &Path) -> Result<(), String> {
        let two = wait_line(relay, "the first two controllers", |line| {
            has_ids(line, "11,12,null,null")
        })?;
        if !two.contains("\"product\":4866") || !two.contains("\"product\":4867") {
            return Err(format!(
                "two-slot snapshot missed product ids\n{}",
                redact(&two)
            ));
        }
        set_cursor(cursor, 1)?;
        wait_line(relay, "the third controller", |line| {
            has_ids(line, "11,12,13,null")
        })?;
        set_cursor(cursor, 2)?;
        wait_line(relay, "all four controllers", |line| {
            has_ids(line, "11,12,13,14")
        })?;
        relay.send("{\"Monitor\":0}")?;
        wait_line(relay, "timing diagnostics", |line| {
            line.contains("\"Timing\"")
        })?;
        set_cursor(cursor, 3)?;
        let tap = wait_line(relay, "a queued tap", |line| {
            has_ids(line, "11,12,13,14")
                && has_number(line, "time_ms", TAP_DOWN_NS / 1_000_000)
                && has_number(line, "time_ms", TAP_UP_NS / 1_000_000)
        })?;
        check_tap(&tap)?;
        let notices = snapshot(&relay.lines);
        if !notices.iter().any(|line| {
            matches!(
                serde_json::from_str::<Notice>(line),
                Ok(Notice::Timing { slot: 0, id: ID_A, stats })
                    if stats.total_reports == 2
                        && stats.avg_interval_ns == INTERVAL_NS
                        && stats.peak_interval_ns == INTERVAL_NS
                        && stats.streaming
            )
        }) {
            return Err(format!(
                "interval diagnostics did not record the queued tap\n{}",
                redact(&notices.join("\n"))
            ));
        }
        set_cursor(cursor, 4)?;
        wait_line(relay, "a disconnect", |line| has_ids(line, "11,null,13,14"))?;
        set_cursor(cursor, 5)?;
        wait_line(relay, "a reconnect", |line| has_ids(line, "11,22,13,14"))?;
        relay.send("{\"Rumble\":{\"slot\":0,\"low\":1000,\"high\":4000,\"ms\":120}}")?;
        wait_rumble(rumble)?;
        relay.send("\"Pause\"")?;
        wait_line(relay, "the pause acknowledgement", |line| {
            line.contains("\"Editing\"")
        })?;
        let notices = snapshot(&relay.lines);
        if notices.iter().any(|line| line.trim() == "\"Started\"") {
            return Err("relay accepted Play".into());
        }
        Ok(())
    }

    fn check_tap(line: &str) -> Result<(), String> {
        // Read exactly what the editor receives, independent of field order
        // or other telemetry added between buttons and axes.
        let Notice::Input(snapshot, edges) =
            serde_json::from_str(line).map_err(|e| format!("invalid input report: {e}"))?
        else {
            return Err("expected a controller input snapshot".into());
        };
        let [down, up] = edges.as_slice() else {
            return Err(format!(
                "expected two queued tap edges, got {}",
                edges.len()
            ));
        };
        for (edge, pressed, stamp) in [(down, 1, TAP_DOWN_NS), (up, 0, TAP_UP_NS)] {
            if edge.slot != 0
                || edge.id != ID_A
                || edge.frame.buttons != pressed
                || edge.time_ms != stamp / 1_000_000
            {
                return Err(format!("unexpected queued tap edge {edge:?}"));
            }
        }
        if !snapshot
            .observation
            .is_some_and(|o| o.slot == 0 && o.stamp == TAP_UP_NS)
        {
            return Err("observation did not keep the SDL release timestamp".into());
        }
        let moved = snapshot.frames[0].ok_or("missing first controller")?;
        if moved.buttons != 0 || moved.axes != [16000, -8000, 0, 0, 0, 0] {
            return Err(format!("unexpected motion snapshot {moved:?}"));
        }
        if moved.stick_sensors != 3 {
            return Err("both sticks should have touch sensors".into());
        }
        if moved.gyro != [1.0, -2.0, 0.5] || moved.gyro_ns != Some(TAP_UP_NS) {
            return Err(format!("unexpected gyro snapshot {moved:?}"));
        }
        let held = snapshot.frames[2].ok_or("missing third controller")?;
        if held.buttons != 1 || held.axes != [0; 6] {
            return Err(format!("unexpected held-button snapshot {held:?}"));
        }
        if moved.battery != 80 {
            return Err("battery snapshot missing".into());
        }
        Ok(())
    }

    #[test]
    fn relay_jsonl_monitors_fake_sdl_session() {
        if let Err(err) = run() {
            panic!("{}", redact(&err));
        }
    }
}
