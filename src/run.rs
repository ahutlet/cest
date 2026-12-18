use std::collections::{BTreeMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use cest_uci::{Engine, Limit, Position, Timeouts};
use serde::{Deserialize, Serialize};

use crate::Result;
use crate::config::{self, EngineSpec, Extra};
use crate::hash::sha256_file;
use crate::positions::{self, Entry};
use crate::record::{self, Record};

#[derive(clap::Args)]
pub struct Args {
    /// Engines file
    #[arg(long, default_value = "engines.toml")]
    engines: PathBuf,
    /// Positions file (JSON lines)
    #[arg(long)]
    positions: PathBuf,
    /// Run directory; results are added to what it already holds
    #[arg(long)]
    out: PathBuf,
    /// Node limits, comma separated; each engine searches every position at each
    #[arg(long, value_delimiter = ',', conflicts_with = "depth")]
    nodes: Vec<u64>,
    /// A depth limit instead of node limits
    #[arg(long)]
    depth: Option<u32>,
    /// Lines to ask each engine for
    #[arg(long, default_value_t = 1)]
    multipv: u32,
    /// Only positions whose field has this value, as name=value; can be repeated
    #[arg(long = "where", value_name = "NAME=VALUE")]
    filters: Vec<String>,
    /// Only this engine; can be repeated
    #[arg(short = 'e', long = "engine", value_name = "NAME")]
    only: Vec<String>,
    /// Engines to run at once (default: one per logical CPU)
    #[arg(long)]
    workers: Option<usize>,
}

/// What a run directory was made with, so that later additions match.
#[derive(Serialize, Deserialize, PartialEq)]
pub struct Manifest {
    pub cest: String,
    pub positions: Source,
    pub limits: Vec<String>,
    pub multipv: u32,
    pub engines: BTreeMap<String, EngineInfo>,
}

#[derive(Serialize, Deserialize, PartialEq)]
pub struct Source {
    pub path: PathBuf,
    pub sha256: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct EngineInfo {
    pub family: Option<String>,
    pub id_name: Option<String>,
    pub id_author: Option<String>,
    pub files: Vec<(PathBuf, String)>,
    pub options_set: Vec<String>,
    pub options_declared: Vec<String>,
    pub node_scale: Option<f64>,
    pub restart: bool,
}

pub fn read_manifest(dir: &Path) -> Result<Manifest> {
    let path = dir.join("manifest.json");
    let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?)
}

/// A slice of the work: one engine at one limit over some positions.
struct Unit {
    engine: usize,
    limit: Limit,
    label: String,
    positions: Vec<usize>,
}

const CHUNK: usize = 50;

pub fn run(args: &Args) -> Result<bool> {
    let mut specs = config::load(&args.engines)?;
    if let Some(name) = args
        .only
        .iter()
        .find(|n| !specs.iter().any(|e| &e.name == *n))
    {
        return Err(format!("no engine named {name:?} in {}", args.engines.display()).into());
    }
    if !args.only.is_empty() {
        specs.retain(|e| args.only.contains(&e.name));
    }
    let limits: Vec<Limit> = match args.depth {
        Some(d) => vec![Limit::Depth(d)],
        None if args.nodes.is_empty() => return Err("give --nodes or --depth".into()),
        None => args.nodes.iter().map(|&n| Limit::Nodes(n)).collect(),
    };
    let entries = filtered(positions::load(&args.positions)?, &args.filters)?;
    if entries.is_empty() {
        return Err("no positions left after --where".into());
    }

    fs::create_dir_all(&args.out)?;
    let mut manifest = open_manifest(args, &limits)?;
    for spec in &specs {
        let info = describe(spec, args.multipv)?;
        match manifest.engines.get(&spec.name) {
            Some(old) if old.files != info.files => {
                return Err(format!(
                    "{} in {} was run with different files; use a new name or run directory",
                    spec.name,
                    args.out.display()
                )
                .into());
            }
            Some(_) => {}
            None => {
                manifest.engines.insert(spec.name.clone(), info);
            }
        }
    }
    fs::write(
        args.out.join("manifest.json"),
        serde_json::to_string_pretty(&manifest)?,
    )?;

    let done: HashSet<(String, String, String)> = record::load(&args.out)?
        .into_iter()
        .map(|r| (r.engine, r.limit, r.id))
        .collect();
    let mut units = Vec::new();
    for (e, spec) in specs.iter().enumerate() {
        for &limit in &limits {
            let label = label(limit);
            let todo: Vec<usize> = (0..entries.len())
                .filter(|&i| {
                    !done.contains(&(spec.name.clone(), label.clone(), entries[i].id.clone()))
                })
                .collect();
            for chunk in todo.chunks(CHUNK) {
                units.push(Unit {
                    engine: e,
                    limit,
                    label: label.clone(),
                    positions: chunk.to_vec(),
                });
            }
        }
    }
    let total: usize = units.iter().map(|u| u.positions.len()).sum();
    eprintln!(
        "{} engines, {} positions, {} limits: {} searches to do, {} already done",
        specs.len(),
        entries.len(),
        limits.len(),
        total,
        done.len()
    );
    if total == 0 {
        return Ok(true);
    }

    let workers = args
        .workers
        .unwrap_or_else(|| thread::available_parallelism().map_or(1, |n| n.get()))
        .clamp(1, units.len());
    let next = AtomicUsize::new(0);
    let failed: Vec<AtomicBool> = specs.iter().map(|_| AtomicBool::new(false)).collect();
    let errors = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel::<Record>();
    let out = record::results_path(&args.out);

    thread::scope(|scope| -> Result<()> {
        for _ in 0..workers {
            let tx = tx.clone();
            let (units, specs, entries, next, failed, errors) =
                (&units, &specs, &entries, &next, &failed, &errors);
            scope.spawn(move || {
                let mut current: Option<(usize, Engine)> = None;
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(unit) = units.get(i) else { break };
                    let spec = &specs[unit.engine];
                    if failed[unit.engine].load(Ordering::Relaxed) {
                        continue;
                    }
                    for &p in &unit.positions {
                        let entry = &entries[p];
                        match search(spec, unit, entry, args.multipv, &mut current) {
                            Ok(rec) => {
                                if tx.send(rec).is_err() {
                                    return;
                                }
                            }
                            Err(Failure::Start(e)) => {
                                errors.fetch_add(unit.positions.len(), Ordering::Relaxed);
                                eprintln!("{} did not start: {e}", spec.name);
                                failed[unit.engine].store(true, Ordering::Relaxed);
                                break;
                            }
                            Err(Failure::Search(e)) => {
                                current = None;
                                errors.fetch_add(1, Ordering::Relaxed);
                                eprintln!("{} at {} on {}: {e}", spec.name, unit.label, entry.id);
                            }
                        }
                    }
                }
            });
        }
        drop(tx);
        write_results(&out, rx, total)
    })?;

    let errors = errors.load(Ordering::Relaxed);
    for (spec, f) in specs.iter().zip(&failed) {
        if f.load(Ordering::Relaxed) {
            eprintln!("{} did not start and was skipped", spec.name);
        }
    }
    if errors > 0 {
        eprintln!("{errors} searches failed; run again to retry them");
    }
    Ok(errors == 0)
}

