use super::*;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const EXE: &str = "PadRelay-Next-Setup-x64.exe";
const DEB: &str = "PadRelay-Next-linux-x86_64.deb";
const RPM: &str = "PadRelay-Next-linux-x86_64.rpm";
const TGZ: &str = "PadRelay-Next-linux-x86_64.tar.gz";
const LEGACY: &str = "PadRelay-Setup-x64.exe";
const T0: i64 = 1_609_459_200;

struct Hold(Arc<AtomicBool>);

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn ahead_of_package() {
    let current = parse_running(env!("CARGO_PKG_VERSION")).expect("package version");
    assert!(
        parse_stable("9.0.0")
            .unwrap()
            .cmp_precedence(&current)
            .is_gt(),
        "fixture 9.0.0 must be newer than {}",
        env!("CARGO_PKG_VERSION")
    );
    assert!(
        !parse_stable("0.0.0")
            .unwrap()
            .cmp_precedence(&current)
            .is_gt()
    );
}

fn files(tag: &str, name: &str) -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({
            "name": name,
            "state": "uploaded",
            "browser_download_url": download_url(tag, name),
        }),
        serde_json::json!({
            "name": format!("{name}.sha256"),
            "state": "uploaded",
            "browser_download_url": download_url(tag, &format!("{name}.sha256")),
        }),
    ]
}

fn release(tag: &str, draft: bool, pre: bool, assets: Vec<serde_json::Value>) -> serde_json::Value {
    serde_json::json!({
        "tag_name": tag,
        "name": "PadRelay",
        "draft": draft,
        "prerelease": pre,
        "assets": assets,
    })
}

fn published(tag: &str, name: &str) -> serde_json::Value {
    release(tag, false, false, files(tag, name))
}

fn list(items: Vec<serde_json::Value>) -> Vec<u8> {
    serde_json::to_vec(&items).unwrap()
}

fn offer(bytes: &[u8], current: &str, names: &[&str]) -> Option<Offer> {
    select(bytes, current, names).unwrap()
}

fn finish(updates: &mut Updates) {
    let start = Instant::now();
    for _ in 0..200 {
        if !updates.busy() {
            return;
        }
        thread::sleep(Duration::from_millis(5));
        let _ = updates.tick();
        if start.elapsed() > Duration::from_secs(2) {
            break;
        }
    }
    assert!(!updates.busy(), "check did not finish without the network");
}

fn fresh(dir: &Path) -> Updates {
    let mut updates = Updates::new(dir);
    updates.set_now(T0);
    updates
}

#[test]
fn tags_and_semver() {
    assert_eq!(
        parse_next_tag("padrelay-next-1.2.3").unwrap().to_string(),
        "1.2.3"
    );
    assert_eq!(
        parse_next_tag("padrelay-next-v1.2.3").unwrap().to_string(),
        "1.2.3"
    );
    for rejected in [
        "padrelay-v1.2.3",
        "PadRelay-next-1.2.3",
        "padrelay-next-1.2.3-rc.1",
        "padrelay-next-1.2.3+meta",
        "padrelay-next-01.2.3",
        "padrelay-nextish-1.2.3",
        "padrelay-next-1.2",
        "padrelay-next-v",
        "padrelay-next-vv1.2.3",
        "latest",
    ] {
        assert!(parse_next_tag(rejected).is_none(), "{rejected}");
    }

    let chain = [
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0-alpha.beta",
        "1.0.0-beta",
        "1.0.0-beta.2",
        "1.0.0-beta.11",
        "1.0.0-rc.1",
        "1.0.0",
    ];
    let parsed: Vec<_> = chain
        .iter()
        .map(|text| parse_running(text).unwrap())
        .collect();
    for pair in parsed.windows(2) {
        assert!(
            pair[0].cmp_precedence(&pair[1]) == std::cmp::Ordering::Less,
            "{pair:?}"
        );
    }
    assert!(
        parse_running("0.1.0-dev")
            .unwrap()
            .cmp_precedence(&parse_running("0.1.0").unwrap())
            == std::cmp::Ordering::Less
    );
    assert!(
        parse_stable("0.10.0")
            .unwrap()
            .cmp_precedence(&parse_stable("0.9.0").unwrap())
            .is_gt()
    );
    assert_eq!(
        parse_running("v1.2.3+build.7")
            .unwrap()
            .cmp_precedence(&parse_stable("1.2.3").unwrap()),
        std::cmp::Ordering::Equal
    );
    assert!(
        parse_running("1.0.0-1")
            .unwrap()
            .cmp_precedence(&parse_running("1.0.0-a").unwrap())
            == std::cmp::Ordering::Less
    );
    assert!(parse_running("dev").is_none());
    assert!(parse_running("1.2").is_none());
    assert!(parse_running("01.2.3").is_none());
    assert!(parse_running("1.0.0-01").is_none());
}

