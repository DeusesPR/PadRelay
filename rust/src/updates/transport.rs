//! Stream the published bytes into the verifier. Curl never follows a
//! redirect on its own. We validate each Location before the next request.
use super::{PROXY_KEYS, RELEASES, curl_program, hide, user_agent};
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

const ERR: &str = "Could not download the update. Check your connection and try again.";
const INVALID: &str = "The update server returned an unexpected response.";
const CDN: &[&str] = &[
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
    "objects.githubusercontent.com",
    "objects-origin.githubusercontent.com",
];

#[derive(Default)]
pub(super) struct Progress {
    bytes: AtomicU64,
    canceled: AtomicBool,
    active: Mutex<Option<Child>>,
}

impl Progress {
    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    pub fn mark(&self, value: u64) -> Result<(), String> {
        if self.canceled.load(Ordering::Acquire) {
            return Err("Download canceled.".into());
        }
        self.bytes.store(value, Ordering::Relaxed);
        Ok(())
    }

    pub fn cancel(&self) {
        self.canceled.store(true, Ordering::Release);
        if let Some(child) = self
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            let _ = child.kill();
        }
    }
}

// The only initial URLs are the fixed GitHub API address or addresses built
// from the application repository, a validated version and a known filename.
pub(super) trait Fetch {
    fn fetch(
        &self,
        initial: &str,
        limit: u64,
        consume: &mut dyn FnMut(&mut dyn Read) -> Result<(), String>,
    ) -> Result<(), String>;
}

pub(super) fn request(
    url: &str,
    limit: u64,
    version: &str,
    compress_feed: bool,
) -> Result<Command, String> {
    let mut cmd = Command::new(curl_program().ok_or(ERR)?);
    // Allow large installers to make steady progress on slower links. The
    // release list and small checksum files use the shorter deadline.
    let package = url != RELEASES && limit > 65536;
    cmd.args([
        "-q",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--globoff",
        "--max-redirs",
        "0",
        "--retry",
        "0",
        "--noproxy",
        "*",
        "--connect-timeout",
        "20",
        "--max-time",
        if package { "900" } else { "45" },
        "--max-filesize",
        &limit.max(65536).to_string(),
        "--silent",
        "--http1.1",
        "--include",
        "--user-agent",
        &user_agent(version),
    ]);
    if package {
        cmd.args(["--speed-limit", "1024", "--speed-time", "45"]);
    }
    if url == RELEASES {
        // Negotiate compression only for JSON. Its decoded length is bounded in
        // feed(). Asset sizes and digests always cover the original bytes.
        if compress_feed {
            cmd.arg("--compressed");
        }
        cmd.args(["--header", "Accept: application/vnd.github+json"]);
    }
    cmd.args(["--", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for key in PROXY_KEYS {
        cmd.env_remove(key);
    }
    hide(&mut cmd);
    Ok(cmd)
}

pub(super) fn feed(network: &dyn Fetch) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    network.fetch(RELEASES, super::MAX_BODY as u64, &mut |reader| {
        reader
            .take(super::MAX_BODY as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|_| ERR)?;
        if data.len() > super::MAX_BODY {
            return Err(INVALID.into());
        }
        Ok(())
    })?;
    Ok(data)
}

impl Fetch for Progress {
    fn fetch(
        &self,
        initial: &str,
        limit: u64,
        consume: &mut dyn FnMut(&mut dyn Read) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut url = initial.to_string();
        let mut compress_feed = initial == RELEASES;
        for attempt in 0..=2 {
            self.mark(0)?;
            let mut cmd = request(&url, limit, env!("CARGO_PKG_VERSION"), compress_feed)?;
            let mut child = cmd.spawn().map_err(|_| ERR)?;
            let mut input = BufReader::new(child.stdout.take().ok_or(ERR)?);
            *self.active.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
            let mut empty = false;
            let outcome = self.mark(0).and_then(|_| {
                if compress_feed && input.fill_buf().is_ok_and(|bytes| bytes.is_empty()) {
                    empty = true;
                    return Err(ERR.into());
                }
                let target = headers(&mut input, initial != RELEASES && attempt < 2)?;
                if target.is_none() {
                    consume(&mut input)?;
                }
                Ok(target)
            });
            drop(input);
            let mut child = self
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .unwrap();
            if !empty && !matches!(&outcome, Ok(None)) {
                // A redirect body is never part of the package. Don't wait
                // for it or let it fill a pipe while we verify the next URL.
                let _ = child.kill();
            }
            let status = child.wait();
            // Some system curl builds reject --compressed during option
            // parsing (2) or lack the feature (4). Retry once with no encoding
            // only if the program exited before sending any HTTP response.
            if empty && matches!(status.as_ref().ok().and_then(|s| s.code()), Some(2 | 4)) {
                compress_feed = false;
                continue;
            }
            match outcome? {
                Some(next) => url = next,
                None if status.is_ok_and(|s| s.success()) => return Ok(()),
                _ => return Err(ERR.into()),
            }
        }
        Err(INVALID.into())
    }
}

fn allowed_redirect(link: &str) -> bool {
    let Some((host, path)) = link
        .strip_prefix("https://")
        .and_then(|s| s.split_once('/'))
    else {
        return false;
    };
    CDN.contains(&host)
        && !path.is_empty()
        && link.len() <= 8192
        && link
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'#' | b'\\'))
}

