//! Synthetic, offline unit tests for health diagnostics.
//! Never probes actual hardware or system drivers.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::conflicts::{ConflictMatcher, evaluate_conflicts, scan_proc_dir};
use super::linux::{
    HidrawSummary, UinputStatus, evaluate_hidraw, evaluate_uinput, inspect_hidraw_tree,
    inspect_uinput_with, parse_triton_uevent,
};
use super::windows::{
    BRIDGE_DLL_NAME, BridgeStatus, DriverStatus, evaluate_bridge, evaluate_driver, evaluate_legacy,
    evaluate_signin, inspect_bridge_in_dir, legacy_uninstaller, sanitize_version,
};
use super::{Fix, Health, Line, SdlStatus, State, evaluate_sdl, inspect_sdl_in_dir};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("padrelay_health_test_{label}_{pid}_{id}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn sdl_detection_in_exe_dir_and_privacy() {
    let dir = TempDir::new("sdl");
    let dir_str = dir.path().to_string_lossy().to_string();

    // Missing
    assert_eq!(
        inspect_sdl_in_dir(Some(dir.path()), "SDL3.dll", false),
        SdlStatus::Missing
    );
    let missing_line = evaluate_sdl(SdlStatus::Missing, "SDL3.dll");
    assert_eq!(missing_line.state, State::Warning);
    assert!(missing_line.detail.contains("SDL3.dll"));
    assert!(!missing_line.detail.contains(&dir_str));

    // Directory instead of file -> invalid
    fs::create_dir(dir.path().join("SDL3.dll")).unwrap();
    assert_eq!(
        inspect_sdl_in_dir(Some(dir.path()), "SDL3.dll", false),
        SdlStatus::InvalidFile
    );
    assert_eq!(
        inspect_sdl_in_dir(Some(dir.path()), "SDL3.dll", true),
        SdlStatus::InvalidFile
    );
    fs::remove_dir(dir.path().join("SDL3.dll")).unwrap();

    // Regular file -> ready
    fs::write(dir.path().join("SDL3.dll"), b"synthetic").unwrap();
    assert_eq!(
        inspect_sdl_in_dir(Some(dir.path()), "SDL3.dll", false),
        SdlStatus::Ready
    );
    let ok_line = evaluate_sdl(SdlStatus::Ready, "SDL3.dll");
    assert_eq!(ok_line.state, State::Good);
    assert!(ok_line.detail.contains("SDL3.dll"));
    assert!(!ok_line.detail.contains(&dir_str));

    // Unknown exe dir -> info
    assert_eq!(
        inspect_sdl_in_dir(None, "libSDL3.so.0", true),
        SdlStatus::UnknownExeDir
    );
    assert_eq!(
        evaluate_sdl(SdlStatus::UnknownExeDir, "libSDL3.so.0").state,
        State::Info
    );
}

#[test]
fn windows_bridge_detection_in_exe_dir() {
    let dir = TempDir::new("bridge");
    let dir_str = dir.path().to_string_lossy().to_string();

    assert_eq!(
        inspect_bridge_in_dir(Some(dir.path())),
        BridgeStatus::Missing
    );
    let miss = evaluate_bridge(BridgeStatus::Missing);
    assert_eq!(miss.state, State::Warning);
    assert!(miss.detail.contains(BRIDGE_DLL_NAME));
    assert!(!miss.detail.contains(&dir_str));

    fs::create_dir(dir.path().join(BRIDGE_DLL_NAME)).unwrap();
    assert_eq!(
        inspect_bridge_in_dir(Some(dir.path())),
        BridgeStatus::InvalidFile
    );
    assert_eq!(
        evaluate_bridge(BridgeStatus::InvalidFile).state,
        State::Warning
    );
    fs::remove_dir(dir.path().join(BRIDGE_DLL_NAME)).unwrap();

    fs::write(dir.path().join(BRIDGE_DLL_NAME), b"synthetic").unwrap();
    assert_eq!(inspect_bridge_in_dir(Some(dir.path())), BridgeStatus::Ready);
    let ready = evaluate_bridge(BridgeStatus::Ready);
    assert_eq!(ready.state, State::Good);
    assert!(!ready.detail.contains(&dir_str));

    assert_eq!(inspect_bridge_in_dir(None), BridgeStatus::UnknownExeDir);
    assert_eq!(
        evaluate_bridge(BridgeStatus::UnknownExeDir).state,
        State::Info
    );
}