enum Failure {
    Start(Box<dyn std::error::Error>),
    Search(cest_uci::Error),
}

/// Searches one position, reusing the worker's engine when it is the right one.
fn search(
    spec: &EngineSpec,
    unit: &Unit,
    entry: &Entry,
    multipv: u32,
    current: &mut Option<(usize, Engine)>,
) -> std::result::Result<Record, Failure> {
    if spec.restart || current.as_ref().is_none_or(|(e, _)| *e != unit.engine) {
        let (engine, _) = spec
            .start(Timeouts::default(), &extras(multipv))
            .map_err(Failure::Start)?;
        *current = Some((unit.engine, engine));
    }
    let (_, engine) = current.as_mut().expect("started above");
    let limit = match unit.limit {
        Limit::Nodes(n) => Limit::Nodes(spec.scaled(n)),
        other => other,
    };
    engine.new_game().map_err(Failure::Search)?;
    let result = engine
        .search(&Position::from_fen(&entry.fen), limit)
        .map_err(Failure::Search)?;
    Ok(Record::new(
        &spec.name,
        &unit.label,
        &entry.id,
        &result,
        multipv,
    ))
}

fn extras(multipv: u32) -> Vec<Extra<'static>> {
    let mut extras = vec![Extra {
        name: "UCI_ShowWDL",
        value: "true".into(),
        required: false,
    }];
    if multipv > 1 {
        extras.push(Extra {
            name: "MultiPV",
            value: multipv.to_string(),
            required: true,
        });
    }
    extras
}

