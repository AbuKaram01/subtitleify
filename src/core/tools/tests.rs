// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Tests for the managed-tools installer, run against an in-memory "network".

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

use super::archive::*;
use super::assets::*;
use super::checksum::*;
use super::install::*;
use super::locate::*;
use super::record::*;
use super::*;
use std::cell::RefCell;
use std::collections::HashMap;

const LINUX: Platform = Platform {
    os: Os::Linux,
    arch: Arch::X86_64,
};

/// A unique, empty temp directory removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!(
            "subtitleify_tools_{label}_{}_{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `bin` is the given folder itself; plugins go in a sub-folder.
fn dirs_at(bin: &Path) -> Dirs {
    Dirs {
        bin: bin.to_path_buf(),
        plugins: bin.join("plugins"),
    }
}

/// The tests install "into a folder"; this lets them pass just its path.
fn install(
    fetch: &dyn Fetch,
    tool: Tool,
    platform: Platform,
    bin: &Path,
    mode: Mode,
    verify: &dyn Fn(&Path) -> Result<String>,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Outcome> {
    super::install(fetch, tool, platform, &dirs_at(bin), mode, verify, progress)
}

#[cfg(unix)]
fn write_exe(path: &Path, contents: &[u8], executable: bool) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, contents).unwrap();
    let mode = if executable { 0o755 } else { 0o644 };
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

// ── platform / assets / urls ──

#[test]
fn assets_follow_the_official_release_names() {
    let linux_arm = Platform::from_consts("linux", "aarch64").unwrap();
    let mac = Platform::from_consts("macos", "aarch64").unwrap();
    let win = Platform::from_consts("windows", "x86_64").unwrap();

    assert_eq!(asset_for(Tool::YtDlp, LINUX).unwrap().file, "yt-dlp_linux");
    assert_eq!(
        asset_for(Tool::YtDlp, linux_arm).unwrap().file,
        "yt-dlp_linux_aarch64"
    );
    assert_eq!(asset_for(Tool::YtDlp, mac).unwrap().file, "yt-dlp_macos");
    assert_eq!(asset_for(Tool::YtDlp, win).unwrap().file, "yt-dlp.exe");
    assert_eq!(
        asset_for(Tool::YtDlp, LINUX).unwrap().kind,
        AssetKind::Binary
    );

    let deno = asset_for(Tool::Deno, LINUX).unwrap();
    assert_eq!(deno.file, "deno-x86_64-unknown-linux-gnu.zip");
    assert_eq!(deno.kind, AssetKind::Zip(&["deno"]));
    assert_eq!(
        asset_for(Tool::Deno, mac).unwrap().file,
        "deno-aarch64-apple-darwin.zip"
    );
    assert_eq!(
        asset_for(Tool::Deno, win).unwrap().kind,
        AssetKind::Zip(&["deno.exe"])
    );

    assert!(
        asset_for(Tool::Ffmpeg, LINUX).is_none(),
        "ffmpeg is never downloaded"
    );
    assert!(asset_for(
        Tool::YtDlp,
        Platform::from_consts("windows", "aarch64").unwrap()
    )
    .is_none());
}

#[test]
fn urls_point_at_the_official_repositories() {
    assert_eq!(
        latest_url(Tool::YtDlp).unwrap(),
        "https://github.com/yt-dlp/yt-dlp/releases/latest"
    );
    assert_eq!(
        download_url(Tool::Deno, "v2.9.9", "deno-x86_64-unknown-linux-gnu.zip").unwrap(),
        "https://github.com/denoland/deno/releases/download/v2.9.9/deno-x86_64-unknown-linux-gnu.zip"
    );
    assert_eq!(
        checksum_url(Tool::YtDlp, "2026.12.12", "yt-dlp_linux").unwrap(),
        "https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.12/SHA2-256SUMS"
    );
    assert_eq!(
        checksum_url(Tool::Deno, "v2.9.9", "deno-x86_64-unknown-linux-gnu.zip").unwrap(),
        "https://github.com/denoland/deno/releases/download/v2.9.9/deno-x86_64-unknown-linux-gnu.zip.sha256sum"
    );
    assert!(latest_url(Tool::Ffmpeg).is_none());
}

#[test]
fn tags_are_read_from_redirects_and_validated() {
    assert_eq!(
        tag_from_location("https://github.com/yt-dlp/yt-dlp/releases/tag/2026.12.12").as_deref(),
        Some("2026.12.12")
    );
    assert_eq!(
        tag_from_location("/denoland/deno/releases/tag/v2.9.9").as_deref(),
        Some("v2.9.9")
    );
    assert_eq!(
        tag_from_location("https://github.com/o/r/releases/tag/1.2.3?x=1").as_deref(),
        Some("1.2.3")
    );
    assert_eq!(tag_from_location("https://github.com/o/r/releases"), None);
    assert_eq!(
        tag_from_location("https://github.com/o/r/releases/tag/"),
        None
    );
    assert_eq!(
        tag_from_location("https://github.com/o/r/releases/tag/a%2Fb"),
        None
    );
    assert_eq!(
        tag_from_location("https://github.com/o/r/releases/tag/a b"),
        None
    );
}

// ── checksums ──

#[test]
fn sha256_matches_the_known_value() {
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let dir = TempDir::new("sha");
    let file = dir.path().join("f");
    fs::write(&file, b"abc").unwrap();
    assert_eq!(sha256_file(&file).unwrap(), sha256_hex(b"abc"));
    assert!(sha256_file(&dir.path().join("missing")).is_err());
}

