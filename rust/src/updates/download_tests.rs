use super::super::{RELEASES, notice_from_tag, own_release};
use super::*;
use crate::updates::transport::Fetch;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::fs;
use std::io::Cursor;

const TAG: &str = "padrelay-next-v9.0.0";
struct Fixture {
    release: Value,
    data: Vec<u8>,
    checksum: Vec<u8>,
    calls: RefCell<Vec<String>>,
}

fn name() -> &'static str {
    host_files().unwrap()[0]
}

fn asset(name: &str, data: &[u8]) -> Value {
    json!({"name":name,"size":data.len(),"digest":format!("sha256:{:x}",Sha256::digest(data)),
           "state":"uploaded","browser_download_url":download_url(TAG,name)})
}

impl Fixture {
    fn new(data: Vec<u8>, checksum: Option<Vec<u8>>) -> Self {
        let checksum = checksum
            .unwrap_or_else(|| format!("{:x}  {}\n", Sha256::digest(&data), name()).into_bytes());
        let release = json!([{"tag_name":TAG,"draft":false,"prerelease":false,
            "assets":[asset(name(),&data),asset(&format!("{}.sha256",name()),&checksum)]}]);
        Self {
            release,
            data,
            checksum,
            calls: RefCell::default(),
        }
    }

    fn package(&self) -> Option<Package> {
        select(
            &serde_json::to_vec(&self.release).unwrap(),
            env!("CARGO_PKG_VERSION"),
            host_files().unwrap(),
        )
        .unwrap()?
        .packages
        .pop()
    }
}
impl Fetch for Fixture {
    fn fetch(
        &self,
        url: &str,
        _: u64,
        consume: &mut dyn FnMut(&mut dyn Read) -> Result<(), String>,
    ) -> Result<(), String> {
        self.calls.borrow_mut().push(url.to_owned());
        if url == RELEASES {
            consume(&mut Cursor::new(serde_json::to_vec(&self.release).unwrap()))
        } else if url == download_url(TAG, name()) {
            consume(&mut Cursor::new(&self.data))
        } else if url == download_url(TAG, &format!("{}.sha256", name()))
            || url == download_url(TAG, super::super::SUMS)
        {
            consume(&mut Cursor::new(&self.checksum))
        } else {
            panic!("unexpected URL {url}")
        }
    }
}

fn sample() -> Fixture {
    Fixture::new((0..201_000).map(|i| (i % 251) as u8).collect(), None)
}

#[test]
fn release_name_alone_never_authorizes_downloading() {
    for (key, bad) in [
        ("size", json!(0)),
        ("size", json!(999_000_000)),
        ("size", json!("8")),
        ("state", json!(null)),
        ("digest", json!("md5:abcd")),
        ("digest", json!(format!("sha256:{}", "g".repeat(64)))),
    ] {
        for i in [0usize, 1] {
            let mut f = sample();
            f.release[0]["assets"][i][key] = bad.clone();
            assert_eq!(f.package(), None);
        }
    }
    let mut f = sample();
    let entry = f.release[0]["assets"][0].clone();
    f.release[0]["assets"].as_array_mut().unwrap().push(entry);
    assert_eq!(f.package(), None);
    assert!(notice_from_tag(TAG).unwrap().packages.is_empty());
}

#[test]
fn streamed_download_is_atomic_then_checked_again() {
    let f = sample();
    let package = f.package().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let progress = Progress::default();
    let file = package.save(&f, dir.path(), &progress).unwrap();
    let path = dir.path().join(name());
    assert_eq!(fs::read(&path).unwrap(), f.data);
    assert_eq!(progress.bytes(), f.data.len() as u64);
    assert_eq!(f.calls.borrow().len(), 3);
    assert!(file.checked_path().is_none());
    assert!(package.save(&f, dir.path(), &progress).is_err());
    let checked = package.review(&f, file.path.clone(), &progress).unwrap();
    assert!(checked.checked_path().is_some());
    assert_eq!(f.calls.borrow().last().unwrap(), RELEASES);
    #[cfg(windows)]
    {
        let zone = fs::read_to_string(format!("{}:Zone.Identifier", path.display())).unwrap();
        assert!(zone.contains("ZoneId=3"));
        assert!(fs::write(&path, b"locked").is_err());
    }
    drop(checked);
    fs::write(&path, vec![1; f.data.len()]).unwrap();
    assert!(package.review(&f, path, &progress).is_err());
}

