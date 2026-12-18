use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::Result;
use crate::hash::sha256_hex;

/// One line of a positions file (JSON lines). Fields other than `id` and
/// `fen` are carried along unchanged.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub fen: String,
    #[serde(flatten)]
    pub fields: serde_json::Map<String, serde_json::Value>,
}

impl Entry {
    pub fn new(fen: String) -> Self {
        Entry {
            id: id_of(&fen),
            fen,
            fields: Default::default(),
        }
    }

    pub fn field(&self, name: &str) -> Option<&serde_json::Value> {
        self.fields.get(name)
    }

    pub fn str_field(&self, name: &str) -> Option<&str> {
        self.field(name).and_then(|v| v.as_str())
    }
}

/// The first 16 hex digits of the SHA-256 of the FEN without its move
/// counters, so the same position from two games gets the same id.
pub fn id_of(fen: &str) -> String {
    let key: Vec<&str> = fen.split_ascii_whitespace().take(4).collect();
    sha256_hex(key.join(" ").as_bytes())[..16].to_string()
}

pub fn load(path: &Path) -> Result<Vec<Entry>> {
    let context = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let file = std::fs::File::open(path).map_err(|e| context(&e))?;
    let mut entries = Vec::new();
    let mut ids = HashSet::new();
    for (n, line) in BufReader::new(file).lines().enumerate() {
        let line = line.map_err(|e| context(&e))?;
        if line.trim().is_empty() {
            continue;
        }
        let entry: Entry =
            serde_json::from_str(&line).map_err(|e| context(&format!("line {}: {e}", n + 1)))?;
        if !ids.insert(entry.id.clone()) {
            return Err(context(&format!("line {}: id {} appears twice", n + 1, entry.id)).into());
        }
        entries.push(entry);
    }
    Ok(entries)
}

pub fn write_line(out: &mut impl Write, entry: &Entry) -> Result<()> {
    serde_json::to_writer(&mut *out, entry)?;
    out.write_all(b"\n")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_ignores_move_counters() {
        let a = id_of("8/8/8/8/8/8/8/K6k w - - 0 1");
        assert_eq!(a, id_of("8/8/8/8/8/8/8/K6k w - - 12 40"));
        assert_ne!(a, id_of("8/8/8/8/8/8/8/K6k b - - 0 1"));
        assert_eq!(a.len(), 16);
    }

    #[test]
    fn extra_fields_round_trip() {
        let line = r#"{"id":"x","fen":"8/8/8/8/8/8/8/K6k w - - 0 1","set":"trap","best":"a1a2"}"#;
        let entry: Entry = serde_json::from_str(line).unwrap();
        assert_eq!(entry.str_field("set"), Some("trap"));
        assert_eq!(serde_json::to_string(&entry).unwrap(), line);
    }
}
