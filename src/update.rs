//! Updates: Tonearm looks for a newer release, downloads it, checks its signature, and puts it
//! in place of the running copy as the app quits.
//!
//! Releases are published to a public GitHub repository (the code's own is private), which the
//! app asks without signing in. A release carries, for each system, the app and a minisign
//! signature of it, made in CI with a key only CI holds; the app has the public half built in
//! and takes nothing that key didn't sign. The signature's trusted comment names the version and
//! the file, so an older signed release can't pass for a newer one.
//!
//! The new copy is unpacked beside the running one, on the same disk, so putting it in place is
//! two renames: quick enough for the app's last moments, and undone when the second fails.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

/// Where the newest release is listed, in the order asked: GitHub's API for the releases
/// repository in the Perorbis organization, then where it was before the move, so copies keep
/// updating on either side of it (a repository that isn't there answers 404). A feed answers
/// with the release's version (`tag_name`), page (`html_url`) and files (`assets`, each a
/// `name` and `browser_download_url`); a feed hosted elsewhere only needs those fields.
pub const FEEDS: &[&str] = &[
    "https://api.github.com/repos/Perorbis/tonearm-releases/releases/latest",
    "https://api.github.com/repos/antonb64/tonearm-releases/releases/latest",
];

/// The public half of the key CI signs releases with (minisign).
pub const PUBLIC_KEY: &str = "RWT4q6gjKtNWLJNAwd3mjnewXMiN2D8i4wWimP620sOUu0p5l1Zkw/0I";

/// This copy's version.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// The largest download taken, in bytes.
const MAX_BYTES: u64 = 300 << 20;

/// Where to look for updates, when this copy looks at all. The packaging scripts build with
/// `TONEARM_UPDATES` set; a development build leaves it out, so `cargo run` never replaces
/// itself. `TONEARM_UPDATE_FEED` turns updates on in any build, against another feed, to try them.
pub fn feed() -> Option<Vec<String>> {
    if let Ok(url) = std::env::var("TONEARM_UPDATE_FEED")
        && !url.is_empty()
    {
        return Some(vec![url]);
    }
    option_env!("TONEARM_UPDATES").map(|_| FEEDS.iter().map(|f| f.to_string()).collect())
}

/// A release newer than this copy.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// "0.4.0".
    pub version: String,
    /// The release's page, for downloading by hand.
    pub page: String,
    /// The download for this system, when the release has one.
    pub file: Option<Download>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Download {
    pub name: String,
    pub url: String,
    /// Where its minisign signature is.
    pub signature: String,
}

/// This system's download of `version`, as CI names it: the app bundle zipped on macOS, the
/// executable itself on Windows. Linux has no releases; the name is there to try updates on.
pub fn file_name(version: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("Tonearm-{version}-macos.zip")
    } else if cfg!(target_os = "windows") {
        format!("Tonearm-{version}-windows-x64.exe")
    } else {
        format!("Tonearm-{version}-linux-x64")
    }
}

/// What a signature's trusted comment says for `version`'s file `name`.
pub fn signed_comment(version: &str, name: &str) -> String {
    format!("tonearm {version} {name}")
}