fn headers(input: &mut impl BufRead, redirect: bool) -> Result<Option<String>, String> {
    let mut bounded = input.take(32 * 1024);
    let mut line = String::new();
    let mut location = None;
    let mut code = None;
    loop {
        line.clear();
        bounded.read_line(&mut line).map_err(|_| INVALID)?;
        let line = line.strip_suffix("\r\n").ok_or(INVALID)?;
        if code.is_none() {
            let mut fields = line.split_ascii_whitespace();
            if !matches!(fields.next(), Some("HTTP/1.1" | "HTTP/1.0")) {
                return Err(INVALID.into());
            }
            code = Some(match fields.next() {
                Some("200") => false,
                Some("301" | "302" | "303" | "307" | "308") if redirect => true,
                Some("404" | "410") => return Err("The release was removed. Check again.".into()),
                _ => return Err(INVALID.into()),
            });
        } else if line.is_empty() {
            return match (code, location) {
                (Some(false), None) => Ok(None),
                (Some(true), Some(target)) => Ok(Some(target)),
                _ => Err(INVALID.into()),
            };
        } else {
            let (key, value) = line.split_once(':').ok_or(INVALID)?;
            if key.eq_ignore_ascii_case("Location") {
                let link = value.trim_matches([' ', '\t']);
                if location.is_some() || !allowed_redirect(link) {
                    return Err(INVALID.into());
                }
                location = Some(link.to_owned());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn transfers_only_follow_exact_github_asset_hosts() {
        let good = "https://release-assets.githubusercontent.com/github-production-release-asset/12/abc?foo=a%2Fb&bar=b";
        let mut ok = Cursor::new(format!("HTTP/1.1 302 Found\r\nlocation: {good}\r\n\r\n"));
        assert_eq!(headers(&mut ok, true).unwrap().as_deref(), Some(good));
        ok.set_position(0);
        assert!(headers(&mut ok, false).is_err());
        for link in [
            "https://github.com/other/repo",
            "file:///tmp/installer",
            "HTTP://objects.githubusercontent.com/file",
            "https://objects.githubusercontent.com.evil.example/file",
            "https://user@objects.githubusercontent.com/file",
            "https://objects.githubusercontent.com:8443/file",
            "https://objects.githubusercontent.com/file#fragment",
            "https://objects.githubusercontent.com/\\file",
            "https://objects.githubusercontent.com/\r\nlocation: https://objects.githubusercontent.com/file",
            "https://objects.githubusercontent.com/file name",
            "https://objects.githubusercontent.com/",
        ] {
            let text = format!("HTTP/1.1 302 Found\r\nLocation: {link}\r\n\r\n");
            assert!(headers(&mut Cursor::new(text), true).is_err(), "{link:?}");
        }
    }

    #[test]
    fn complete_status_and_bounded_headers_before_body() {
        for line in [
            "HTTP/1.1 404 Not Found",
            "HTTP/1.1 206 Partial Content",
            "HTTP/1.1 301",
            "HTTP/1.1 2000 OK",
            "200 OK",
            "HTTP/1.1 200 OK\r\nLocation: https://objects.githubusercontent.com/file",
        ] {
            assert!(headers(&mut Cursor::new(format!("{line}\r\n\r\n")), true).is_err());
        }
        let large = format!("HTTP/1.1 200 OK\r\nX-Pad: {}\r\n\r\n", "A".repeat(32768));
        assert!(headers(&mut Cursor::new(large), false).is_err());
        let mut stdin = Cursor::new(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nabcde");
        assert_eq!(headers(&mut stdin, false).unwrap(), None);
        assert_eq!(stdin.fill_buf().unwrap(), b"abcde");
    }
}