#[test]
fn windows_driver_evaluation_and_version_sanitization() {
    let missing = evaluate_driver(&DriverStatus::default());
    assert_eq!(missing.state, State::Warning);
    assert!(missing.detail.contains("usbip-win2"));
    assert!(missing.detail.contains("PadRelay Setup"));
    assert_eq!(missing.fix(), Some(Fix::Driver));

    let disabled = evaluate_driver(&DriverStatus {
        installed: true,
        version: Some("0.9.8.1".to_string()),
        disabled: true,
        interface_present: false,
    });
    assert_eq!(disabled.state, State::Warning);
    assert!(disabled.detail.contains("0.9.8.1"));
    assert!(disabled.detail.contains("disabled"));

    let ready_active = evaluate_driver(&DriverStatus {
        installed: true,
        version: Some("0.9.8.1".to_string()),
        disabled: false,
        interface_present: true,
    });
    assert_eq!(ready_active.state, State::Good);
    assert!(ready_active.detail.contains("0.9.8.1"));
    assert!(ready_active.detail.contains("active"));

    // Malformed / path-like version strings must be stripped.
    assert_eq!(sanitize_version("0.9.8.1"), Some("0.9.8.1".to_string()));
    assert_eq!(sanitize_version(r"C:\Users\alice\usbip"), None);
    assert_eq!(sanitize_version("   "), None);
    let sanitized = evaluate_driver(&DriverStatus {
        installed: true,
        version: Some(r"C:\Users\alice\secret".to_string()),
        disabled: false,
        interface_present: false,
    });
    assert_eq!(sanitized.state, State::Warning);
    assert!(sanitized.detail.contains("offline"));
    assert!(!sanitized.detail.contains("alice"));
    assert!(!sanitized.detail.contains("secret"));
}

#[test]
fn linux_uinput_synthetic_fixtures() {
    let dir = TempDir::new("uinput");
    let primary = dir.path().join("uinput");
    let fallback = dir.path().join("input_uinput");

    // Neither exists
    assert_eq!(
        inspect_uinput_with(&primary, &fallback, |_| true),
        UinputStatus::Missing
    );
    let miss_line = evaluate_uinput(UinputStatus::Missing, false);
    assert_eq!(miss_line.state, State::Warning);
    assert!(miss_line.detail.contains("modprobe uinput"));

    // Fallback exists, blocked
    fs::write(&fallback, b"").unwrap();
    assert_eq!(
        inspect_uinput_with(&primary, &fallback, |_| false),
        UinputStatus::NoPermission("/dev/input/uinput")
    );
    let blocked_no_rules = evaluate_uinput(UinputStatus::NoPermission("/dev/input/uinput"), false);
    assert_eq!(blocked_no_rules.state, State::Warning);
    assert!(blocked_no_rules.detail.contains("setup-udev.sh"));

    let blocked_with_rules = evaluate_uinput(UinputStatus::NoPermission("/dev/uinput"), true);
    assert_eq!(blocked_with_rules.state, State::Warning);
    assert!(blocked_with_rules.detail.contains("log out"));

    // Primary exists and is accessible
    fs::write(&primary, b"").unwrap();
    assert_eq!(
        inspect_uinput_with(&primary, &fallback, |p| p == primary),
        UinputStatus::Ready("/dev/uinput")
    );
    let ready_line = evaluate_uinput(UinputStatus::Ready("/dev/uinput"), true);
    assert_eq!(ready_line.state, State::Good);
    assert!(ready_line.detail.contains("/dev/uinput"));
}