#[derive(Deserialize)]
struct Feed {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// The release a feed answers with: none for a draft, a pre-release or a tag that isn't a
/// version.
pub fn parse(json: &[u8]) -> Result<Option<Release>, String> {
    let feed: Feed = serde_json::from_slice(json).map_err(|e| format!("unexpected answer from the update server: {e}"))?;
    if feed.draft || feed.prerelease {
        return Ok(None);
    }
    let version = feed.tag_name.trim().trim_start_matches('v').to_string();
    if numbers(&version).is_none() {
        return Ok(None);
    }
    let name = file_name(&version);
    let url = |n: &str| feed.assets.iter().find(|a| a.name == n).map(|a| a.browser_download_url.clone());
    let file = match (url(&name), url(&format!("{name}.minisig"))) {
        (Some(url), Some(signature)) => Some(Download { name, url, signature }),
        _ => None,
    };
    Ok(Some(Release { version, page: feed.html_url, file }))
}

/// "0.4.1" as numbers; a pre-release ("0.4.0-beta.1") or anything else isn't a version.
fn numbers(v: &str) -> Option<[u64; 3]> {
    let mut out = [0; 3];
    let mut parts = v.split('.');
    for n in &mut out {
        match parts.next() {
            Some(p) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => *n = p.parse().ok()?,
            Some(_) => return None,
            None => break,
        }
    }
    parts.next().is_none().then_some(out).filter(|_| !v.is_empty())
}

pub fn is_newer(version: &str, than: &str) -> bool {
    matches!((numbers(version), numbers(than)), (Some(a), Some(b)) if a > b)
}

fn agent() -> ureq::Agent {
    crate::subsonic::agent(Duration::from_secs(30))
}

/// Asks for `url`: its answer when that's a 200, none for a 404.
fn get(agent: &ureq::Agent, url: &str) -> Result<Option<ureq::http::Response<ureq::Body>>, String> {
    let resp = agent.get(url).header("Accept", "application/vnd.github+json").call().map_err(|e| e.to_string())?;
    match resp.status().as_u16() {
        200 => Ok(Some(resp)),
        404 => Ok(None),
        403 | 429 => Err("the update server asks to wait a while".into()),
        s => Err(format!("the update server answered {s}")),
    }
}

fn found(r: Option<ureq::http::Response<ureq::Body>>) -> Result<ureq::http::Response<ureq::Body>, String> {
    r.ok_or_else(|| "the update server doesn't have the download".to_string())
}

/// The newest release, when it's newer than this copy, from the first feed that has one. A feed
/// with no release yet, or a repository that isn't there, answers 404, and the next is asked;
/// when none answers, the first failure is the answer.
pub fn check(feeds: &[String]) -> Result<Option<Release>, String> {
    let agent = agent();
    let mut failed = None;
    for feed in feeds {
        match get(&agent, feed) {
            Ok(Some(mut resp)) => {
                let body = resp.body_mut().with_config().limit(1 << 20).read_to_vec().map_err(|e| e.to_string())?;
                return Ok(parse(&body)?.filter(|r| is_newer(&r.version, CURRENT)));
            }
            Ok(None) => {}
            Err(e) => {
                failed.get_or_insert(e);
            }
        }
    }
    failed.map_or(Ok(None), Err)
}

/// Downloads `release`'s file and checks its signature; `progress` hears the bytes so far and
/// the size, when the server says it.
pub fn download(release: &Release, file: &Download, mut progress: impl FnMut(u64, Option<u64>)) -> Result<Vec<u8>, String> {
    let agent = agent();
    let signature = found(get(&agent, &file.signature)?)?.body_mut().with_config().limit(4096).read_to_string().map_err(|e| e.to_string())?;
    let mut resp = found(get(&agent, &file.url)?)?;
    let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    if total.is_some_and(|t| t > MAX_BYTES) {
        return Err("the download is too big".into());
    }
    let mut reader = resp.body_mut().with_config().limit(MAX_BYTES).reader();
    let mut bytes = Vec::with_capacity(total.unwrap_or(0) as usize);
    let mut buf = vec![0; 256 << 10];
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
        progress(bytes.len() as u64, total);
    }
    verify(&bytes, &signature, &signed_comment(&release.version, &file.name), PUBLIC_KEY)?;
    Ok(bytes)
}

/// Checks that `key` signed `bytes`, with `comment` as the signature's trusted comment.
pub fn verify(bytes: &[u8], signature: &str, comment: &str, key: &str) -> Result<(), String> {
    let key = minisign_verify::PublicKey::from_base64(key).map_err(|e| format!("the update key is unreadable: {e}"))?;
    let sig = minisign_verify::Signature::decode(signature).map_err(|_| "the download's signature is unreadable".to_string())?;
    key.verify(bytes, &sig, false).map_err(|_| "the download isn't signed by Tonearm's release key".to_string())?;
    if sig.trusted_comment().trim() != comment {
        return Err("the download's signature is for another file".into());
    }
    Ok(())
}

/// The copy that runs, as an update replaces it.
#[derive(Clone, Debug, PartialEq)]
pub enum Install {
    /// macOS: the app bundle.
    Bundle(PathBuf),
    /// Windows (and Linux, to try updates on): the executable.
    Exe(PathBuf),
}

/// Why this copy can't replace itself; the release page has the new one.
#[derive(Clone, Debug, PartialEq)]
pub enum Blocked {
    /// macOS runs an app opened from Downloads without moving it from a read-only copy.
    Translocated,
    /// Not the packaged app (a development build run from its build folder).
    NotPackaged,
    /// The folder the app is in can't be written to.
    ReadOnly(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    Blocked(Blocked),
    Failed(String),
}

impl From<String> for Error {
    fn from(e: String) -> Error {
        Error::Failed(e)
    }
}

/// The folder an update unpacks into, beside the app bundle.
const STAGE_PREFIX: &str = ".tonearm-update-";

impl Install {
    pub fn here() -> Result<Install, Blocked> {
        let exe = std::env::current_exe().map_err(|_| Blocked::NotPackaged)?;
        Install::at(&exe, cfg!(target_os = "macos"))
    }