#[test]
fn dates_and_interval() {
    assert_eq!(format_unix(0), "1970-01-01 00:00 UTC");
    assert_eq!(format_unix(86_400), "1970-01-02 00:00 UTC");
    assert_eq!(format_unix(T0), "2021-01-01 00:00 UTC");
    assert_eq!(format_unix(T0 + DAY), "2021-01-02 00:00 UTC");
    assert_eq!(format_unix(1_700_000_000), "2023-11-14 22:13 UTC");
    assert_eq!(format_unix(-1), "unknown");
    assert!(due(None, T0));
    assert!(!due(Some(T0), T0));
    assert!(!due(Some(T0), T0 + DAY - 1));
    assert!(due(Some(T0), T0 + DAY));
    assert!(due(Some(T0 + 10), T0));
}

#[test]
fn parses_only_newer_next_packages() {
    let tag = "padrelay-next-9.0.0";
    let older = "padrelay-next-8.0.0";
    let body = list(vec![published(tag, EXE)]);
    let found = offer(&body, "0.1.0", WINDOWS_FILES).unwrap();
    assert_eq!(found.version, "9.0.0");
    assert_eq!(found.page, page_url(tag));
    assert!(!found.page.contains("latest"));
    assert!(!found.page.contains("/download/"));

    assert!(offer(&body, "0.1.0-dev", WINDOWS_FILES).unwrap().version == "9.0.0");
    assert!(offer(&body, "9.0.0", WINDOWS_FILES).is_none());
    assert!(offer(&body, "9.0.0+5", WINDOWS_FILES).is_none());
    assert!(
        offer(
            &list(vec![published("padrelay-next-1.2.4", EXE)]),
            "1.2.3+9",
            WINDOWS_FILES
        )
        .is_some()
    );
    assert!(select(&body, "dev", WINDOWS_FILES).is_err());
    let mut only_exe = files(tag, EXE);
    only_exe.pop();
    assert!(
        offer(
            &list(vec![release(tag, false, false, only_exe)]),
            "0.1.0",
            WINDOWS_FILES
        )
        .is_none()
    );

    assert!(offer(&list(vec![published(tag, EXE)]), "0.1.0", LINUX_FILES).is_none());
    assert!(offer(&list(vec![published(tag, DEB)]), "0.1.0", LINUX_FILES).is_some());
    assert!(offer(&list(vec![published(tag, RPM)]), "0.1.0", LINUX_FILES).is_some());
    assert!(offer(&list(vec![published(tag, TGZ)]), "0.1.0", LINUX_FILES).is_some());
    assert!(offer(&list(vec![published(tag, DEB)]), "0.1.0", WINDOWS_FILES).is_none());
    assert!(offer(&body, "0.1.0", &[]).is_none());

    let mut named = published(tag, EXE);
    named["name"] = serde_json::json!("PadRelay 9.0.0");
    assert!(offer(&list(vec![named]), "0.1.0", WINDOWS_FILES).is_some());

    assert!(
        offer(
            &list(vec![release(tag, true, false, files(tag, EXE))]),
            "0.1.0",
            WINDOWS_FILES
        )
        .is_none()
    );
    assert!(
        offer(
            &list(vec![release(tag, false, true, files(tag, EXE))]),
            "0.1.0",
            WINDOWS_FILES
        )
        .is_none()
    );
    let mut missing_flag = published(tag, EXE);
    missing_flag.as_object_mut().unwrap().remove("prerelease");
    assert!(offer(&list(vec![missing_flag]), "0.1.0", WINDOWS_FILES).is_none());

    let mut legacy = published("padrelay-v9.0.0", EXE);
    legacy["name"] = serde_json::json!("padrelay-next-9.0.0");
    assert!(offer(&list(vec![legacy]), "0.1.0", WINDOWS_FILES).is_none());
    assert!(offer(&list(vec![published(tag, LEGACY)]), "0.1.0", WINDOWS_FILES).is_none());
    assert!(
        offer(
            &list(vec![published("padrelay-next-0.0.1", EXE)]),
            "0.1.0",
            WINDOWS_FILES
        )
        .is_none()
    );

    let picked = offer(
        &list(vec![
            published("padrelay-next-0.9.0", EXE),
            release(tag, true, false, files(tag, EXE)),
            published("padrelay-next-0.8.0", EXE),
            published("padrelay-next-0.10.0", EXE),
        ]),
        "0.1.0",
        WINDOWS_FILES,
    )
    .unwrap();
    assert_eq!(picked.version, "0.10.0");

    let mut evil = files(tag, EXE);
    evil[1]["browser_download_url"] =
        serde_json::json!("https://objects.githubusercontent.com/evil");
    assert!(
        offer(
            &list(vec![release(tag, false, false, evil.clone())]),
            "0.1.0",
            WINDOWS_FILES
        )
        .is_none()
    );
    evil[0]["browser_download_url"] = serde_json::json!(download_url(tag, EXE));
    evil[1]["browser_download_url"] = serde_json::json!(format!(
        "http://github.com/DeusesPR/PadRelay/releases/download/{tag}/{EXE}.sha256"
    ));
    assert!(
        offer(
            &list(vec![release(tag, false, false, evil)]),
            "0.1.0",
            WINDOWS_FILES
        )
        .is_none()
    );

    let mut query = files(tag, EXE);
    query[0]["browser_download_url"] =
        serde_json::json!(format!("{}?raw=1", download_url(tag, EXE)));
    assert!(
        offer(
            &list(vec![release(tag, false, false, query)]),
            "0.1.0",
            WINDOWS_FILES
        )
        .is_none()
    );

    let fallback = offer(
        &list(vec![
            release(tag, false, false, {
                let mut bad = files(tag, EXE);
                bad[0]["browser_download_url"] = serde_json::json!(
                    "https://github.com/DeusesPR/PadRelay.evil/releases/download/x"
                );
                bad
            }),
            published(older, EXE),
        ]),
        "0.1.0",
        WINDOWS_FILES,
    )
    .unwrap();
    assert_eq!(fallback.version, "8.0.0");

    let mut bare = files(tag, EXE);
    bare[0].as_object_mut().unwrap().remove("state");
    bare[1].as_object_mut().unwrap().remove("state");
    assert!(
        offer(
            &list(vec![release(tag, false, false, bare)]),
            "0.1.0",
            WINDOWS_FILES
        )
        .is_some()
    );
    let mut starting = files(tag, EXE);
    starting[0]["state"] = serde_json::json!("starter");
    assert!(
        offer(
            &list(vec![release(tag, false, false, starting)]),
            "0.1.0",
            WINDOWS_FILES
        )
        .is_none()
    );

    assert!(
        select(
            b"{\"tag_name\":\"padrelay-next-9.0.0\"}",
            "0.1.0",
            WINDOWS_FILES
        )
        .is_err()
    );
    assert!(select(b"", "0.1.0", WINDOWS_FILES).is_err());
    assert!(select(b"not-json", "0.1.0", WINDOWS_FILES).is_err());
    let mut huge = vec![b' '; MAX_BODY + 1];
    huge[0] = b'[';
    huge[MAX_BODY] = b']';
    assert!(select(&huge, "0.1.0", WINDOWS_FILES).is_err());
    assert!(offer(&list(vec![]), "0.1.0", WINDOWS_FILES).is_none());
}

