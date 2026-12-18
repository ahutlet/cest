use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::Result;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    engine: Vec<EngineSpec>,
}

/// One `[[engine]]` entry of an engines file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineSpec {
    pub name: String,
    pub command: PathBuf,
    #[serde(default)]
    pub args: Vec<String>,
    pub dir: Option<PathBuf>,
    #[serde(default)]
    pub options: toml::Table,
}

impl EngineSpec {
    pub fn command(&self) -> cest_uci::Command {
        cest_uci::Command {
            program: self.command.clone(),
            args: self.args.clone(),
            dir: self.dir.clone(),
        }
    }

    /// The options in file order, with values as the engine will read them.
    pub fn option_values(&self) -> Result<Vec<(String, String)>> {
        self.options
            .iter()
            .map(|(name, value)| {
                let value = match value {
                    toml::Value::String(s) => s.clone(),
                    toml::Value::Integer(i) => i.to_string(),
                    toml::Value::Float(x) => x.to_string(),
                    toml::Value::Boolean(b) => b.to_string(),
                    _ => {
                        return Err(format!(
                            "engine {:?}, option {name:?}: use a string, a number or true/false",
                            self.name
                        )
                        .into());
                    }
                };
                Ok((name.clone(), value))
            })
            .collect()
    }
}

/// Reads an engines file. A command or dir with a directory in it is taken
/// relative to the file; a bare program name is left for the PATH lookup.
pub fn load(path: &Path) -> Result<Vec<EngineSpec>> {
    let context = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let text = std::fs::read_to_string(path).map_err(|e| context(&e))?;
    let file: File = toml::from_str(&text).map_err(|e| context(&e))?;
    if file.engine.is_empty() {
        return Err(context(&"no [[engine]] entries").into());
    }

    let base = path.parent().unwrap_or(Path::new(""));
    let mut names = HashSet::new();
    let mut engines = file.engine;
    for engine in &mut engines {
        if !names.insert(engine.name.clone()) {
            return Err(context(&format!("engine {:?} is listed twice", engine.name)).into());
        }
        if engine.command.is_relative() && engine.command.components().count() > 1 {
            engine.command = base.join(&engine.command);
        }
        if let Some(dir) = engine.dir.as_mut().filter(|d| d.is_relative()) {
            *dir = base.join(&*dir);
        }
    }
    Ok(engines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<Vec<EngineSpec>> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let call = CALLS.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("cest-config-{}-{call}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("engines.toml");
        std::fs::write(&path, text)?;
        let engines = load(&path);
        std::fs::remove_dir_all(&dir)?;
        engines
    }

    #[test]
    fn paths_and_options() {
        let engines = parse(
            r#"
            [[engine]]
            name = "a"
            command = "stockfish"

            [[engine]]
            name = "b"
            command = "bin/b"
            dir = "work"
            options = { Hash = 64, "Move Overhead" = 0, Ponder = false, EvalFile = "x.nnue" }
            "#,
        )
        .unwrap();
        assert_eq!(engines[0].command, Path::new("stockfish"));
        assert!(engines[1].command.ends_with("bin/b") && engines[1].command.is_absolute());
        assert!(engines[1].dir.as_ref().unwrap().is_absolute());
        let values = engines[1].option_values().unwrap();
        assert_eq!(
            values,
            [
                ("Hash".to_string(), "64".to_string()),
                ("Move Overhead".to_string(), "0".to_string()),
                ("Ponder".to_string(), "false".to_string()),
                ("EvalFile".to_string(), "x.nnue".to_string()),
            ]
        );
    }

    #[test]
    fn mistakes_are_reported() {
        let twice = "[[engine]]\nname = \"a\"\ncommand = \"x\"\n[[engine]]\nname = \"a\"\ncommand = \"y\"\n";
        assert!(
            parse(twice)
                .unwrap_err()
                .to_string()
                .contains("listed twice")
        );
        let typo = "[[engine]]\nname = \"a\"\ncomand = \"x\"\n";
        assert!(parse(typo).unwrap_err().to_string().contains("comand"));
        assert!(parse("").unwrap_err().to_string().contains("no [[engine]]"));
    }
}