    /// The copy `exe` belongs to (on macOS, its bundle's).
    fn at(exe: &Path, mac: bool) -> Result<Install, Blocked> {
        if !mac {
            return Ok(Install::Exe(exe.to_path_buf()));
        }
        if exe.components().any(|c| c.as_os_str() == "AppTranslocation") {
            return Err(Blocked::Translocated);
        }
        exe.parent()
            .filter(|p| p.ends_with("Contents/MacOS"))
            .and_then(|p| p.parent()?.parent())
            .filter(|b| b.extension().is_some_and(|e| e == "app"))
            .map(|b| Install::Bundle(b.to_path_buf()))
            .ok_or(Blocked::NotPackaged)
    }

    fn path(&self) -> &Path {
        match self {
            Install::Bundle(p) | Install::Exe(p) => p,
        }
    }

    fn folder(&self) -> &Path {
        self.path().parent().unwrap_or(Path::new("."))
    }

    /// Unpacks `version`, downloaded as `bytes`, beside this copy, to go in place at the quit.
    pub fn stage(&self, version: &str, bytes: &[u8]) -> Result<Staged, Error> {
        let denied = |e: std::io::Error| match e.kind() {
            std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem => Error::Blocked(Blocked::ReadOnly(self.folder().to_path_buf())),
            _ => Error::Failed(e.to_string()),
        };
        let new = match self {
            Install::Bundle(app) => {
                let dir = self.folder().join(format!("{STAGE_PREFIX}{version}"));
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir(&dir).map_err(denied)?;
                let unpacked = unzip_bundle(bytes, &dir, app);
                if unpacked.is_err() {
                    let _ = std::fs::remove_dir_all(&dir);
                }
                unpacked?
            }
            Install::Exe(exe) => {
                let new = sibling(exe, ".new");
                std::fs::write(&new, bytes).map_err(denied)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
                }
                new
            }
        };
        Ok(Staged { version: version.to_string(), install: self.clone(), new })
    }

    /// Clears what an earlier update left: the copy it replaced, or one never put in place.
    pub fn clean(&self) {
        match self {
            Install::Bundle(_) => {
                let Ok(entries) = std::fs::read_dir(self.folder()) else { return };
                for e in entries.flatten() {
                    if e.file_name().to_string_lossy().starts_with(STAGE_PREFIX) {
                        let _ = std::fs::remove_dir_all(e.path());
                    }
                }
            }
            Install::Exe(exe) => {
                let _ = std::fs::remove_file(sibling(exe, ".old"));
                let _ = std::fs::remove_file(sibling(exe, ".new"));
            }
        }
    }
}

/// macOS: unpacks the zipped bundle with `ditto`, as the Finder would, into `dir`.
fn unzip_bundle(bytes: &[u8], dir: &Path, app: &Path) -> Result<PathBuf, Error> {
    let zip = dir.join("update.zip");
    std::fs::write(&zip, bytes).map_err(|e| e.to_string())?;
    let status = std::process::Command::new("/usr/bin/ditto").arg("-x").arg("-k").arg(&zip).arg(dir).status().map_err(|e| format!("couldn't unpack the update: {e}"))?;
    let _ = std::fs::remove_file(&zip);
    if !status.success() {
        return Err(Error::Failed("couldn't unpack the update".into()));
    }
    let new = dir.join("Tonearm.app");
    let exe = app.join("Contents/MacOS").read_dir().ok().and_then(|mut d| d.next()?.ok()).map(|e| e.file_name()).unwrap_or_else(|| "tonearm".into());
    if !new.join("Contents/MacOS").join(exe).is_file() {
        return Err(Error::Failed("the update has no Tonearm.app in it".into()));
    }
    Ok(new)
}

/// `path` with `suffix` after its name: "Tonearm.exe.new".
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// An update unpacked beside the running copy, waiting for the quit.
#[derive(Clone, Debug)]
pub struct Staged {
    pub version: String,
    install: Install,
    new: PathBuf,
}