#[test]
fn curl_plan_stays_on_the_official_list() {
    assert_eq!(
        RELEASES,
        "https://api.github.com/repos/DeusesPR/PadRelay/releases"
    );
    assert!(!RELEASES.contains("latest"));
    let plan = transport::request(RELEASES, MAX_BODY as u64, "0.1.0-dev", true).unwrap();
    let args: Vec<_> = plan
        .get_args()
        .map(|v| v.to_str().unwrap().to_owned())
        .collect();
    let program = plan.get_program().to_str().unwrap();
    assert_eq!(args.first().map(String::as_str), Some("-q"));
    assert_eq!(args.last().map(String::as_str), Some(RELEASES));
    {
        let has = |left: &str, right: &str| {
            args.windows(2)
                .any(|pair| pair[0] == left && pair[1] == right)
        };
        assert!(has("--max-redirs", "0"));
        assert!(has("--connect-timeout", "20"));
        assert!(has("--max-time", "45"));
        assert!(args.iter().any(|arg| arg == "--compressed"));
        assert!(has("--max-filesize", "4194304"));
        assert!(has("--proto", "=https"));
        assert!(has("--proto-redir", "=https"));
        assert!(has("--noproxy", "*"));
        assert!(has("--retry", "0"));
        assert!(has("--user-agent", "PadRelay-Next/0.1.0-dev"));
    }
    for arg in &args {
        assert!(!arg.contains("latest"), "{arg}");
        assert_ne!(arg, "-L");
        assert_ne!(arg, "--location");
        assert_ne!(arg, "--location-trusted");
        assert_ne!(arg, "--config");
    }
    assert!(!program.contains("cmd"));
    assert_eq!(user_agent("0.1.0\n-dev"), "PadRelay-Next/0.1.0-dev");
    assert_eq!(user_agent("  "), "PadRelay-Next/dev");
    #[cfg(windows)]
    {
        assert_eq!(program, CURL_WINDOWS);
        assert_eq!(CREATE_NO_WINDOW, 0x0800_0000);
    }
    #[cfg(target_os = "linux")]
    assert_eq!(program, CURL_LINUX);
    #[cfg(any(target_os = "linux", test))]
    {
        assert_eq!(CURL_LINUX, "/usr/bin/curl");
        assert!(CURL_LINUX.starts_with('/'));
        assert!(!CURL_LINUX.contains(".."));
    }
}

