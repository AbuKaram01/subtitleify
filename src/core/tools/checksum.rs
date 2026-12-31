// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! SHA-256 digests: hashing files and reading the lists releases publish.

use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use super::assets::ffmpeg_flavour;
use super::Platform;
use crate::error::{Error, Result};

/// Lowercase hex SHA-256 of `bytes` (tests only; real files are hashed by
/// [`sha256_file`]).
#[cfg(test)]
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// Lowercase hex SHA-256 of a file, read in chunks.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

/// Lower-case hexadecimal text for `bytes`.
pub(super) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;

    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut text, byte| {
            // Writing to a `String` cannot fail.
            let _ = write!(text, "{byte:02x}");
            text
        })
}

pub(super) fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// Finds the checksum for `file` in `sha256sum`-style text (`<hash>  <name>`,
/// with an optional `*` before the name for binary mode). Returns it
/// lowercased, or `None` if the file isn't listed or the hash isn't 64 hex
/// digits.
pub fn parse_checksum(text: &str, file: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(hash), Some(name)) = (parts.next(), parts.next()) else {
            continue;
        };
        if name.trim_start_matches('*') == file {
            return is_sha256(hash).then(|| hash.to_ascii_lowercase());
        }
    }
    None
}

/// File names and SHA-256 digests shown on a GitHub release page
/// (`…/releases/expanded_assets/<tag>`), which lists `sha256:<hex>` beside
/// every asset. The page is read, not the API, because the API only allows
/// 60 requests an hour per address (a shared office or VPN address runs out
/// quickly).
pub fn parse_release_page(html: &str) -> Vec<(String, String)> {
    let link = Regex::new(r#"href="[^"]*/releases/download/[^/"]+/([^"]+)""#).unwrap();
    let digest = Regex::new(r"sha256:([0-9a-fA-F]{64})").unwrap();
    let links: Vec<(usize, usize, String)> = link
        .captures_iter(html)
        .map(|c| {
            let whole = c.get(0).unwrap();
            (whole.start(), whole.end(), c[1].to_string())
        })
        .collect();

    let mut out = Vec::new();
    for (k, (_, end, name)) in links.iter().enumerate() {
        let next_start = links.get(k + 1).map_or(html.len(), |link| link.0);
        if let Some(m) = digest.captures(&html[*end..next_start]) {
            out.push((name.clone(), m[1].to_ascii_lowercase()));
        }
    }
    out
}

/// The tag and the `(file, sha256)` pairs of a GitHub API "release" answer
/// (`assets[].digest` is `sha256:<hex>`).
pub fn parse_release_api(json: &str) -> Result<(String, Vec<(String, String)>)> {
    let value: Value =
        serde_json::from_str(json).map_err(|e| format!("unreadable GitHub answer: {e}"))?;
    let Some(tag) = value.get("tag_name").and_then(Value::as_str) else {
        let why = value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("no release information");
        return Err(Error::new(why));
    };
    let mut out = Vec::new();
    for asset in value
        .get("assets")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
    {
        let name = asset.get("name").and_then(Value::as_str);
        let digest = asset
            .get("digest")
            .and_then(Value::as_str)
            .and_then(|d| d.strip_prefix("sha256:"));
        if let (Some(name), Some(digest)) = (name, digest) {
            if is_sha256(digest) {
                out.push((name.to_string(), digest.to_ascii_lowercase()));
            }
        }
    }
    Ok((tag.to_string(), out))
}

pub(super) fn digest_for(list: &[(String, String)], file: &str) -> Option<String> {
    list.iter().find(|(n, _)| n == file).map(|(_, d)| d.clone())
}

/// Picks the ffmpeg build to install from BtbN's `checksums.sha256`: the
/// newest numbered release branch (`ffmpeg-n9.1-latest-linux64-gpl-9.1…`),
/// or the `master` build if there is none. Returns the file name and its
/// SHA-256.
pub fn pick_ffmpeg_asset(sums: &str, platform: Platform) -> Option<(String, String)> {
    let (plat, ext, _) = ffmpeg_flavour(platform)?;
    let ext_pattern = ext.replace('.', r"\.");
    let branch = Regex::new(&format!(
        r"^ffmpeg-n(\d+)\.(\d+)-latest-{plat}-gpl-\d+\.\d+\.{ext_pattern}$"
    ))
    .ok()?;

    let mut best: Option<((u32, u32), String)> = None;
    for line in sums.lines() {
        let Some(name) = line.split_whitespace().nth(1) else {
            continue;
        };
        let name = name.trim_start_matches('*');
        if let Some(c) = branch.captures(name) {
            let version = (c[1].parse().ok()?, c[2].parse().ok()?);
            if best.as_ref().is_none_or(|(v, _)| version > *v) {
                best = Some((version, name.to_string()));
            }
        }
    }
    let file = match best {
        Some((_, file)) => file,
        None => format!("ffmpeg-master-latest-{plat}-gpl.{ext}"),
    };
    let sha = parse_checksum(sums, &file)?;
    Some((file, sha))
}