impl Staged {
    /// Puts the new copy where the running one is; the old one is cleared at the next launch.
    pub fn apply(&self) -> Result<(), String> {
        let current = self.install.path();
        let old = match &self.install {
            Install::Bundle(_) => self.new.with_file_name("Tonearm-old.app"),
            Install::Exe(exe) => sibling(exe, ".old"),
        };
        if old.is_dir() {
            let _ = std::fs::remove_dir_all(&old);
        } else {
            let _ = std::fs::remove_file(&old);
        }
        std::fs::rename(current, &old).map_err(|e| e.to_string())?;
        if let Err(e) = std::fs::rename(&self.new, current) {
            let _ = std::fs::rename(&old, current);
            return Err(e.to_string());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A feed on this machine: `/gone` answers 404 (a repository not there), `/down` 500, and
    /// anything else a release far newer than this copy.
    fn feed_server() -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = head.split(' ').nth(1).unwrap_or("").to_string();
                let (status, body) = match path.as_str() {
                    "/gone" => ("404 Not Found", "{}".to_string()),
                    "/down" => ("500 Oops", "{}".to_string()),
                    _ => ("200 OK", r#"{"tag_name":"v999.0.0","html_url":"https://example.com/r","assets":[]}"#.to_string()),
                };
                let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        format!("http://{addr}")
    }

    #[test]
    fn asks_the_next_feed_when_one_isnt_there() {
        let url = feed_server();
        let feeds = |paths: &[&str]| paths.iter().map(|p| format!("{url}{p}")).collect::<Vec<_>>();
        // Before the move: the Perorbis repository isn't there yet, the old one answers.
        assert_eq!(check(&feeds(&["/gone", "/old"])).unwrap().unwrap().version, "999.0.0");
        // After it: the first answers.
        assert_eq!(check(&feeds(&["/new", "/gone"])).unwrap().unwrap().version, "999.0.0");
        // One failing doesn't stop the other answering.
        assert!(check(&feeds(&["/down", "/old"])).unwrap().is_some());
        // Nowhere to be found is no update; a failure with nothing else is the failure.
        assert_eq!(check(&feeds(&["/gone", "/gone"])), Ok(None));
        assert!(check(&feeds(&["/down", "/gone"])).is_err());
        assert!(FEEDS[0].contains("/Perorbis/tonearm-releases/") && FEEDS[1].contains("/antonb64/tonearm-releases/"));
    }

    /// A key made for these tests alone, and its signature of `PAYLOAD` with the trusted comment
    /// "tonearm 0.4.0 Tonearm-0.4.0-macos.zip".
    const TEST_KEY: &str = "RWQlkEyVpLnJvnuEXrPq5m7sBi8PmPryAzwilWcXNCYJ/7ThIudzyJgh";
    const PAYLOAD: &[u8] = b"the new tonearm";
    const SIGNATURE: &str = "untrusted comment: signature from minisign secret key
RUQlkEyVpLnJvk8nvFAL0gWmHwUOA9aW2iPkPhwwxtXKyqGpvVYgs8Frm8SSVcQsSqIUM1EphNov1vkR7DAU8I/h6vNZHq6JFQw=
trusted comment: tonearm 0.4.0 Tonearm-0.4.0-macos.zip
vPzt28+EaUXH+1hTMfJG8G0LGqx1rCj03mTqHQjxUMBES0JfCziJhTnTdowcOakz5pFE86IV9dlKoAKBVvlHDw==
";

    #[test]
    fn takes_only_what_the_key_signed_for_that_file() {
        let comment = "tonearm 0.4.0 Tonearm-0.4.0-macos.zip";
        assert_eq!(verify(PAYLOAD, SIGNATURE, comment, TEST_KEY), Ok(()));
        assert!(verify(b"something else", SIGNATURE, comment, TEST_KEY).is_err(), "changed bytes");
        assert!(verify(PAYLOAD, SIGNATURE, "tonearm 0.5.0 Tonearm-0.5.0-macos.zip", TEST_KEY).is_err(), "an old release passed off as a new one");
        assert!(verify(PAYLOAD, SIGNATURE, comment, PUBLIC_KEY).is_err(), "another key");
        assert!(verify(PAYLOAD, "not a signature", comment, TEST_KEY).is_err());
        assert!(minisign_verify::PublicKey::from_base64(PUBLIC_KEY).is_ok(), "the release key reads");
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.4.0", "0.3.0"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1", "0.9"));
        assert!(!is_newer("0.3.0", "0.3.0"));
        assert!(!is_newer("0.2.9", "0.3.0"));
        assert!(!is_newer("0.4.0-beta.1", "0.3.0"));
        assert!(!is_newer("0.4.0.1", "0.3.0"));
        assert!(!is_newer("", "0.3.0"));
        assert!(!is_newer("0..4", "0.3.0"));
    }