#[test]
fn checksum_lists_are_parsed() {
    let h1 = "a".repeat(64);
    let h2 = "B".repeat(64);
    let list = format!("{h1}  yt-dlp\n{h2} *yt-dlp_linux\nnot a line\n");
    assert_eq!(parse_checksum(&list, "yt-dlp").unwrap(), h1);
    assert_eq!(
        parse_checksum(&list, "yt-dlp_linux").unwrap(),
        "b".repeat(64)
    );
    assert_eq!(parse_checksum(&list, "other"), None);
    assert_eq!(
        parse_checksum("abc123  file", "file"),
        None,
        "hash too short"
    );
    assert_eq!(
        parse_checksum(&format!("{}  file", "z".repeat(64)), "file"),
        None,
        "not hex"
    );
}

// ── lookup ──

#[cfg(unix)]
#[test]
fn path_search_finds_executables_only() {
    let a = TempDir::new("pa");
    let b = TempDir::new("pb");
    write_exe(&a.path().join("tool"), b"x", false);
    write_exe(&b.path().join("tool"), b"x", true);
    let path = std::env::join_paths([a.path(), b.path()]).unwrap();

    assert_eq!(
        find_in_path("tool", Some(&path)),
        Some(b.path().join("tool")),
        "a file without the executable bit is skipped"
    );
    assert_eq!(find_in_path("nothing", Some(&path)), None);
    assert_eq!(find_in_path("tool", None), None);
}

#[cfg(unix)]
#[test]
fn first_executable_on_path_wins() {
    let a = TempDir::new("w1");
    let b = TempDir::new("w2");
    write_exe(&a.path().join("tool"), b"1", true);
    write_exe(&b.path().join("tool"), b"2", true);
    let path = std::env::join_paths([a.path(), b.path()]).unwrap();
    assert_eq!(
        find_in_path("tool", Some(&path)),
        Some(a.path().join("tool"))
    );
}

#[cfg(unix)]
#[test]
fn managed_copy_beats_path() {
    let managed = TempDir::new("managed");
    let system = TempDir::new("system");
    let dirs = dirs_at(managed.path());
    for name in ["yt-dlp", "ffmpeg"] {
        write_exe(&managed.path().join(name), b"m", true);
        write_exe(&system.path().join(name), b"s", true);
    }
    let path = std::env::join_paths([system.path()]).unwrap();

    let yt = locate_in(Tool::YtDlp, Some(&dirs), Some(&path)).unwrap();
    assert_eq!(yt.source, Source::Managed);
    assert_eq!(yt.path, managed.path().join("yt-dlp"));
    let ff = locate_in(Tool::Ffmpeg, Some(&dirs), Some(&path)).unwrap();
    assert_eq!(
        ff.source,
        Source::Managed,
        "a downloaded ffmpeg is preferred too"
    );

    let none = TempDir::new("empty");
    let empty = dirs_at(none.path());
    let fallback = locate_in(Tool::YtDlp, Some(&empty), Some(&path)).unwrap();
    assert_eq!(fallback.source, Source::System);
    assert!(locate_in(Tool::Deno, Some(&empty), Some(&path)).is_none());
    assert!(locate_in(Tool::YtDlp, None, Some(&path)).is_some());
}

#[cfg(unix)]
#[test]
fn the_plugin_is_found_only_in_the_plugins_folder() {
    let managed = TempDir::new("plugin");
    let dirs = dirs_at(managed.path());
    let path = std::env::join_paths([managed.path()]).unwrap();
    assert!(locate_in(Tool::PotPlugin, Some(&dirs), Some(&path)).is_none());

    fs::create_dir_all(&dirs.plugins).unwrap();
    fs::write(dirs.plugins.join(Tool::PotPlugin.file_name()), b"zip").unwrap();
    let found = locate_in(Tool::PotPlugin, Some(&dirs), Some(&path)).unwrap();
    assert_eq!(found.source, Source::Managed);
    assert!(locate_in(Tool::PotPlugin, None, Some(&path)).is_none());
}

#[test]
fn managed_folder_goes_first_on_the_child_path() {
    let joined =
        prepend_to_path(Path::new("/managed"), Some(OsString::from("/usr/bin:/bin"))).unwrap();
    let parts: Vec<PathBuf> = std::env::split_paths(&joined).collect();
    assert_eq!(parts[0], PathBuf::from("/managed"));
    assert_eq!(parts.len(), 3);
}

// ── installing, with an in-memory "network" ──

/// Serves canned responses and counts calls.
struct FakeFetch {
    tag: RefCell<String>,
    files: RefCell<HashMap<String, Vec<u8>>>,
    sums: RefCell<HashMap<String, String>>,
    downloads: RefCell<u32>,
    lookups: RefCell<u32>,
}

impl FakeFetch {
    fn new(tag: &str) -> FakeFetch {
        FakeFetch {
            tag: RefCell::new(tag.to_string()),
            files: RefCell::new(HashMap::new()),
            sums: RefCell::new(HashMap::new()),
            downloads: RefCell::new(0),
            lookups: RefCell::new(0),
        }
    }

    /// Publishes `bytes` as the yt-dlp Linux asset of the current tag.
    fn publish_yt_dlp(&self, bytes: &[u8]) {
        let tag = self.tag.borrow().clone();
        let url = download_url(Tool::YtDlp, &tag, "yt-dlp_linux").unwrap();
        self.files.borrow_mut().insert(url, bytes.to_vec());
        self.sums.borrow_mut().insert(
            checksum_url(Tool::YtDlp, &tag, "yt-dlp_linux").unwrap(),
            format!("{}  yt-dlp_linux\n", sha256_hex(bytes)),
        );
    }