#[test]
fn compression_is_optional_and_never_changes_a_download() {
    for (url, size, compress, timeout) in [
        (RELEASES, MAX_BODY as u64, false, "45"),
        (
            "https://github.com/owner/project/SHA256SUMS.txt",
            512,
            true,
            "45",
        ),
        (
            "https://release-assets.githubusercontent.com/file",
            30_000_000,
            true,
            "900",
        ),
    ] {
        let plan = transport::request(url, size, "2.0.0", compress).unwrap();
        let args: Vec<_> = plan.get_args().map(|v| v.to_str().unwrap()).collect();
        assert!(!args.contains(&"--compressed"));
        assert!(args.windows(2).any(|w| w == ["--max-time", timeout]));
        assert_eq!(args.contains(&"--speed-limit"), timeout == "900");
        assert_eq!(args.contains(&"--speed-time"), timeout == "900");
    }
}

#[test]
fn sidecar_roundtrip_and_rejected_tags() {
    ahead_of_package();
    let dir = tempfile::tempdir().unwrap();
    let created = fresh(dir.path());
    assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
    assert!(!created.enabled());
    assert!(created.available().is_none());
    assert!(created.url().is_none());
    assert!(!created.busy());
    assert_eq!(created.spawns(), 0);
    assert_eq!(
        created.schedule(),
        "Last automatic check   never\nNext automatic check   disabled"
    );
    assert_eq!(created.summary(), "Automatic update checks are off.");
    drop(created);

    fs::write(dir.path().join(STORE_NAME), b"not json").unwrap();
    assert!(!Updates::new(dir.path()).enabled());

    let hostile = r#"{"enabled":true,"last":-4,"tag":"padrelay-v9.0.0","ok":true,"page":"https://evil.example/p"}"#;
    fs::write(dir.path().join(STORE_NAME), hostile).unwrap();
    let loaded = fresh(dir.path());
    assert!(loaded.enabled());
    assert!(loaded.available().is_none());
    assert!(loaded.url().is_none());
    assert_eq!(
        loaded.summary(),
        no_new_release(env!("CARGO_PKG_VERSION_PRE"))
    );
    assert!(loaded.schedule().contains("never"));
    drop(loaded);

    fs::write(
        dir.path().join(STORE_NAME),
        r#"{"enabled":true,"tag":"padrelay-next-9.0.0","ok":false,"last":1609459200}"#,
    )
    .unwrap();
    let kept = fresh(dir.path());
    assert_eq!(kept.available(), Some("9.0.0"));
    assert_eq!(kept.url(), Some(page_url("padrelay-next-9.0.0").as_str()));
    assert!(kept.summary().contains("PadRelay 9.0.0 is available."));
    assert_eq!(
        kept.schedule(),
        "Last automatic check   2021-01-01 00:00 UTC\nNext automatic check   2021-01-02 00:00 UTC"
    );
    drop(kept);

    fs::write(dir.path().join(STORE_NAME), vec![b'x'; MAX_STORE + 1]).unwrap();
    assert!(!Updates::new(dir.path()).enabled());

    let mut updates = fresh(dir.path());
    updates.set_enabled(true).unwrap();
    let again = Updates::new(dir.path());
    assert!(again.enabled());
    assert_eq!(
        again.schedule(),
        "Last automatic check   never\nNext automatic check   due"
    );
    assert_eq!(again.summary(), "No update check yet.");

    let file = dir.path().join("blocked");
    fs::write(&file, b"x").unwrap();
    let mut blocked = Updates::new(&file);
    assert!(blocked.set_enabled(true).is_err());
    assert!(!blocked.enabled());
}