    #[test]
    fn reads_a_release_and_its_file_for_this_system() {
        let name = file_name("0.4.0");
        let json = format!(
            r#"{{"tag_name": "v0.4.0", "html_url": "https://example.com/r/v0.4.0", "draft": false, "prerelease": false, "assets": [
                {{"name": "{name}", "browser_download_url": "https://example.com/f"}},
                {{"name": "{name}.minisig", "browser_download_url": "https://example.com/f.minisig"}},
                {{"name": "Tonearm-0.4.0-other.zip", "browser_download_url": "https://example.com/o"}}]}}"#
        );
        let r = parse(json.as_bytes()).unwrap().unwrap();
        assert_eq!(r.version, "0.4.0");
        assert_eq!(r.page, "https://example.com/r/v0.4.0");
        assert_eq!(r.file, Some(Download { name, url: "https://example.com/f".into(), signature: "https://example.com/f.minisig".into() }));

        // Unsigned, it's not offered.
        let unsigned = json.replace(".minisig", ".sig");
        assert_eq!(parse(unsigned.as_bytes()).unwrap().unwrap().file, None);
        for skipped in [r#""prerelease": true"#, r#""draft": true"#] {
            let j = json.replace(&skipped.replace("true", "false"), skipped);
            assert_eq!(parse(j.as_bytes()).unwrap(), None, "{skipped}");
        }
        assert_eq!(parse(br#"{"tag_name": "nightly"}"#).unwrap(), None);
        assert!(parse(b"<html>").is_err());
    }

    #[test]
    fn finds_the_bundle_an_app_runs_from() {
        let bundle = Path::new("/Applications/Tonearm.app");
        assert_eq!(Install::at(&bundle.join("Contents/MacOS/tonearm"), true), Ok(Install::Bundle(bundle.into())));
        assert_eq!(Install::at(Path::new("/private/var/folders/x/AppTranslocation/1234/d/Tonearm.app/Contents/MacOS/tonearm"), true), Err(Blocked::Translocated));
        assert_eq!(Install::at(Path::new("/Users/me/tonearm/target/release/tonearm"), true), Err(Blocked::NotPackaged));
        let exe = Path::new("C:/Apps/Tonearm.exe");
        assert_eq!(Install::at(exe, false), Ok(Install::Exe(exe.into())));
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tonearm-update-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn replaces_the_executable_and_clears_the_old_one_later() {
        let dir = scratch("exe");
        let exe = dir.join("Tonearm.exe");
        std::fs::write(&exe, "old").unwrap();
        let install = Install::Exe(exe.clone());
        let staged = install.stage("0.4.0", b"new").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"old", "nothing changes before the quit");
        staged.apply().unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(dir.join("Tonearm.exe.old")).unwrap(), b"old");
        install.clean();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "only the app is left");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn swaps_the_bundle_and_puts_it_back_when_that_fails() {
        let dir = scratch("bundle");
        let app = dir.join("Tonearm.app");
        std::fs::create_dir_all(app.join("Contents")).unwrap();
        std::fs::write(app.join("Contents/version"), "old").unwrap();
        // As `stage` leaves it once `ditto` has unpacked the download.
        let stage = dir.join(format!("{STAGE_PREFIX}0.4.0"));
        let new = stage.join("Tonearm.app");
        std::fs::create_dir_all(new.join("Contents")).unwrap();
        std::fs::write(new.join("Contents/version"), "new").unwrap();
        let install = Install::Bundle(app.clone());
        let staged = Staged { version: "0.4.0".into(), install: install.clone(), new: new.clone() };

        // The new copy went missing: the old one stays where it was.
        let lost = Staged { new: stage.join("Missing.app"), ..staged.clone() };
        assert!(lost.apply().is_err());
        assert_eq!(std::fs::read_to_string(app.join("Contents/version")).unwrap(), "old");

        staged.apply().unwrap();
        assert_eq!(std::fs::read_to_string(app.join("Contents/version")).unwrap(), "new");
        install.clean();
        assert!(!stage.exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_it_cant_write_to_blocks_the_update() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("readonly");
        let exe = dir.join("tonearm");
        std::fs::write(&exe, "old").unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        // Root writes anywhere: then there's nothing to see.
        let root = std::fs::write(dir.join("probe"), "").is_ok();
        let r = Install::Exe(exe).stage("0.4.0", b"new");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        if !root {
            assert_eq!(r.unwrap_err(), Error::Blocked(Blocked::ReadOnly(dir.clone())));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