fn write_results(path: &Path, rx: mpsc::Receiver<Record>, total: usize) -> Result<()> {
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    let mut out = BufWriter::new(file);
    let start = Instant::now();
    let mut last_report = Instant::now();
    let mut written = 0usize;
    for rec in rx {
        serde_json::to_writer(&mut out, &rec)?;
        out.write_all(b"\n")?;
        written += 1;
        if last_report.elapsed() >= Duration::from_secs(30) || written == total {
            out.flush()?;
            let rate = written as f64 / start.elapsed().as_secs_f64();
            let left = (total - written) as f64 / rate.max(1e-9);
            eprintln!(
                "{written}/{total} searches, {rate:.1}/s, about {} min left",
                (left / 60.0).ceil()
            );
            last_report = Instant::now();
        }
    }
    out.flush()?;
    Ok(())
}

fn open_manifest(args: &Args, limits: &[Limit]) -> Result<Manifest> {
    let fresh = Manifest {
        cest: env!("CARGO_PKG_VERSION").to_string(),
        positions: Source {
            path: args.positions.clone(),
            sha256: sha256_file(&args.positions)?,
        },
        limits: limits.iter().map(|&l| label(l)).collect(),
        multipv: args.multipv,
        engines: BTreeMap::new(),
    };
    let path = args.out.join("manifest.json");
    if !path.exists() {
        return Ok(fresh);
    }
    let old = read_manifest(&args.out)?;
    if old.positions.sha256 != fresh.positions.sha256
        || old.limits != fresh.limits
        || old.multipv != fresh.multipv
    {
        return Err(format!(
            "{} was made with other positions, limits or MultiPV; use a new run directory",
            args.out.display()
        )
        .into());
    }
    Ok(old)
}

fn describe(spec: &EngineSpec, multipv: u32) -> Result<EngineInfo> {
    let files = spec.identity()?;
    let (engine, options_set) = spec
        .start(Timeouts::default(), &extras(multipv))
        .map_err(|e| format!("{}: {e}", spec.name))?;
    Ok(EngineInfo {
        family: spec.family.clone(),
        id_name: engine.name().map(str::to_string),
        id_author: engine.author().map(str::to_string),
        files,
        options_set,
        options_declared: engine.options().iter().map(|o| o.name.clone()).collect(),
        node_scale: spec.node_scale,
        restart: spec.restart,
    })
}

pub fn label(limit: Limit) -> String {
    match limit {
        Limit::Nodes(n) => format!("nodes {n}"),
        Limit::Depth(d) => format!("depth {d}"),
        Limit::MoveTime(t) => format!("movetime {}", t.as_millis()),
    }
}

fn filtered(entries: Vec<Entry>, filters: &[String]) -> Result<Vec<Entry>> {
    let mut wanted = Vec::new();
    for f in filters {
        let (name, value) = f
            .split_once('=')
            .ok_or_else(|| format!("--where {f}: use name=value"))?;
        wanted.push((name, value));
    }
    Ok(entries
        .into_iter()
        .filter(|e| {
            wanted.iter().all(|(name, value)| match e.field(name) {
                Some(serde_json::Value::String(s)) => s == value,
                Some(other) => {
                    serde_json::from_str::<serde_json::Value>(value).is_ok_and(|v| &v == other)
                }
                None => false,
            })
        })
        .collect())
}