    fn publish_deno(&self, zip_bytes: &[u8], listed_hash: &str) {
        let tag = self.tag.borrow().clone();
        let asset = "deno-x86_64-unknown-linux-gnu.zip";
        self.files.borrow_mut().insert(
            download_url(Tool::Deno, &tag, asset).unwrap(),
            zip_bytes.to_vec(),
        );
        self.sums.borrow_mut().insert(
            checksum_url(Tool::Deno, &tag, asset).unwrap(),
            format!("{listed_hash}  {asset}\n"),
        );
    }
}

impl Fetch for FakeFetch {
    fn get_text(&self, url: &str) -> Result<String> {
        self.sums
            .borrow()
            .get(url)
            .cloned()
            .ok_or_else(|| Error::new(format!("404 {url}")))
    }
    fn redirect_location(&self, url: &str) -> Result<String> {
        *self.lookups.borrow_mut() += 1;
        let repo = if url.contains("yt-dlp/yt-dlp") {
            "yt-dlp/yt-dlp"
        } else if url.contains("denoland/deno") {
            "denoland/deno"
        } else {
            POT_REPO
        };
        Ok(format!(
            "https://github.com/{repo}/releases/tag/{}",
            self.tag.borrow()
        ))
    }
    fn download(
        &self,
        url: &str,
        dest: &Path,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<()> {
        *self.downloads.borrow_mut() += 1;
        let bytes = self
            .files
            .borrow()
            .get(url)
            .cloned()
            .ok_or_else(|| Error::new(format!("404 {url}")))?;
        fs::write(dest, &bytes).map_err(|e| e.to_string())?;
        progress(bytes.len() as u64, Some(bytes.len() as u64));
        Ok(())
    }
}

fn accept_all(_: &Path) -> Result<String> {
    Ok("test-version".to_string())
}

fn run(
    fetch: &FakeFetch,
    tool: Tool,
    dir: &Path,
    mode: Mode,
    verify: &dyn Fn(&Path) -> Result<String>,
) -> Result<Outcome> {
    install(fetch, tool, LINUX, dir, mode, verify, &mut |_, _| {})
}

fn leftovers(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with('.'))
        .collect()
}

#[test]
fn setup_downloads_verifies_and_installs() {
    let fetch = FakeFetch::new("2026.12.12");
    fetch.publish_yt_dlp(b"pretend this is yt-dlp");
    let dir = TempDir::new("setup");
    let mut progress_calls = 0;
    let outcome = install(
        &fetch,
        Tool::YtDlp,
        LINUX,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
        &mut |_, _| progress_calls += 1,
    )
    .unwrap();

    assert_eq!(
        outcome,
        Outcome::Installed {
            tag: "2026.12.12".into(),
            version: "test-version".into()
        }
    );
    assert!(progress_calls > 0);
    let installed = dir.path().join("yt-dlp");
    assert_eq!(fs::read(&installed).unwrap(), b"pretend this is yt-dlp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&installed).unwrap().permissions().mode() & 0o111,
            0o111
        );
    }
    let info = installed_info(dir.path(), Tool::YtDlp).unwrap();
    assert_eq!(info.tag, "2026.12.12");
    assert_eq!(info.sha256, sha256_hex(b"pretend this is yt-dlp"));
    assert!(
        leftovers(dir.path()).is_empty(),
        "no temp files are left behind"
    );
}

#[test]
fn setup_leaves_an_existing_install_alone_without_touching_the_network() {
    let fetch = FakeFetch::new("2026.12.12");
    fetch.publish_yt_dlp(b"v1");
    let dir = TempDir::new("again");
    run(
        &fetch,
        Tool::YtDlp,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
    )
    .unwrap();
    let (lookups, downloads) = (*fetch.lookups.borrow(), *fetch.downloads.borrow());

    let outcome = run(
        &fetch,
        Tool::YtDlp,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
    )
    .unwrap();
    assert_eq!(
        outcome,
        Outcome::AlreadyInstalled {
            tag: Some("2026.12.12".into())
        }
    );
    assert_eq!(
        (*fetch.lookups.borrow(), *fetch.downloads.borrow()),
        (lookups, downloads)
    );

    let forced = run(
        &fetch,
        Tool::YtDlp,
        dir.path(),
        Mode::Setup { force: true },
        &accept_all,
    )
    .unwrap();
    assert!(matches!(forced, Outcome::Installed { .. }));
    assert_eq!(*fetch.downloads.borrow(), downloads + 1);
}

#[test]
fn update_replaces_only_when_a_newer_release_exists() {
    let fetch = FakeFetch::new("2026.01.01");
    fetch.publish_yt_dlp(b"old build");
    let dir = TempDir::new("update");

    assert_eq!(
        run(&fetch, Tool::YtDlp, dir.path(), Mode::Update, &accept_all).unwrap(),
        Outcome::NotInstalled
    );
    run(
        &fetch,
        Tool::YtDlp,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
    )
    .unwrap();
    assert_eq!(
        run(&fetch, Tool::YtDlp, dir.path(), Mode::Update, &accept_all).unwrap(),
        Outcome::UpToDate {
            tag: "2026.01.01".into()
        }
    );

    *fetch.tag.borrow_mut() = "2026.02.02".to_string();
    fetch.publish_yt_dlp(b"new build");
    let outcome = run(&fetch, Tool::YtDlp, dir.path(), Mode::Update, &accept_all).unwrap();
    assert!(matches!(outcome, Outcome::Installed { ref tag, .. } if tag == "2026.02.02"));
    assert_eq!(fs::read(dir.path().join("yt-dlp")).unwrap(), b"new build");
    assert_eq!(
        installed_info(dir.path(), Tool::YtDlp).unwrap().tag,
        "2026.02.02"
    );
}

