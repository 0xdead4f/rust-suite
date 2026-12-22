//! Downloads RustSuite's own browser on first use, its checksum verified before anything is unpacked.

use super::embedded_browser::{delete_if_exists, temp_dir_in, under};
use crate::core::http2_client::download_client;
use crate::core::network_config::os_message;
use crate::core::{Bytes, Os, os};
use http_body_util::{BodyExt, Full};
use sha2::{Digest, Sha256};
use std::error::Error as StdError;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use zip::ZipArchive;
use zip::read::ZipFile;

pub struct BrowserInstaller;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrowserBuild {
    pub platform: &'static str,
    pub revision: &'static str,
    pub name: &'static str,
    pub chrome_sha: &'static str,
    pub binary: &'static str,
}

const SNAPSHOTS: &str = "https://commondatastorage.googleapis.com/chromium-browser-snapshots/";

fn other(msg: impl Into<String>) -> io::Error {
    io::Error::other(msg.into())
}

fn zip_error(e: zip::result::ZipError) -> io::Error {
    match e {
        zip::result::ZipError::Io(e) => e,
        e => io::Error::new(io::ErrorKind::InvalidData, e.to_string()),
    }
}

/// Refused when the entry's path leads out of the folder it is unpacked to.
fn inside(e: &ZipFile<'_, fs::File>) -> io::Result<PathBuf> {
    e.enclosed_name().ok_or_else(|| other(format!("The archive contains a path outside the extraction directory: {}", String::from_utf8_lossy(e.name_raw()))))
}

/// The deepest cause's message.
fn describe(e: &(dyn StdError + 'static)) -> io::Error {
    let mut cur = e;
    while let Some(next) = cur.source() {
        cur = next;
    }
    match cur.downcast_ref::<io::Error>() {
        Some(io) => io::Error::new(io.kind(), os_message(io)),
        None => other(cur.to_string()),
    }
}

/// Links are not followed; the first failure is returned.
fn delete_tree(p: &Path) -> io::Result<()> {
    match fs::symlink_metadata(p) {
        Err(_) => Ok(()),
        Ok(m) if m.is_dir() => os::remove_dir_all(p),
        Ok(_) => os::remove_file(p),
    }
}

fn set_executable(p: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(m) = fs::metadata(p) {
            let _ = fs::set_permissions(p, fs::Permissions::from_mode(m.permissions().mode() | 0o111));
        }
    }
    #[cfg(not(unix))]
    let _ = p; // no runnable mark on Windows
}

impl BrowserInstaller {
    /// Pinned in step with tools/versions; a test holds the two together.
    pub const REVISION: &'static str = "1739897";
    pub const CHROME_SHA256: &'static str = "1e91cc79f03fdc3ee88ec41d83916363486f54196cf7d5dffedad4b6574537fa";
    /// Its own revision: snapshots are not made for every revision on every platform.
    pub const MAC_REVISION: &'static str = "1739876";
    pub const MAC_CHROME_SHA256: &'static str = "7e3ba9bc8065d2f4616727fcacc47c6e48dea6f682cb9e6f62a655e826811880";
    pub const WIN_REVISION: &'static str = "1739871";
    pub const WIN_CHROME_SHA256: &'static str = "1f64ba54679753406996d4f67de232fe9eb0f9ded142a172ed66791cdb37895e";

    pub const LINUX: BrowserBuild = BrowserBuild { platform: "Linux_x64", revision: Self::REVISION, name: "chrome-linux", chrome_sha: Self::CHROME_SHA256, binary: "chrome" };
    pub const MAC: BrowserBuild =
        BrowserBuild { platform: "Mac_Arm", revision: Self::MAC_REVISION, name: "chrome-mac", chrome_sha: Self::MAC_CHROME_SHA256, binary: "Chromium.app/Contents/MacOS/Chromium" };
    pub const WINDOWS: BrowserBuild =
        BrowserBuild { platform: "Win_x64", revision: Self::WIN_REVISION, name: "chrome-win", chrome_sha: Self::WIN_CHROME_SHA256, binary: "chrome.exe" };

