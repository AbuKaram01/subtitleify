// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! The record of what `setup` / `update` installed.

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use super::Tool;
use crate::error::{Context, Result};

pub(super) const RECORD_FILE: &str = "tools.json";

/// What `setup`/`update` last installed for one tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// Release tag, e.g. `2026.12.12` or `v2.9.9`.
    pub tag: String,
    /// SHA-256 of the downloaded release file.
    pub sha256: String,
}

pub(super) fn read_record(dir: &Path) -> BTreeMap<String, Installed> {
    let mut out = BTreeMap::new();
    let Ok(text) = fs::read_to_string(dir.join(RECORD_FILE)) else {
        return out;
    };
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text) else {
        return out;
    };
    for (name, entry) in map {
        if let (Some(tag), Some(sha256)) = (
            entry.get("tag").and_then(Value::as_str),
            entry.get("sha256").and_then(Value::as_str),
        ) {
            out.insert(
                name,
                Installed {
                    tag: tag.to_string(),
                    sha256: sha256.to_string(),
                },
            );
        }
    }
    out
}

/// What was installed into `dir` (the `bin` folder) for `tool`, if the
/// record knows.
pub fn installed_info(dir: &Path, tool: Tool) -> Option<Installed> {
    read_record(dir).remove(tool.name())
}

pub(super) fn write_record(dir: &Path, record: &BTreeMap<String, Installed>) -> Result<()> {
    let mut map = serde_json::Map::new();
    for (name, info) in record {
        map.insert(
            name.clone(),
            json!({ "tag": info.tag, "sha256": info.sha256 }),
        );
    }
    let text = serde_json::to_string_pretty(&Value::Object(map)).map_err(|e| e.to_string())?;
    fs::write(dir.join(RECORD_FILE), text + "\n")
        .with_context(|| format!("Could not write {RECORD_FILE}"))
}