#[test]
fn a_checksum_mismatch_is_rejected_and_keeps_the_old_install() {
    let fetch = FakeFetch::new("2026.01.01");
    fetch.publish_yt_dlp(b"good build");
    let dir = TempDir::new("mismatch");
    run(
        &fetch,
        Tool::YtDlp,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
    )
    .unwrap();

    // The next release's file does not match the checksum published for it.
    *fetch.tag.borrow_mut() = "2026.02.02".to_string();
    fetch.publish_yt_dlp(b"tampered build");
    let tag = fetch.tag.borrow().clone();
    fetch.sums.borrow_mut().insert(
        checksum_url(Tool::YtDlp, &tag, "yt-dlp_linux").unwrap(),
        format!(
            "{}  yt-dlp_linux\n",
            sha256_hex(b"what the publisher signed")
        ),
    );

    let err = run(&fetch, Tool::YtDlp, dir.path(), Mode::Update, &accept_all)
        .unwrap_err()
        .to_string();
    assert!(err.contains("Checksum mismatch"), "{err}");
    assert_eq!(fs::read(dir.path().join("yt-dlp")).unwrap(), b"good build");
    assert_eq!(
        installed_info(dir.path(), Tool::YtDlp).unwrap().tag,
        "2026.01.01"
    );
    assert!(leftovers(dir.path()).is_empty());
}

#[test]
fn a_download_that_does_not_run_is_not_installed() {
    let fetch = FakeFetch::new("2026.01.01");
    fetch.publish_yt_dlp(b"broken");
    let dir = TempDir::new("noverify");
    let err = run(
        &fetch,
        Tool::YtDlp,
        dir.path(),
        Mode::Setup { force: false },
        &|_| Err(Error::new("exec format error")),
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("does not work"), "{err}");
    assert!(!dir.path().join("yt-dlp").exists());
    assert!(leftovers(dir.path()).is_empty());
}

#[test]
fn missing_checksums_or_files_fail_cleanly() {
    let fetch = FakeFetch::new("2026.01.01");
    let dir = TempDir::new("missing");
    let err = run(
        &fetch,
        Tool::YtDlp,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("404"), "{err}");

    // Checksum list present but the asset is not in it.
    fetch.sums.borrow_mut().insert(
        checksum_url(Tool::YtDlp, "2026.01.01", "yt-dlp_linux").unwrap(),
        format!("{}  something_else\n", "a".repeat(64)),
    );
    let err = run(
        &fetch,
        Tool::YtDlp,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("No valid SHA-256"), "{err}");

    let unsupported = install(
        &fetch,
        Tool::YtDlp,
        Platform::from_consts("windows", "aarch64").unwrap(),
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
        &mut |_, _| {},
    )
    .unwrap_err()
    .to_string();
    assert!(unsupported.contains("no download"), "{unsupported}");
}

fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut buf);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, data) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }
    buf.into_inner()
}

#[test]
fn zip_assets_are_unpacked_by_exact_entry_name() {
    let zip_bytes = make_zip(&[("../deno", b"evil"), ("deno", b"real deno binary")]);
    let fetch = FakeFetch::new("v2.9.9");
    fetch.publish_deno(&zip_bytes, &sha256_hex(&zip_bytes));
    let dir = TempDir::new("zip");
    let outcome = run(
        &fetch,
        Tool::Deno,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
    )
    .unwrap();
    assert!(matches!(outcome, Outcome::Installed { .. }));
    assert_eq!(
        fs::read(dir.path().join("deno")).unwrap(),
        b"real deno binary"
    );
    assert!(
        !dir.path().parent().unwrap().join("deno").exists(),
        "nothing escapes the folder"
    );
    assert!(leftovers(dir.path()).is_empty());
}

#[test]
fn zip_without_the_expected_entry_is_rejected() {
    let zip_bytes = make_zip(&[("README", b"hello")]);
    let fetch = FakeFetch::new("v2.9.9");
    fetch.publish_deno(&zip_bytes, &sha256_hex(&zip_bytes));
    let dir = TempDir::new("zipbad");
    let err = run(
        &fetch,
        Tool::Deno,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("does not contain"), "{err}");
    assert!(!dir.path().join("deno").exists());
    assert!(leftovers(dir.path()).is_empty());
}

#[test]
fn a_zip_with_the_wrong_checksum_is_rejected_before_unpacking() {
    let zip_bytes = make_zip(&[("deno", b"real deno binary")]);
    let fetch = FakeFetch::new("v2.9.9");
    fetch.publish_deno(&zip_bytes, &"0".repeat(64));
    let dir = TempDir::new("zipsum");
    let err = run(
        &fetch,
        Tool::Deno,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("Checksum mismatch"), "{err}");
    assert!(!dir.path().join("deno").exists());
}

// ── the install record ──

#[test]
fn the_record_survives_a_round_trip_and_bad_files() {
    let dir = TempDir::new("record");
    assert!(read_record(dir.path()).is_empty());

    let mut record = BTreeMap::new();
    record.insert(
        "yt-dlp".to_string(),
        Installed {
            tag: "1".into(),
            sha256: "a".repeat(64),
        },
    );
    write_record(dir.path(), &record).unwrap();
    assert_eq!(read_record(dir.path()), record);
    assert_eq!(installed_info(dir.path(), Tool::YtDlp).unwrap().tag, "1");
    assert!(installed_info(dir.path(), Tool::Deno).is_none());

    fs::write(dir.path().join(RECORD_FILE), "not json").unwrap();
    assert!(read_record(dir.path()).is_empty());
}