#[test]
fn linux_triton_hidraw_uevent_and_tree() {
    assert!(parse_triton_uevent("HID_ID=0003:000028DE:00001302\n"));
    assert!(parse_triton_uevent("hid_id=0005:000028de:00001303\n"));
    assert!(parse_triton_uevent("HID_ID=0003:000028DE:00001304\n"));
    assert!(parse_triton_uevent("HID_ID=0003:000028DE:00001305\n"));
    assert!(!parse_triton_uevent("HID_ID=0003:0000045E:0000028E\n"));
    assert!(!parse_triton_uevent("HID_ID=0003:000028DE:00001142\n"));
    assert!(!parse_triton_uevent("HID_NAME=28de 1302 fake\n"));

    let dir = TempDir::new("hidraw");
    let sys_hidraw = dir.path().join("sys_hidraw");
    let dev_root = dir.path().join("dev");
    fs::create_dir_all(&sys_hidraw).unwrap();
    fs::create_dir_all(&dev_root).unwrap();

    // Empty tree -> Info
    let empty = inspect_hidraw_tree(&sys_hidraw, &dev_root, |_| true);
    assert_eq!(
        empty,
        HidrawSummary {
            total: 0,
            blocked: 0
        }
    );
    assert_eq!(evaluate_hidraw(empty, false).state, State::Info);
    assert_eq!(evaluate_hidraw(empty, true).state, State::Info);

    // Populate hidraw0 (Triton wired), hidraw1 (unrelated Xbox), hidraw2 (Triton puck), hidrawX (ignored)
    let make_node = |name: &str, uevent: &str| {
        let dev_dir = sys_hidraw.join(name).join("device");
        fs::create_dir_all(&dev_dir).unwrap();
        fs::write(dev_dir.join("uevent"), uevent).unwrap();
    };
    make_node(
        "hidraw0",
        "DRIVER=hid-generic\nHID_ID=0003:000028DE:00001302\n",
    );
    make_node(
        "hidraw1",
        "DRIVER=hid-generic\nHID_ID=0003:0000045E:0000028E\n",
    );
    make_node(
        "hidraw2",
        "DRIVER=hid-generic\nHID_ID=0003:000028de:00001304\n",
    );
    make_node("hidrawBad", "HID_ID=0003:000028DE:00001302\n");

    let all_ok = inspect_hidraw_tree(&sys_hidraw, &dev_root, |_| true);
    assert_eq!(
        all_ok,
        HidrawSummary {
            total: 2,
            blocked: 0
        }
    );
    let ok_line = evaluate_hidraw(all_ok, true);
    assert_eq!(ok_line.state, State::Good);
    assert!(!ok_line.detail.contains("hidraw0"));

    let one_blocked = inspect_hidraw_tree(&sys_hidraw, &dev_root, |p| {
        p.file_name().and_then(|n| n.to_str()) == Some("hidraw0")
    });
    assert_eq!(
        one_blocked,
        HidrawSummary {
            total: 2,
            blocked: 1
        }
    );
    let blocked_line = evaluate_hidraw(one_blocked, false);
    assert_eq!(blocked_line.state, State::Warning);
    assert!(blocked_line.detail.contains("setup-udev.sh"));
    assert!(!blocked_line.detail.contains("hidraw2"));
    assert!(
        !blocked_line
            .detail
            .contains(&dir.path().to_string_lossy().to_string())
    );
}

