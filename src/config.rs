use std::collections::HashSet;
use std::path::{Path, PathBuf};

use cest_uci::{Engine, Timeouts};
use serde::Deserialize;

use crate::Result;
use crate::hash::{find_program, sha256_file};

/// Threads and Hash are fixed so that results do not depend on the machine.
const DEFAULTS: [(&str, &str); 2] = [("Threads", "1"), ("Hash", "16")];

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
    /// Code lineage, such as "stockfish". Pairs from different families are
    /// the unrelated pairs the baseline is fitted on; engines without a
    /// family are left out of the fit.
    pub family: Option<String>,
    /// Files whose SHA-256 identifies the engine, such as a WASM build's
    /// script and module. The program itself when empty.
    #[serde(default)]
    pub files: Vec<PathBuf>,
    /// Start a new process for each position, for engines whose results
    /// depend on earlier searches even after `ucinewgame`.
    #[serde(default)]
    pub restart: bool,
    /// Multiplies every node limit, for engines whose nodes are worth far
    /// more than an alpha-beta engine's.
    pub node_scale: Option<f64>,
}

/// An option to set when starting an engine, beyond its own `options`.
pub struct Extra<'a> {
    pub name: &'a str,
    pub value: String,
    /// Fail if the engine lacks the option, rather than skip it.
    pub required: bool,
}

impl EngineSpec {
    pub fn command(&self) -> cest_uci::Command {
        cest_uci::Command {
            program: self.command.clone(),
            args: self.args.clone(),
            dir: self.dir.clone(),
        }
    }

    /// Each identifying file with its SHA-256.
    pub fn identity(&self) -> Result<Vec<(PathBuf, String)>> {
        let files = if self.files.is_empty() {
            vec![find_program(&self.command)?]
        } else {
            self.files.clone()
        };
        files
            .into_iter()
            .map(|f| sha256_file(&f).map(|h| (f, h)))
            .collect()
    }

    /// Starts the engine and sets Threads to 1 and Hash to 16 (unless its
    /// options say otherwise), then its options, then `extra`. Returns the
    /// engine, ready, and the options set as `name=value`.
    pub fn start(&self, timeouts: Timeouts, extra: &[Extra]) -> Result<(Engine, Vec<String>)> {
        let mut engine = Engine::start(&self.command(), timeouts)?;
        let given = self.option_values()?;
        let mut set = Vec::new();
        for (name, value) in DEFAULTS {
            let overridden = given.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
            if !overridden && engine.option(name).is_some() {
                engine.set_option(name, value)?;
                set.push(format!("{name}={value}"));
            }
        }
        for (name, value) in &given {
            engine.set_option(name, value)?;
            set.push(format!("{name}={value}"));
        }
        for extra in extra {
            if extra.required || engine.option(extra.name).is_some() {
                engine.set_option(extra.name, &extra.value)?;
                set.push(format!("{}={}", extra.name, extra.value));
            }
        }
        engine.ready()?;
        Ok((engine, set))
    }

    pub fn scaled(&self, nodes: u64) -> u64 {
        match self.node_scale {
            Some(scale) => ((nodes as f64 * scale).round() as u64).max(1),
            None => nodes,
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
        for file in engine.files.iter_mut().filter(|f| f.is_relative()) {
            *file = base.join(&*file);
        }
        if engine
            .node_scale
            .is_some_and(|s| !(s > 0.0 && s.is_finite()))
        {
            return Err(context(&format!(
                "engine {:?}: node_scale must be above 0",
                engine.name
            ))
            .into());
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