// ── the PO Token provider and plugin, ffmpeg ──

/// `<li>`s shaped like GitHub's release page: link, size, `sha256:<hex>`;
/// plus a source-archive link without a digest.
fn page_html(repo: &str, tag: &str, files: &[(&str, &[u8])], with_digests: bool) -> String {
    let mut html = String::from("<ul class=\"list-style-none\">");
    for (name, data) in files {
        let digest = if with_digests {
            format!(
                "<span class=\"Truncate-text\">sha256:{}</span>",
                sha256_hex(data)
            )
        } else {
            String::new()
        };
        html.push_str(&format!(
            "<li><a href=\"/{repo}/releases/download/{tag}/{name}\" rel=\"nofollow\" \
             data-turbo=\"false\"><span class=\"Truncate-text text-bold\">{name}</span></a>\
             <span>{} Bytes</span>{digest}</li>",
            data.len()
        ));
    }
    html.push_str(&format!(
        "<li><a href=\"/{repo}/archive/refs/tags/{tag}.zip\" rel=\"nofollow\">Source code (zip)</a></li></ul>"
    ));
    html
}

fn api_json(tag: &str, files: &[(&str, &[u8])]) -> String {
    let assets: Vec<Value> = files
        .iter()
        .map(|(name, data)| json!({ "name": name, "digest": format!("sha256:{}", sha256_hex(data)) }))
        .collect();
    json!({ "tag_name": tag, "assets": assets }).to_string()
}

impl FakeFetch {
    /// Serves `files` as assets of `repo`'s release `tag`, listed on the
    /// release page (with or without digests) and/or in the API answer.
    fn publish_release(
        &self,
        tool: Tool,
        tag: &str,
        files: &[(&str, &[u8])],
        page_digests: bool,
        api: bool,
    ) {
        *self.tag.borrow_mut() = tag.to_string();
        let repo = repo(tool).unwrap();
        for (name, data) in files {
            self.files
                .borrow_mut()
                .insert(download_url(tool, tag, name).unwrap(), data.to_vec());
        }
        self.sums.borrow_mut().insert(
            release_page_url(repo, tag),
            page_html(repo, tag, files, page_digests),
        );
        if api {
            self.sums
                .borrow_mut()
                .insert(release_api_url(repo), api_json(tag, files));
        }
    }

    /// Serves ffmpeg builds `files` under BtbN's rolling `latest` tag,
    /// with a `checksums.sha256` listing them all.
    fn publish_ffmpeg(&self, files: &[(&str, &[u8])]) {
        let mut sums = String::new();
        for (name, data) in files {
            self.files.borrow_mut().insert(
                download_url(Tool::Ffmpeg, FFMPEG_TAG, name).unwrap(),
                data.to_vec(),
            );
            sums.push_str(&format!("{}  {name}\n", sha256_hex(data)));
        }
        self.sums
            .borrow_mut()
            .insert(checksum_url(Tool::Ffmpeg, FFMPEG_TAG, "").unwrap(), sums);
    }
}

fn make_tar_xz(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut tar_bytes = Vec::new();
    {
        let mut builder = tar::Builder::new(&mut tar_bytes);
        for (name, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            builder.append_data(&mut header, name, *data).unwrap();
        }
        builder.finish().unwrap();
    }
    let mut out = Vec::new();
    lzma_rs::xz_compress(&mut io::Cursor::new(tar_bytes), &mut out).unwrap();
    out
}

const LINUX_ARM: Platform = Platform {
    os: Os::Linux,
    arch: Arch::Aarch64,
};

#[test]
fn provider_plugin_and_ffmpeg_have_assets_where_they_are_published() {
    let mac = Platform::from_consts("macos", "aarch64").unwrap();
    let win = Platform::from_consts("windows", "x86_64").unwrap();
    let win_arm = Platform::from_consts("windows", "aarch64").unwrap();

    assert_eq!(
        asset_for(Tool::PotProvider, LINUX).unwrap().file,
        "bgutil-pot-linux-x86_64"
    );
    assert_eq!(
        asset_for(Tool::PotProvider, mac).unwrap().file,
        "bgutil-pot-macos-aarch64"
    );
    assert_eq!(
        asset_for(Tool::PotProvider, win).unwrap().file,
        "bgutil-pot-windows-x86_64.exe"
    );
    assert!(asset_for(Tool::PotProvider, win_arm).is_none());
    let plugin = asset_for(Tool::PotPlugin, mac).unwrap();
    assert_eq!(plugin.file, "bgutil-ytdlp-pot-provider-rs.zip");
    assert_eq!(plugin.kind, AssetKind::File);

    assert!(supported(Tool::Ffmpeg, LINUX));
    assert!(supported(Tool::Ffmpeg, LINUX_ARM));
    assert!(supported(Tool::Ffmpeg, win));
    assert!(
        !supported(Tool::Ffmpeg, mac),
        "no ffmpeg build is published for macOS"
    );
    assert!(
        !supported(Tool::Ffprobe, LINUX),
        "ffprobe comes with ffmpeg"
    );
    assert!(supported(Tool::YtDlp, LINUX));
}

