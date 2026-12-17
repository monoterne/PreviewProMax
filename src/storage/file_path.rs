//! Sessions and launch requests keep ordinary paths as plain JSON strings.
//! Serde's native OsString representation also preserves non-Unicode names.
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub fn serialize<S: Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
    match path.to_str() {
        Some(text) => serializer.serialize_str(text),
        None => path.as_os_str().serialize(serializer),
    }
}

pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<PathBuf, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum SavedPath {
        Text(PathBuf),
        Native(OsString),
    }

    Ok(match SavedPath::deserialize(deserializer)? {
        SavedPath::Text(path) => path,
        SavedPath::Native(path) => path.into(),
    })
}