#[test]
fn withdrawal_replacement_or_corruption_never_gets_offered() {
    let dir = tempfile::tempdir().unwrap();
    let package = sample().package().unwrap();
    for scenario in 0..=5 {
        let mut f = sample();
        let progress = Progress::default();
        match scenario {
            0 => f.release = json!([]),
            1 => f.release[0]["assets"][0]["digest"] = json!(format!("sha256:{}", "b".repeat(64))),
            2 => f.data[188_883] ^= 1,
            3 => f.data.truncate(500),
            4 => f.data.push(1),
            _ => progress.cancel(),
        }
        assert!(package.save(&f, dir.path(), &progress).is_err());
        if scenario < 2 {
            assert_eq!(f.calls.borrow().len(), 1);
        }
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }
    let mut f = sample();
    let file = package.save(&f, dir.path(), &Progress::default()).unwrap();
    f.release = json!([]);
    assert!(package.review(&f, file.path, &Progress::default()).is_err());
}

#[test]
fn malformed_or_changed_sidecar_stops_before_payload() {
    let dir = tempfile::tempdir().unwrap();
    let data = b"fixture".to_vec();
    let hash = format!("{:x}", Sha256::digest(&data));
    for bad in [
        format!("{hash}  wrong.bin\n"),
        format!("{hash}  {}\n{hash}  {}\n", name(), name()),
        format!("{}  {}\n", "a".repeat(64), name()),
        format!("{hash}  ../{}\n", name()),
    ] {
        let f = Fixture::new(data.clone(), Some(bad.into_bytes()));
        assert!(
            f.package()
                .unwrap()
                .save(&f, dir.path(), &Progress::default())
                .is_err()
        );
        assert_eq!(f.calls.borrow().len(), 2);
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }
}

#[test]
fn changed_file_identity_is_rejected_even_with_identical_content() {
    let f = sample();
    let package = f.package().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let progress = Progress::default();
    let file = package.save(&f, dir.path(), &progress).unwrap();
    fs::hard_link(&file.path, dir.path().join("other")).unwrap();
    assert!(package.review(&f, file.path, &progress).is_err());
}

// Exercise GitHub's real release redirect and checksum format on demand
// without needing to publish a Next build or write any installer to disk.
#[test]
#[ignore = "contacts the public GitHub API and streams a published PadRelay package"]
fn public_asset_stream() {
    let (tag, name) = if cfg!(windows) {
        ("padrelay-v1.2.0", "PadRelay-Setup-x64.exe")
    } else {
        ("linux-v0.3.0", "PadRelay-linux-x86_64.deb")
    };
    let io = Progress::default();
    let list = feed(&io).unwrap();
    let entries: Vec<Value> = serde_json::from_slice(&list).unwrap();
    let assets = entries.iter().find(|v| v["tag_name"] == tag).unwrap()["assets"]
        .as_array()
        .unwrap();
    let package = Package::parse(assets, tag, name).unwrap();
    package.check_sidecar(&io, &io).unwrap();
    io.fetch(
        &download_url(tag, name),
        package.size_bytes(),
        &mut |input| package.installer.verify(input, &mut std::io::sink(), &io),
    )
    .unwrap();
    assert_eq!(io.bytes(), package.size_bytes());
}