#[test]
fn digests_are_read_from_a_release_page() {
    let html = page_html(
        "o/r",
        "v1",
        &[("tool-linux", b"aaa"), ("tool-mac", b"bbb")],
        true,
    );
    assert_eq!(
        parse_release_page(&html),
        vec![
            ("tool-linux".to_string(), sha256_hex(b"aaa")),
            ("tool-mac".to_string(), sha256_hex(b"bbb")),
        ]
    );
    // A file whose digest is missing does not borrow the next file's.
    let partial = format!(
        "{}{}",
        page_html("o/r", "v1", &[("first", b"1")], false),
        page_html("o/r", "v1", &[("second", b"2")], true)
    );
    assert_eq!(
        parse_release_page(&partial),
        vec![("second".to_string(), sha256_hex(b"2"))]
    );
    assert!(parse_release_page("<html>nothing here</html>").is_empty());
}

#[test]
fn api_answers_are_parsed_and_errors_explained() {
    let (tag, list) = parse_release_api(&api_json("v2", &[("a", b"x"), ("b", b"y")])).unwrap();
    assert_eq!(tag, "v2");
    assert_eq!(digest_for(&list, "b").unwrap(), sha256_hex(b"y"));
    assert_eq!(digest_for(&list, "zzz"), None);

    let limited = r#"{"message":"API rate limit exceeded for 1.2.3.4.","documentation_url":"x"}"#;
    assert_eq!(
        parse_release_api(limited).unwrap_err().to_string(),
        "API rate limit exceeded for 1.2.3.4."
    );
    assert!(parse_release_api("not json").is_err());
    let no_digest = r#"{"tag_name":"v1","assets":[{"name":"a"},{"name":"b","digest":"md5:12"}]}"#;
    assert!(parse_release_api(no_digest).unwrap().1.is_empty());
}

#[test]
fn the_newest_ffmpeg_release_branch_is_chosen() {
    let line = |name: &str| format!("{}  {name}\n", sha256_hex(name.as_bytes()));
    let mut sums = String::new();
    for name in [
        "ffmpeg-master-latest-linux64-gpl.tar.xz",
        "ffmpeg-n8.1-latest-linux64-gpl-8.1.tar.xz",
        "ffmpeg-n9.1-latest-linux64-gpl-9.1.tar.xz",
        "ffmpeg-n9.10-latest-linux64-gpl-9.10.tar.xz",
        "ffmpeg-n9.2-latest-linux64-gpl-9.2.tar.xz",
        "ffmpeg-n9.1-latest-linuxarm64-gpl-9.1.tar.xz",
        "ffmpeg-master-latest-win64-gpl.zip",
        "ffmpeg-n8.1-latest-win64-gpl-8.1.zip",
        "ffmpeg-n9.1-latest-linux64-lgpl-9.1.tar.xz",
        "ffmpeg-n9.1-latest-linux64-gpl-shared-9.1.tar.xz",
    ] {
        sums.push_str(&line(name));
    }

    let (file, sha) = pick_ffmpeg_asset(&sums, LINUX).unwrap();
    assert_eq!(
        file, "ffmpeg-n9.10-latest-linux64-gpl-9.10.tar.xz",
        "9.10 is newer than 9.2"
    );
    assert_eq!(sha, sha256_hex(file.as_bytes()));
    assert_eq!(
        pick_ffmpeg_asset(&sums, LINUX_ARM).unwrap().0,
        "ffmpeg-n9.1-latest-linuxarm64-gpl-9.1.tar.xz"
    );
    let win = Platform::from_consts("windows", "x86_64").unwrap();
    assert_eq!(
        pick_ffmpeg_asset(&sums, win).unwrap().0,
        "ffmpeg-n8.1-latest-win64-gpl-8.1.zip"
    );
    let mac = Platform::from_consts("macos", "aarch64").unwrap();
    assert!(pick_ffmpeg_asset(&sums, mac).is_none());

    let only_master = line("ffmpeg-master-latest-linux64-gpl.tar.xz");
    assert_eq!(
        pick_ffmpeg_asset(&only_master, LINUX).unwrap().0,
        "ffmpeg-master-latest-linux64-gpl.tar.xz"
    );
    assert!(pick_ffmpeg_asset("", LINUX).is_none());
    assert!(pick_ffmpeg_asset("abc  ffmpeg-master-latest-linux64-gpl.tar.xz\n", LINUX).is_none());
}

#[test]
fn member_names_match_only_inside_a_bin_folder_or_at_the_root() {
    assert!(member_matches("deno", "deno"));
    assert!(member_matches("bin/ffmpeg", "ffmpeg"));
    assert!(member_matches(
        "ffmpeg-n9.1-linux64-gpl/bin/ffmpeg",
        "ffmpeg"
    ));
    assert!(member_matches(
        "ffmpeg-n9.1-win64-gpl\\bin\\ffmpeg.exe",
        "ffmpeg.exe"
    ));
    assert!(!member_matches("ffmpeg-n9.1/doc/ffmpeg", "ffmpeg"));
    assert!(!member_matches("../deno", "deno"));
    assert!(!member_matches("bin/ffmpeg-extra", "ffmpeg"));
    assert!(!member_matches("ffprobe", "ffmpeg"));
}

#[test]
fn the_unpack_limit_is_enforced() {
    let mut writer = LimitedWriter {
        inner: Vec::new(),
        left: 10,
    };
    writer.write_all(b"12345").unwrap();
    writer.write_all(b"67890").unwrap();
    assert!(writer.write_all(b"x").is_err());
    assert_eq!(writer.inner, b"1234567890");
}