#[test]
fn preview_builds_never_claim_to_be_the_latest_local_copy() {
    assert_eq!(
        no_new_release("dev"),
        "No newer stable release found on GitHub. Install preview builds manually."
    );
    assert_eq!(
        no_new_release(""),
        "No newer stable release found on GitHub."
    );
    let dir = tempfile::tempdir().unwrap();
    let mut updates = fresh(dir.path());
    let mut preview = published("padrelay-next-v9.0.1", host_files().unwrap()[0]);
    preview["prerelease"] = true.into();
    updates.set_feed(Ok(list(vec![
        published("padrelay-v9.0.0", LEGACY),
        preview,
    ])));
    updates.manual();
    assert!(updates.tick());
    finish(&mut updates);
    for checked in [updates, fresh(dir.path())] {
        assert!(checked.available().is_none());
        assert!(checked.packages().is_empty());
        assert_eq!(
            checked.summary(),
            no_new_release(env!("CARGO_PKG_VERSION_PRE"))
        );
    }
}

#[test]
fn manual_error_withdraw_and_daily_timer() {
    ahead_of_package();
    let dir = tempfile::tempdir().unwrap();
    let mut updates = fresh(dir.path());
    let tag = "padrelay-next-9.0.0";
    updates.set_feed(Ok(list(vec![published(tag, host_files().unwrap()[0])])));
    assert!(!updates.tick());
    assert_eq!(updates.spawns(), 0);

    let start = Instant::now();
    updates.manual();
    assert!(updates.tick());
    assert!(updates.busy());
    assert_eq!(updates.summary(), "Checking for PadRelay updates.");
    finish(&mut updates);
    assert!(start.elapsed() < Duration::from_secs(2));
    assert_eq!(updates.available(), Some("9.0.0"));
    assert_eq!(updates.url(), Some(page_url(tag).as_str()));
    assert!(!updates.enabled());
    assert!(updates.schedule().contains("never"));
    assert!(updates.schedule().contains("disabled"));
    assert_eq!(updates.spawns(), 1);

    updates.set_feed(Err("offline".to_string()));
    updates.manual();
    assert!(updates.tick());
    finish(&mut updates);
    assert_eq!(updates.available(), Some("9.0.0"));
    assert!(updates.summary().contains("9.0.0"));
    let reloaded = Updates::new(dir.path());
    assert_eq!(reloaded.available(), Some("9.0.0"));
    drop(reloaded);

    updates.set_feed(Ok(list(vec![])));
    updates.manual();
    assert!(updates.tick());
    finish(&mut updates);
    assert!(updates.available().is_none());
    assert!(updates.url().is_none());
    assert_eq!(
        updates.summary(),
        no_new_release(env!("CARGO_PKG_VERSION_PRE"))
    );
    assert!(Updates::new(dir.path()).available().is_none());

    updates.set_feed(Err("offline".to_string()));
    updates.manual();
    assert!(updates.tick());
    finish(&mut updates);
    assert_eq!(updates.summary(), ERR_CHECK);
    assert!(updates.available().is_none());

    updates.set_enabled(true).unwrap();
    updates.set_now(T0);
    updates.set_feed(Ok(b"[]".to_vec()));
    assert!(updates.tick());
    finish(&mut updates);
    assert_eq!(
        updates.schedule(),
        "Last automatic check   2021-01-01 00:00 UTC\nNext automatic check   2021-01-02 00:00 UTC"
    );
    let spawns = updates.spawns();
    updates.set_now(T0 + DAY - 1);
    assert!(!updates.tick());
    assert_eq!(updates.spawns(), spawns);
    let before = updates.schedule();
    updates.set_feed(Ok(list(vec![published(tag, host_files().unwrap()[0])])));
    updates.manual();
    assert!(updates.tick());
    finish(&mut updates);
    assert_eq!(updates.schedule(), before);
    assert_eq!(updates.available(), Some("9.0.0"));

    updates.set_now(T0 + DAY);
    updates.set_feed(Ok(b"[]".to_vec()));
    assert!(updates.tick());
    finish(&mut updates);
    assert!(updates.available().is_none());
    assert!(updates.schedule().contains("2021-01-02 00:00 UTC"));
    assert!(updates.schedule().contains("2021-01-03 00:00 UTC"));
}