#[test]
fn combined_manifest_requires_one_unambiguous_matching_entry() {
    use super::super::SUMS;
    let mut f = sample();
    let digest = format!("{:x}", Sha256::digest(&f.data));
    let hash = format!("{digest}  {}\r\n", name());
    for (body, accept) in [
        (format!("{digest}  other.zip\r\n{hash}"), true),
        (format!("{hash}{hash}"), false),
        (format!("{digest}  other.zip\n"), false),
        (
            format!("{hash}{digest}  {}\n", name().to_uppercase()),
            false,
        ),
        (format!("{hash}{digest}  ../unrelated.zip\n"), false),
    ] {
        f.checksum = body.into_bytes();
        f.release[0]["assets"][1] = asset(SUMS, &f.checksum);
        let p = f.package().unwrap();
        assert_eq!(p.check_sidecar(&f, &Progress::default()).is_ok(), accept);
    }
}

#[test]
fn cancel_during_streaming_removes_the_partial_file() {
    struct Halt<'a>(&'a Fixture, &'a Progress);
    struct Pausing<'a>(&'a [u8], &'a Progress);
    impl Read for Pausing<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.0.len() < 201_000 {
                self.1.cancel();
            }
            self.0.read(buf)
        }
    }
    impl Fetch for Halt<'_> {
        fn fetch(
            &self,
            url: &str,
            limit: u64,
            consume: &mut dyn FnMut(&mut dyn Read) -> Result<(), String>,
        ) -> Result<(), String> {
            if url == download_url(TAG, name()) {
                consume(&mut Pausing(&self.0.data, self.1))
            } else {
                self.0.fetch(url, limit, consume)
            }
        }
    }
    let f = sample();
    let p = f.package().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let progress = Progress::default();
    let result = p.save(&Halt(&f, &progress), dir.path(), &progress);
    assert!(matches!(result,Err(s) if s.contains("canceled")));
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
}

#[test]
fn the_running_version_downloads_its_own_setup_and_checks_it_again() {
    let version = env!("CARGO_PKG_VERSION");
    let tag = format!("padrelay-next-v{version}");
    let data: Vec<u8> = (0..90_000).map(|i| (i % 241) as u8).collect();
    let sum = format!("{:x}  {}\n", Sha256::digest(&data), name()).into_bytes();
    let file = |name: &str, bytes: &[u8]| {
        json!({"name":name,"size":bytes.len(),"digest":format!("sha256:{:x}",Sha256::digest(bytes)),
               "state":"uploaded","browser_download_url":download_url(&tag,name)})
    };
    let mut f = Fixture::new(data.clone(), Some(sum.clone()));
    f.release = json!([{"tag_name":tag,"draft":false,"prerelease":false,
        "assets":[file(name(),&data),file(&format!("{}.sha256",name()),&sum)]}]);
    let list = serde_json::to_vec(&f.release).unwrap();
    let Some(package) = own_release(&list, version, name()).unwrap() else {
        assert!(
            !env!("CARGO_PKG_VERSION_PRE").is_empty(),
            "a stable build has its own release"
        );
        return;
    };
    // The fixture only serves its fixed tag, so serve this one through it.
    struct Own<'a>(&'a Fixture, String);
    impl Fetch for Own<'_> {
        fn fetch(
            &self,
            url: &str,
            limit: u64,
            consume: &mut dyn FnMut(&mut dyn Read) -> Result<(), String>,
        ) -> Result<(), String> {
            self.0.fetch(&url.replace(&self.1, TAG), limit, consume)
        }
    }
    let net = Own(&f, tag.clone());
    let dir = tempfile::tempdir().unwrap();
    let progress = Progress::default();
    let saved = package.save(&net, dir.path(), &progress).unwrap();
    assert_eq!(fs::read(saved.path()).unwrap(), data);
    let checked = package.review(&net, saved.path.clone(), &progress).unwrap();
    assert!(checked.checked_path().is_some());
    drop(checked);
    // Once a newer release is the only one listed, the old Setup is withdrawn.
    f.release[0]["tag_name"] = json!("padrelay-next-v99.0.0");
    let net = Own(&f, tag);
    assert!(package.review(&net, saved.path, &progress).is_err());
}