#[test]
fn conflict_matching_deduplicates_and_scans_synthetic_proc() {
    let mut matcher = ConflictMatcher::new();
    matcher.observe("C:\\Program Files (x86)\\Steam\\Steam.exe");
    matcher.observe("steam.exe");
    matcher.observe("/usr/bin/steam");
    matcher.observe("reWASDEngine.exe");
    matcher.observe("reWASDGui.exe");
    matcher.observe("my_private_tax_app.exe");
    matcher.observe("/home/alice/secret_tool");

    let apps = matcher.results();
    assert_eq!(apps.len(), 2);
    assert_eq!(apps[0].name, "Steam");
    assert_eq!(apps[1].name, "reWASD");

    let line = evaluate_conflicts(Ok(apps));
    assert_eq!(line.state, State::Warning);
    assert!(line.detail.contains("Steam"));
    assert!(line.detail.contains("reWASD"));
    assert!(!line.detail.contains("my_private_tax_app"));
    assert!(!line.detail.contains("alice"));

    // More than 4 conflicts truncates with "+N more"
    let mut many = ConflictMatcher::new();
    for img in [
        "steam.exe",
        "ds4windows.exe",
        "rewasd.exe",
        "joytokey.exe",
        "antimicrox",
        "hhd",
    ] {
        many.observe(img);
    }
    let many_line = evaluate_conflicts(Ok(many.results()));
    assert_eq!(many_line.state, State::Warning);
    assert!(many_line.detail.contains("+2 more"));

    // Error & empty cases
    assert_eq!(evaluate_conflicts(Err(())).state, State::Info);
    assert_eq!(evaluate_conflicts(Ok(Vec::new())).state, State::Good);

    // Synthetic /proc scan
    let proc_dir = TempDir::new("proc");
    let add_proc = |pid: &str, comm: &str, cmdline: &[u8]| {
        let p = proc_dir.path().join(pid);
        fs::create_dir_all(&p).unwrap();
        fs::write(p.join("comm"), comm).unwrap();
        fs::write(p.join("cmdline"), cmdline).unwrap();
    };
    add_proc("100", "steam\n", b"/usr/bin/steam\0-silent\0");
    add_proc(
        "200",
        "python3\n",
        b"/usr/bin/input-remapper-service\0--config\0/home/bob/cfg\0",
    );
    add_proc("300", "antimicrox\n", b"/usr/bin/antimicrox\0");
    add_proc("400", "private-bank\n", b"/home/bob/private-bank\0");
    // Non-numeric entry ignored
    fs::create_dir_all(proc_dir.path().join("self")).unwrap();

    // Skipping self PID 300 excludes antimicrox
    let found = scan_proc_dir(proc_dir.path(), 300).unwrap();
    let names: Vec<&str> = found.iter().map(|a| a.name).collect();
    assert_eq!(names, vec!["Steam", "Input Remapper"]);
}

#[test]
fn summary_format_is_clean_and_privacy_safe() {
    let health = Health {
        lines: vec![
            Line {
                title: "Controller input library ready".to_string(),
                detail: "Local SDL3 library (SDL3.dll) is present next to PadRelay.".to_string(),
                state: State::Good,
            },
            Line {
                title: "No Steam Controller detected".to_string(),
                detail: "Connect via USB-C, wireless puck, or Bluetooth.".to_string(),
                state: State::Info,
            },
            Line {
                title: "Potential conflict: Steam".to_string(),
                detail: "Steam is running. Exit it if your controller stops responding."
                    .to_string(),
                state: State::Warning,
            },
        ],
    };

    let text = health.summary();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0], "PadRelay Setup Check");
    assert_eq!(
        lines[1],
        "Controller input library ready: Ready — Local SDL3 library (SDL3.dll) is present next to PadRelay."
    );
    assert_eq!(
        lines[2],
        "No Steam Controller detected: Note — Connect via USB-C, wireless puck, or Bluetooth."
    );
    assert_eq!(
        lines[3],
        "Potential conflict: Steam: Needs attention — Steam is running. Exit it if your controller stops responding."
    );
}