#[test]
fn one_worker_and_a_manual_recheck() {
    ahead_of_package();
    let dir = tempfile::tempdir().unwrap();
    let hold = Hold(Arc::new(AtomicBool::new(false)));
    let mut updates = fresh(dir.path());
    updates.set_enabled(true).unwrap();
    updates.set_gate(Arc::clone(&hold.0));
    updates.set_feed(Ok(list(vec![published(
        "padrelay-next-9.0.0",
        host_files().unwrap()[0],
    )])));
    assert!(updates.tick());
    assert!(updates.busy());
    assert_eq!(updates.spawns(), 1);
    assert!(!updates.tick());
    assert_eq!(updates.spawns(), 1);
    updates.manual();
    assert!(!updates.tick());
    assert_eq!(updates.spawns(), 1);
    updates.set_feed(Ok(list(vec![])));
    hold.0.store(true, Ordering::SeqCst);
    finish(&mut updates);
    assert_eq!(updates.spawns(), 2);
    assert!(updates.available().is_none());
    assert!(!updates.busy());
}

#[test]
fn clock_step_back_is_due() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join(STORE_NAME),
        r#"{"enabled":true,"last":1609459700}"#,
    )
    .unwrap();
    let mut updates = fresh(dir.path());
    updates.set_feed(Ok(b"[]".to_vec()));
    assert!(updates.tick());
    assert_eq!(updates.spawns(), 1);
    finish(&mut updates);
    assert_eq!(
        updates.summary(),
        no_new_release(env!("CARGO_PKG_VERSION_PRE"))
    );
}

#[test]
fn first_check_can_opt_in_before_saving_any_profile() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("PadRelay-Next");
    let mut updates = Updates::new(&directory);
    assert!(!updates.tick());
    assert!(!directory.exists());
    updates.set_enabled(true).unwrap();
    assert!(Updates::new(&directory).enabled());
    assert!(!directory.join("preferences.json").exists());
    let real = root.path().join("other-settings");
    fs::hard_link(directory.join(STORE_NAME), &real).unwrap();
    let mut redirected = Updates::new(&directory);
    assert!(!redirected.enabled());
    assert!(redirected.set_enabled(true).is_err());
    assert_eq!(
        fs::read(&real).unwrap(),
        fs::read(directory.join(STORE_NAME)).unwrap()
    );
}

#[test]
fn experimental_signin_release_is_manual_and_can_upgrade_to_stable() {
    let tag = "padrelay-next-v2.0.8-experimental.1";
    let current = "2.0.8-experimental.1";
    for names in [WINDOWS_FILES, LINUX_FILES] {
        let preview = release(tag, false, true, files(tag, names[0]));
        let feed = list(vec![preview, published("padrelay-next-v2.0.7", names[0])]);
        assert!(offer(&feed, "2.0.7", names).is_none());
        assert_eq!(offer(&feed, "2.0.6", names).unwrap().version, "2.0.7");
        assert!(offer(&feed, current, names).is_none());
        // Even a mislabelled GitHub release cannot put a preview on stable.
        assert!(offer(&list(vec![published(tag, names[0])]), "2.0.7", names).is_none());
        let stable = list(vec![published("padrelay-next-v2.0.8", names[0])]);
        assert_eq!(offer(&stable, current, names).unwrap().version, "2.0.8");
    }
}