#[test]
fn the_provider_is_installed_using_the_digest_on_the_release_page() {
    let fetch = FakeFetch::new("v0.8.1");
    fetch.publish_release(
        Tool::PotProvider,
        "v0.8.1",
        &[
            ("bgutil-pot-linux-x86_64", b"provider build"),
            ("bgutil-pot-linux-aarch64", b"other build"),
        ],
        true,
        false,
    );
    let dir = TempDir::new("provider");
    let outcome = run(
        &fetch,
        Tool::PotProvider,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
    )
    .unwrap();
    assert!(matches!(outcome, Outcome::Installed { ref tag, .. } if tag == "v0.8.1"));
    assert_eq!(
        fs::read(dir.path().join("bgutil-pot")).unwrap(),
        b"provider build"
    );
    let info = installed_info(dir.path(), Tool::PotProvider).unwrap();
    assert_eq!(info.sha256, sha256_hex(b"provider build"));
    assert!(leftovers(dir.path()).is_empty());
}

#[test]
fn the_api_is_used_when_the_page_shows_no_digest() {
    let fetch = FakeFetch::new("v0.8.1");
    fetch.publish_release(
        Tool::PotProvider,
        "v0.8.1",
        &[("bgutil-pot-linux-x86_64", b"provider build")],
        false,
        true,
    );
    let dir = TempDir::new("provider_api");
    let outcome = run(
        &fetch,
        Tool::PotProvider,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
    )
    .unwrap();
    assert!(matches!(outcome, Outcome::Installed { .. }));
}

#[test]
fn nothing_is_installed_without_a_published_digest() {
    let fetch = FakeFetch::new("v0.8.1");
    fetch.publish_release(
        Tool::PotProvider,
        "v0.8.1",
        &[("bgutil-pot-linux-x86_64", b"provider build")],
        false,
        false,
    );
    let dir = TempDir::new("provider_nodigest");
    let err = run(
        &fetch,
        Tool::PotProvider,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("No published SHA-256"), "{err}");
    assert_eq!(*fetch.downloads.borrow(), 0, "nothing was even downloaded");
    assert!(!dir.path().join("bgutil-pot").exists());
}

#[test]
fn a_release_that_changed_midway_is_reported() {
    let fetch = FakeFetch::new("v0.8.1");
    fetch.publish_release(
        Tool::PotProvider,
        "v0.8.1",
        &[("bgutil-pot-linux-x86_64", b"build")],
        false,
        false,
    );
    // The API already reports a newer release than the page we read.
    fetch.sums.borrow_mut().insert(
        release_api_url(POT_REPO),
        api_json("v0.9.0", &[("bgutil-pot-linux-x86_64", b"newer")]),
    );
    let dir = TempDir::new("provider_race");
    let err = run(
        &fetch,
        Tool::PotProvider,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("try again"), "{err}");
}

#[test]
fn the_plugin_zip_is_checked_and_stored_in_the_plugins_folder() {
    let good = make_zip(&[("yt_dlp_plugins/provider/getpot.py", b"print(1)")]);
    let fetch = FakeFetch::new("v0.8.1");
    fetch.publish_release(
        Tool::PotPlugin,
        "v0.8.1",
        &[("bgutil-ytdlp-pot-provider-rs.zip", &good)],
        true,
        false,
    );
    let dir = TempDir::new("plugin_ok");
    let verify = run_version_check(Tool::PotPlugin);
    let outcome = run(
        &fetch,
        Tool::PotPlugin,
        dir.path(),
        Mode::Setup { force: false },
        &verify,
    )
    .unwrap();
    assert!(matches!(outcome, Outcome::Installed { .. }));
    let stored = dir
        .path()
        .join("plugins")
        .join("bgutil-ytdlp-pot-provider-rs.zip");
    assert_eq!(fs::read(&stored).unwrap(), good);
    assert!(leftovers(&dir.path().join("plugins")).is_empty());

    // A zip without the plugin folder is refused.
    let bad = make_zip(&[("README.md", b"hello")]);
    let fetch = FakeFetch::new("v0.8.1");
    fetch.publish_release(
        Tool::PotPlugin,
        "v0.8.1",
        &[("bgutil-ytdlp-pot-provider-rs.zip", &bad)],
        true,
        false,
    );
    let dir = TempDir::new("plugin_bad");
    let err = run(
        &fetch,
        Tool::PotPlugin,
        dir.path(),
        Mode::Setup { force: false },
        &verify,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("yt_dlp_plugins"), "{err}");
    assert!(!dir
        .path()
        .join("plugins")
        .join("bgutil-ytdlp-pot-provider-rs.zip")
        .exists());
}

#[cfg(unix)]
#[test]
fn yt_dlp_is_only_told_about_the_provider_when_both_parts_exist() {
    let dir = TempDir::new("potargs");
    let dirs = dirs_at(dir.path());
    assert!(!pot_installed(&dirs));
    assert!(pot_args(&dirs).is_empty());

    write_exe(&dir.path().join("bgutil-pot"), b"x", true);
    assert!(pot_args(&dirs).is_empty(), "the plugin is missing");

    fs::create_dir_all(&dirs.plugins).unwrap();
    fs::write(
        dirs.plugins.join("bgutil-ytdlp-pot-provider-rs.zip"),
        b"zip",
    )
    .unwrap();
    assert!(pot_installed(&dirs));
    let args = pot_args(&dirs);
    assert_eq!(args[0], "--plugin-dirs");
    assert_eq!(args[1], dirs.plugins.to_string_lossy());
    assert_eq!(args[2], "--extractor-args");
    assert_eq!(
        args[3],
        format!(
            "youtubepot-bgutilcli:cli_path={}",
            dir.path().join("bgutil-pot").display()
        )
    );

    write_exe(&dir.path().join("bgutil-pot"), b"x", false);
    assert!(
        !pot_installed(&dirs),
        "a provider that cannot run does not count"
    );
}