#[test]
fn steam_is_a_source_only_when_explicitly_selected() {
    let mut tracker = ConflictMatcher::new();
    tracker.observe("steam.exe");
    assert_eq!(
        super::conflicts::for_source(Ok(tracker.results()), false).state,
        State::Warning
    );
    assert_eq!(
        super::conflicts::for_source(Ok(tracker.results()), true).state,
        State::Good
    );
    tracker.observe("DS4Windows.exe");
    let warning = super::conflicts::for_source(Ok(tracker.results()), true);
    assert_eq!(warning.state, State::Warning);
    assert!(warning.title.contains("DS4Windows") && !warning.title.contains("Steam"));
}

#[test]
fn windows_signin_health_reports_only_when_installed() {
    for hidden in [
        crate::signin::Status::Unsupported,
        crate::signin::Status::DriverMissing,
        crate::signin::Status::Disabled,
    ] {
        assert!(evaluate_signin(hidden).is_none());
    }
    let ready = evaluate_signin(crate::signin::Status::Enabled).unwrap();
    assert_eq!(ready.state, State::Good);
    assert_eq!(ready.fix(), None);
    assert!(ready.detail.contains("PadRelaySignIn"));

    let stopped = evaluate_signin(crate::signin::Status::Stopped).unwrap();
    assert_eq!(stopped.state, State::Warning);
    assert_eq!(stopped.fix(), Some(Fix::SigninStart));
    assert!(stopped.detail.contains("not running"));

    let stale = evaluate_signin(crate::signin::Status::NeedsUpdate).unwrap();
    assert_eq!(stale.state, State::Warning);
    assert_eq!(stale.fix(), Some(Fix::SigninUpdate));
    assert!(stale.detail.contains("does not match"));
}

#[test]
fn only_a_missing_driver_or_installed_legacy_offers_a_setup_fix() {
    // Setup never repairs an installed driver, so only "missing" offers it.
    for status in [
        DriverStatus {
            installed: true,
            disabled: true,
            ..Default::default()
        },
        DriverStatus {
            installed: true,
            ..Default::default()
        },
        DriverStatus {
            installed: true,
            interface_present: true,
            ..Default::default()
        },
    ] {
        assert_eq!(evaluate_driver(&status).fix(), None);
    }
    assert!(evaluate_legacy(false).is_none());
    let legacy = evaluate_legacy(true).unwrap();
    assert_eq!(
        (legacy.state, legacy.fix()),
        (State::Info, Some(Fix::Legacy))
    );
    assert!(legacy.detail.contains("profiles") && legacy.detail.contains("usbip-win2"));
    assert!(!legacy.detail.contains(":\\"), "no personal paths");
    let sdl = evaluate_sdl(SdlStatus::Missing, "SDL3.dll");
    assert_eq!(sdl.fix(), None);
}

#[test]
fn legacy_uninstall_entries_are_read_like_setup_reads_them() {
    let unins = r"C:\Users\Alex\AppData\Local\Programs\PadRelay\unins000.exe";
    for raw in [
        format!("\"{unins}\""),
        format!("\"{unins}\" /SILENT"),
        format!("  {unins}  "),
        format!("{unins} /LOG"),
        format!("\"{}\"", unins.to_uppercase()),
    ] {
        let found = legacy_uninstaller(&raw).unwrap_or_else(|| panic!("{raw}"));
        assert!(found.to_string_lossy().eq_ignore_ascii_case(unins), "{raw}");
    }
    for raw in [
        "",
        "\"",
        "\"C:\\PadRelay\\unins000.exe",
        r"\\server\share\unins000.exe",
        r"C:\PadRelay\..\Other\unins000.exe",
        r"PadRelay\unins000.exe",
        r"C:\PadRelay\uninstall.exe",
        r"C:\PadRelay\unins00a.exe",
        r"C:\PadRelay\unins0000.exe",
        r"C:\PadRelay\unins€.exe",
        r"C:\PadRelay\PadRelay.exe",
    ] {
        assert_eq!(legacy_uninstaller(raw), None, "{raw}");
    }
}