    pub const PLATFORMS: &'static str = "x86-64 Linux, x86-64 Windows and Apple Silicon Macs";

    pub fn build() -> Option<BrowserBuild> {
        let arch = std::env::consts::ARCH;
        if cfg!(target_os = "linux") && arch == "x86_64" {
            Some(Self::LINUX)
        } else if cfg!(target_os = "macos") && arch == "aarch64" {
            Some(Self::MAC)
        } else if cfg!(target_os = "windows") && arch == "x86_64" {
            Some(Self::WINDOWS)
        } else {
            None
        }
    }

    pub fn supported() -> bool {
        Self::build().is_some()
    }

    pub fn install(browser_dir: &Path, progress: &dyn Fn(&str, i64, i64), cancelled: &dyn Fn() -> bool) -> io::Result<()> {
        let Some(b) = Self::build() else {
            return Err(other(format!("The bundled browser supports {} only.", Self::PLATFORMS)));
        };
        fs::create_dir_all(browser_dir)?;
        let tmp = temp_dir_in(browser_dir, ".fetch")?;
        let r = Self::fetch_into(&b, browser_dir, &tmp, progress, cancelled);
        delete_tree(&tmp)?; // its failure is the one reported
        r
    }

    fn fetch_into(b: &BrowserBuild, browser_dir: &Path, tmp: &Path, progress: &dyn Fn(&str, i64, i64), cancelled: &dyn Fn() -> bool) -> io::Result<()> {
        let base = format!("{SNAPSHOTS}{}/{}/", b.platform, b.revision);
        let chrome_zip = tmp.join("chrome.zip");
        Self::download(&format!("{base}{}.zip", b.name), &chrome_zip, "Downloading browser", progress, cancelled)?;
        Self::verify(&chrome_zip, b.chrome_sha)?;
        progress("Unpacking", -1, -1);
        let out = tmp.join("out");
        Self::unzip(&chrome_zip, &out, cancelled)?;
        let chrome = out.join(b.name);
        if !under(&chrome, b.binary).is_file() {
            return Err(other("The download did not contain the browser."));
        }
        fs::write(chrome.join("REVISION"), format!("{}\n", b.revision))?;
        // The Windows snapshot carries a test program a third of its size that nothing here runs.
        delete_if_exists(&chrome.join("interactive_ui_tests.exe"))?;
        let dest = browser_dir.join(b.name);
        delete_tree(&dest)?;
        os::rename(&chrome, &dest)?;
        Ok(())
    }

    /// Follows redirects, but never from https to http.
    pub fn download(url: &str, to: &Path, step: &str, progress: &dyn Fn(&str, i64, i64), cancelled: &dyn Fn() -> bool) -> io::Result<()> {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        rt.block_on(async {
            let client = download_client(Duration::from_secs(20)).map_err(other)?;
            let mut url = url.to_string();
            let mut redirects = 0;
            let response = loop {
                // GitHub's API refuses a request without a user agent.
                let request =
                    hyper::Request::get(url.as_str()).header(hyper::header::USER_AGENT, "RustSuite").body(Full::new(bytes::Bytes::new())).map_err(|e| other(e.to_string()))?;
                let r = client.request(request).await.map_err(|e| describe(&e))?;
                let code = r.status().as_u16();
                // At most 4 redirects, to the same scheme or to https.
                if matches!(code, 301 | 302 | 303 | 307 | 308) {
                    let Some(location) = r.headers().get(hyper::header::LOCATION) else {
                        return Err(other("Invalid redirection"));
                    };
                    let here = url::Url::parse(&url).map_err(|e| other(e.to_string()))?;
                    let next = here.join(&String::from_utf8_lossy(location.as_bytes())).map_err(|e| other(e.to_string()))?;
                    let allowed = next.scheme() == here.scheme() || next.scheme() == "https";
                    redirects += 1;
                    if allowed && redirects < 5 {
                        url = next.to_string();
                        continue;
                    }
                }
                break r;
            };
            let code = response.status().as_u16();
            if code != 200 {
                return Err(other(format!("The download server returned HTTP {code}.")));
            }
            let total = response.headers().get(hyper::header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(-1);
            let mut out = fs::File::create(to)?;
            let mut body = response.into_body();
            let mut done: i64 = 0;
            while let Some(frame) = body.frame().await {
                let Ok(data) = frame.map_err(|e| describe(&e))?.into_data() else {
                    continue; // trailers
                };
                if data.is_empty() {
                    continue;
                }
                if cancelled() {
                    return Err(other("Cancelled."));
                }
                out.write_all(&data)?;
                done += data.len() as i64;
                progress(step, done, total);
            }
            out.flush()
        })
    }

    pub fn verify(file: &Path, sha256: &str) -> io::Result<()> {
        let mut md = Sha256::new();
        io::copy(&mut fs::File::open(file)?, &mut md)?;
        let got = Bytes::to_hex(&md.finalize());
        if !got.eq_ignore_ascii_case(sha256) {
            return Err(other("The download failed checksum verification and was discarded."));
        }
        Ok(())
    }

    /// An entry that would land outside `dir` is refused; a program or script is made executable.
    pub fn unzip(zip: &Path, dir: &Path, cancelled: &dyn Fn() -> bool) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        // A Mac app bundle needs its links and modes, which the system's unpacker keeps; every name is checked
        // first.
        if Os::MAC {
            return Self::unzip_keeping_links(zip, dir, cancelled);
        }
        Self::unzip_entries(zip, dir, cancelled)
    }