#[test]
fn ffmpeg_and_ffprobe_come_out_of_the_tar_xz_together() {
    let archive = make_tar_xz(&[
        ("ffmpeg-n9.1-linux64-gpl/LICENSE.txt", b"license"),
        ("ffmpeg-n9.1-linux64-gpl/bin/ffmpeg", b"ffmpeg program"),
        ("ffmpeg-n9.1-linux64-gpl/bin/ffprobe", b"ffprobe program"),
        ("ffmpeg-n9.1-linux64-gpl/bin/ffplay", b"ffplay program"),
    ]);
    let fetch = FakeFetch::new("latest");
    fetch.publish_ffmpeg(&[("ffmpeg-n9.1-latest-linux64-gpl-9.1.tar.xz", &archive)]);
    let dir = TempDir::new("ffmpeg");

    let outcome = run(
        &fetch,
        Tool::Ffmpeg,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
    )
    .unwrap();
    assert!(matches!(outcome, Outcome::Installed { ref tag, .. } if tag == "latest"));
    assert_eq!(
        fs::read(dir.path().join("ffmpeg")).unwrap(),
        b"ffmpeg program"
    );
    assert_eq!(
        fs::read(dir.path().join("ffprobe")).unwrap(),
        b"ffprobe program"
    );
    assert!(
        !dir.path().join("ffplay").exists(),
        "only what subtitleify uses is kept"
    );
    assert!(
        leftovers(dir.path()).is_empty(),
        "the temporary .tar is gone too"
    );

    // Same build: up to date. A rebuilt "latest" (same tag, new bytes): replaced.
    assert_eq!(
        run(&fetch, Tool::Ffmpeg, dir.path(), Mode::Update, &accept_all).unwrap(),
        Outcome::UpToDate {
            tag: "latest".into()
        }
    );
    let rebuilt = make_tar_xz(&[
        ("ffmpeg-n9.1-linux64-gpl/bin/ffmpeg", b"ffmpeg v2"),
        ("ffmpeg-n9.1-linux64-gpl/bin/ffprobe", b"ffprobe v2"),
    ]);
    fetch.publish_ffmpeg(&[("ffmpeg-n9.1-latest-linux64-gpl-9.1.tar.xz", &rebuilt)]);
    let outcome = run(&fetch, Tool::Ffmpeg, dir.path(), Mode::Update, &accept_all).unwrap();
    assert!(matches!(outcome, Outcome::Installed { .. }));
    assert_eq!(fs::read(dir.path().join("ffmpeg")).unwrap(), b"ffmpeg v2");
    assert_eq!(fs::read(dir.path().join("ffprobe")).unwrap(), b"ffprobe v2");
}

#[test]
fn an_archive_missing_ffprobe_installs_nothing() {
    let archive = make_tar_xz(&[("ffmpeg-n9.1-linux64-gpl/bin/ffmpeg", b"ffmpeg program")]);
    let fetch = FakeFetch::new("latest");
    fetch.publish_ffmpeg(&[("ffmpeg-n9.1-latest-linux64-gpl-9.1.tar.xz", &archive)]);
    let dir = TempDir::new("ffmpeg_partial");
    let err = run(
        &fetch,
        Tool::Ffmpeg,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("does not contain"), "{err}");
    assert!(!dir.path().join("ffmpeg").exists());
    assert!(leftovers(dir.path()).is_empty());
}

#[test]
fn a_corrupt_tar_xz_is_rejected() {
    let junk = b"this is definitely not xz data".to_vec();
    let fetch = FakeFetch::new("latest");
    fetch.publish_ffmpeg(&[("ffmpeg-n9.1-latest-linux64-gpl-9.1.tar.xz", &junk)]);
    let dir = TempDir::new("ffmpeg_junk");
    let err = run(
        &fetch,
        Tool::Ffmpeg,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("not a valid .tar.xz"), "{err}");
    assert!(leftovers(dir.path()).is_empty());
}

#[test]
fn the_windows_ffmpeg_zip_is_unpacked_by_member_name() {
    let win = Platform::from_consts("windows", "x86_64").unwrap();
    let archive = make_zip(&[
        (
            "ffmpeg-n9.1-win64-gpl/bin/ffmpeg.exe",
            b"ffmpeg.exe program",
        ),
        (
            "ffmpeg-n9.1-win64-gpl/bin/ffprobe.exe",
            b"ffprobe.exe program",
        ),
        (
            "ffmpeg-n9.1-win64-gpl/bin/ffplay.exe",
            b"ffplay.exe program",
        ),
    ]);
    let fetch = FakeFetch::new("latest");
    fetch.publish_ffmpeg(&[("ffmpeg-n9.1-latest-win64-gpl-9.1.zip", &archive)]);
    let dir = TempDir::new("ffmpeg_win");
    let outcome = install(
        &fetch,
        Tool::Ffmpeg,
        win,
        dir.path(),
        Mode::Setup { force: false },
        &accept_all,
        &mut |_, _| {},
    )
    .unwrap();
    assert!(matches!(outcome, Outcome::Installed { .. }));
    assert_eq!(
        fs::read(dir.path().join("ffmpeg.exe")).unwrap(),
        b"ffmpeg.exe program"
    );
    assert!(dir.path().join("ffprobe.exe").exists());
    assert!(!dir.path().join("ffplay.exe").exists());
}