#[test]
fn upgrade_feed_offers_2_0_10_to_earlier_2_0_releases() {
    let tag = "padrelay-next-v2.0.10";
    for names in [WINDOWS_FILES, LINUX_FILES] {
        let preview = "padrelay-next-v2.0.8-experimental.1";
        let body = list(vec![
            release(preview, false, true, files(preview, names[0])),
            published("padrelay-next-v2.0.9", names[0]),
            published(tag, names[0]),
        ]);
        for current in [
            "2.0.9",
            "2.0.8",
            "2.0.8-experimental.1",
            "2.0.7",
            "2.0.6",
            "2.0.5",
            "2.0.4",
            "2.0.3",
            "2.0.2",
            "2.0.1",
            "2.0.0",
            "2.0.0-rc.1",
            "2.0.0-rc.2",
        ] {
            let found = offer(&body, current, names).expect(current);
            assert_eq!(found.version, "2.0.10");
            assert_eq!(found.tag, tag);
            assert_eq!(found.page, page_url(tag));
        }
        assert!(offer(&body, "2.0.10", names).is_none());
    }
}

#[test]
fn release_notes_show_only_what_is_new_as_plain_text() {
    let body = "Intro **bold**.\r\n\r\n## Download PadRelay 9.0.0\r\n\r\n| System | Download |\r\n| --- | --- |\r\n\r\n## New in 9.0.0\r\n\r\n### Quiet updates\r\n\r\nSetup **closes** PadRelay and `reopens` it. See [the guide](https://example.invalid/x).\r\n\r\n- **First** point\r\n* Second\u{7} point\r\n\r\n\r\n## Start playing\r\n\r\n1. Install.";
    assert_eq!(
        release_notes(body),
        "Quiet updates\n\nSetup closes PadRelay and reopens it. See the guide.\n\n•  First point\n•  Second point"
    );
    assert_eq!(release_notes("No sections at all."), "");
    let long = format!("## New in 9.0.0\n{}", "word ".repeat(1_000));
    let notes = release_notes(&long);
    assert!(notes.ends_with(" …") && notes.chars().count() <= MAX_NOTES + 2);

    let mut item = published("padrelay-next-v9.0.0", EXE);
    item["body"] = serde_json::Value::String(body.to_owned());
    let found = offer(&list(vec![item]), "2.0.4", WINDOWS_FILES).unwrap();
    assert!(found.notes.starts_with("Quiet updates"));
}

/// Assets that also carry the size and digest a download needs.
fn sized(tag: &str, name: &str) -> Vec<serde_json::Value> {
    let mut assets = files(tag, name);
    for (asset, size) in assets.iter_mut().zip([4096, 90]) {
        asset["size"] = serde_json::json!(size);
        asset["digest"] = serde_json::json!(format!("sha256:{}", "a".repeat(64)));
    }
    assets
}

#[test]
fn only_the_running_release_offers_its_own_setup_again() {
    let mine = |tag: &str| release(tag, false, false, sized(tag, EXE));
    let own = |tag: &str| Package::parse(&sized(tag, EXE), tag, EXE).unwrap().own();
    let body = list(vec![
        mine("padrelay-next-v9.0.0"),
        mine("padrelay-next-v2.0.6"),
        mine("padrelay-next-v2.0.5"),
    ]);
    let found = own_release(&body, "2.0.6", EXE).unwrap().unwrap();
    assert_eq!(found, own("padrelay-next-v2.0.6"));
    assert_ne!(
        found,
        Package::parse(
            &sized("padrelay-next-v2.0.6", EXE),
            "padrelay-next-v2.0.6",
            EXE
        )
        .unwrap(),
        "an update is never mistaken for the running version's own Setup"
    );
    assert_eq!(
        own_release(&list(vec![mine("padrelay-next-2.0.6")]), "2.0.6", EXE).unwrap(),
        Some(own("padrelay-next-2.0.6"))
    );
    let tag = "padrelay-next-v2.0.6";
    let mut checksumless = sized(tag, EXE);
    checksumless.pop();
    for (item, current) in [
        (release(tag, true, false, sized(tag, EXE)), "2.0.6"),
        (release(tag, false, true, sized(tag, EXE)), "2.0.6"),
        (release(tag, false, false, checksumless), "2.0.6"),
        (release(tag, false, false, sized(tag, LEGACY)), "2.0.6"),
        (mine("padrelay-v2.0.6"), "2.0.6"),
        (mine(tag), "2.0.6-rc.1"),
        (mine(tag), "2.0.5"),
        (mine(tag), "not a version"),
    ] {
        assert!(
            own_release(&list(vec![item]), current, EXE)
                .unwrap()
                .is_none()
        );
    }
    assert!(own_release(b"{}", "2.0.6", EXE).is_err());
    assert!(own_release(&vec![b' '; MAX_BODY + 1], "2.0.6", EXE).is_err());
}