    /// Used on every platform but the Mac.
    pub(crate) fn unzip_entries(zip: &Path, root: &Path, cancelled: &dyn Fn() -> bool) -> io::Result<()> {
        let mut archive = ZipArchive::new(fs::File::open(zip)?).map_err(zip_error)?;
        for i in 0..archive.len() {
            let mut e = archive.by_index(i).map_err(zip_error)?;
            if cancelled() {
                return Err(other("Cancelled."));
            }
            let to = root.join(inside(&e)?);
            if e.is_dir() {
                fs::create_dir_all(&to)?;
                continue;
            }
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)?;
            }
            // What is there is replaced, never written through.
            match fs::symlink_metadata(&to) {
                Ok(m) if m.is_dir() => fs::remove_dir(&to)?,
                Ok(_) => os::remove_file(&to)?,
                Err(_) => {}
            }
            let mut out = fs::File::create(&to)?;
            io::copy(&mut e, &mut out)?;
            drop(out);
            if Self::runnable(&to)? {
                set_executable(&to);
            }
        }
        Ok(())
    }

    fn unzip_keeping_links(zip: &Path, root: &Path, cancelled: &dyn Fn() -> bool) -> io::Result<()> {
        let mut archive = ZipArchive::new(fs::File::open(zip)?).map_err(zip_error)?;
        for i in 0..archive.len() {
            inside(&archive.by_index_raw(i).map_err(zip_error)?)?;
        }
        drop(archive);
        if cancelled() {
            return Err(other("Cancelled."));
        }
        let (mut from, to) = io::pipe()?;
        let mut p = Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(zip).arg(root).stdin(Stdio::null()).stdout(to.try_clone()?).stderr(to).spawn()?;
        let mut said = Vec::new();
        from.read_to_end(&mut said)?;
        let said = Bytes::trim(&String::from_utf8_lossy(&said)).to_string();
        if !p.wait()?.success() {
            return Err(other(format!("Could not unpack the download: {said}")));
        }
        Ok(())
    }

    /// A native program (ELF) or a script with an interpreter line.
    pub fn runnable(file: &Path) -> io::Result<bool> {
        let mut head = Vec::with_capacity(4);
        fs::File::open(file)?.take(4).read_to_end(&mut head)?;
        Ok(head.as_slice() == b"\x7FELF" || head.starts_with(b"#!"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runnable_reads_the_first_bytes() {
        let dir = std::env::temp_dir().join(format!("otbi-runnable-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for (name, data, expected) in [("elf", &b"\x7FELF\x01"[..], true), ("script", b"#!", true), ("short", b"\x7FEL", false), ("data", b"data", false), ("empty", b"", false)] {
            fs::write(dir.join(name), data).unwrap();
            assert_eq!(BrowserInstaller::runnable(&dir.join(name)).unwrap(), expected, "{name}");
        }
        assert!(BrowserInstaller::runnable(&dir.join("missing")).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn the_reader_marks_programs_and_refuses_paths_outside() {
        let dir = temp_dir_in(&std::env::temp_dir(), "otbi-entries").unwrap();
        let zip = |name: &str, entries: &[(&str, &[u8])]| {
            let z = dir.join(name);
            let mut out = zip::ZipWriter::new(fs::File::create(&z).unwrap());
            for (n, data) in entries {
                out.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
                out.write_all(data).unwrap();
            }
            out.add_directory("app/empty/", zip::write::SimpleFileOptions::default()).unwrap();
            out.finish().unwrap();
            z
        };
        let good = zip("good.zip", &[("app/chrome", b"\x7FELF\x01"), ("app/run.sh", b"#!/bin/sh\n"), ("app/data.pak", b"data")]);
        let out = dir.join("out");
        BrowserInstaller::unzip_entries(&good, &out, &|| false).unwrap();
        assert_eq!(fs::read(out.join("app/data.pak")).unwrap(), b"data");
        assert!(out.join("app/empty").is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |f: &str| fs::metadata(out.join(f)).unwrap().permissions().mode() & 0o111;
            assert_eq!(mode("app/chrome"), 0o111, "runnable by everyone");
            assert_eq!(mode("app/run.sh"), 0o111);
            assert_eq!(mode("app/data.pak"), 0, "data is left as data");
        }
        BrowserInstaller::unzip_entries(&good, &out, &|| false).expect("what is there is replaced");
        let bad = zip("bad.zip", &[("../escaped", b"x")]);
        let e = BrowserInstaller::unzip_entries(&bad, &dir.join("out2"), &|| false).unwrap_err();
        assert_eq!(e.to_string(), "The archive contains a path outside the extraction directory: ../escaped");
        assert!(!dir.join("escaped").exists());
        let e = BrowserInstaller::unzip_entries(&good, &dir.join("out3"), &|| true).unwrap_err();
        assert_eq!(e.to_string(), "Cancelled.");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_download_follows_a_redirect_and_reports_its_progress() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for reply in [
                "HTTP/1.1 302 Found\r\nLocation: /file\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc",
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                "HTTP/1.1 302 Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            ] {
                let (mut s, _) = listener.accept().unwrap();
                let mut asked = Vec::new();
                let mut buf = [0u8; 1024];
                while !asked.ends_with(b"\r\n\r\n") {
                    let n = s.read(&mut buf).unwrap();
                    asked.extend_from_slice(&buf[..n]);
                }
                s.write_all(reply.as_bytes()).unwrap();
            }
        });
        let dir = temp_dir_in(&std::env::temp_dir(), "otbi-download").unwrap();
        let to = dir.join("f");
        let seen = parking_lot::Mutex::new(Vec::new());
        let progress = |step: &str, done: i64, total: i64| seen.lock().push((step.to_string(), done, total));
        let url = |path: &str| format!("http://127.0.0.1:{port}{path}");
        BrowserInstaller::download(&url("/start"), &to, "Downloading browser", &progress, &|| false).unwrap();
        assert_eq!(fs::read(&to).unwrap(), b"abc");
        assert_eq!(*seen.lock(), [("Downloading browser".to_string(), 3, 3)]);
        let e = BrowserInstaller::download(&url("/missing"), &to, "x", &progress, &|| false).unwrap_err();
        assert_eq!(e.to_string(), "The download server returned HTTP 404.");
        let e = BrowserInstaller::download(&url("/nowhere"), &to, "x", &progress, &|| false).unwrap_err();
        assert_eq!(e.to_string(), "Invalid redirection");
        server.join().unwrap();
        let _ = fs::remove_dir_all(dir);
    }
}
