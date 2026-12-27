//! A device's factory presets, read from the JSON bank the C++ devices embed, as the C++ reads it:
//! a preset is a name and a `params` object of numbers (booleans count as 0 and 1), anything else
//! is skipped rather than guessed at. Tags are optional. Values are held as `f32` and listed in the
//! order of their keys, as the C++ `std::map` lists them.

use std::collections::BTreeMap;
use std::ffi::CString;

use serde_json::Value;

pub struct Preset {
    pub name: CString,
    pub tags: Vec<CString>,
    pub values: Vec<(CString, f64)>,
}

#[derive(Default)]
pub struct Bank {
    pub presets: Vec<Preset>,
}

impl Bank {
    /// The presets in `json`; empty when it is not a bank (a broken file loses its presets, not the
    /// device).
    pub fn parse(json: &str) -> Bank {
        let Ok(root) = serde_json::from_str::<Value>(json) else {
            return Bank::default();
        };
        let Some(list) = root.get("presets").and_then(Value::as_array) else {
            return Bank::default();
        };
        Bank {
            presets: list.iter().filter_map(read_preset).collect(),
        }
    }
}

fn read_preset(v: &Value) -> Option<Preset> {
    let obj = v.as_object()?;
    let name = obj.get("name")?.as_str().filter(|n| !n.is_empty())?;
    let params = obj.get("params")?.as_object()?;
    let values: BTreeMap<&str, f32> = params
        .iter()
        .filter_map(|(k, v)| match v {
            Value::Number(n) => n.as_f64().map(|x| (k.as_str(), x as f32)),
            Value::Bool(b) => Some((k.as_str(), if *b { 1.0 } else { 0.0 })),
            _ => None,
        })
        .collect();
    if values.is_empty() {
        return None;
    }
    let tags = obj
        .get("tags")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|t| !t.is_empty())
                .filter_map(|t| CString::new(t).ok())
                .collect()
        })
        .unwrap_or_default();
    Some(Preset {
        name: CString::new(name).ok()?,
        tags,
        values: values
            .into_iter()
            .filter_map(|(k, v)| Some((CString::new(k).ok()?, f64::from(v))))
            .collect(),
    })
}

/// A preset as an editor sees it: plain strings.
#[derive(Clone, Debug, PartialEq)]
pub struct PresetInfo {
    pub name: String,
    pub tags: Vec<String>,
    /// (parameter key, plain value).
    pub values: Vec<(String, f64)>,
}

impl Preset {
    pub fn info(&self) -> PresetInfo {
        PresetInfo {
            name: self.name.to_string_lossy().into_owned(),
            tags: self
                .tags
                .iter()
                .map(|t| t.to_string_lossy().into_owned())
                .collect(),
            values: self
                .values
                .iter()
                .map(|(k, v)| (k.to_string_lossy().into_owned(), *v))
                .collect(),
        }
    }
}

/// The presets of a JSON bank, as an editor reads them.
pub fn parse_bank(json: &str) -> Vec<PresetInfo> {
    Bank::parse(json).presets.iter().map(Preset::info).collect()
}

/// The user's own presets of a device: one small bank file per preset, in
/// `<root>/<device id>/<name>.json`, the folder the C++ devices use, so both read the same ones.
pub mod user {
    use std::path::PathBuf;

    use super::{Bank, PresetInfo};

    /// `ZONUS_USER_PRESET_ROOT` when it names an absolute folder (tests point it at their own),
    /// else Zonus's presets folder in the user's application data.
    pub fn root() -> PathBuf {
        if let Some(p) = std::env::var_os("ZONUS_USER_PRESET_ROOT")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        {
            return p;
        }
        let data = if cfg!(target_os = "macos") {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library"))
        } else if cfg!(target_os = "windows") {
            std::env::var_os("APPDATA").map(PathBuf::from)
        } else {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        };
        data.unwrap_or_else(std::env::temp_dir)
            .join("Zonus")
            .join("Presets")
    }

    /// The folder of `device_id`'s user presets (it may not exist yet).
    pub fn dir(device_id: &str) -> PathBuf {
        root().join(if device_id.is_empty() {
            "unknown"
        } else {
            device_id
        })
    }

    /// A name as a file name: what a file system will not take is replaced.
    fn file_name(name: &str) -> String {
        let legal: String = name
            .chars()
            .map(|c| {
                if r#"\/:*?"<>|"#.contains(c) || c.is_control() {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        format!("{}.json", legal.trim())
    }

    /// The user's presets of `device_id`, in file-name order.
    pub fn list(device_id: &str) -> Vec<PresetInfo> {
        list_bank(device_id)
            .presets
            .iter()
            .map(super::Preset::info)
            .collect()
    }

    /// The same, as the bank the `presets/1` extension lists from.
    pub(crate) fn list_bank(device_id: &str) -> Bank {
        let Ok(entries) = std::fs::read_dir(dir(device_id)) else {
            return Bank::default();
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        files.sort();
        Bank {
            presets: files
                .iter()
                .filter_map(|f| std::fs::read_to_string(f).ok())
                .flat_map(|json| Bank::parse(&json).presets)
                .collect(),
        }
    }

    /// Saves `values` (every parameter) under `name`, replacing one of the same name.
    pub fn save(device_id: &str, name: &str, tags: &[String], values: &[(&str, f64)]) -> bool {
        if name.trim().is_empty() || values.is_empty() {
            return false;
        }
        let params: serde_json::Map<String, serde_json::Value> = values
            .iter()
            .map(|(k, v)| ((*k).to_string(), serde_json::json!(v)))
            .collect();
        let mut preset = serde_json::json!({ "name": name, "params": params });
        if !tags.is_empty() {
            preset["tags"] = serde_json::json!(tags);
        }
        let bank = serde_json::json!({ "presets": [preset] });
        let dir = dir(device_id);
        std::fs::create_dir_all(&dir).is_ok()
            && std::fs::write(
                dir.join(file_name(name)),
                serde_json::to_string_pretty(&bank).unwrap_or_default(),
            )
            .is_ok()
    }

    /// Deletes the user preset `name`; whether there was one.
    pub fn delete(device_id: &str, name: &str) -> bool {
        std::fs::remove_file(dir(device_id).join(file_name(name))).is_ok()
    }
}
