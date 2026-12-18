//! Turns run results into pairwise similarity measurements.
//!
//! Every pair measurement is reported raw, with a bootstrap interval over
//! positions, and against the value expected for two unrelated engines
//! with the same general tendencies. The expectation is a least squares fit
//! on pairs of engines from different families (unrelated by declaration):
//!
//!   value = b0 + b1 * (c_a * c_b) + b2 * (1 - c_a) * (1 - c_b)
//!
//! where c is an engine's crowd agreement: the share of taste positions on
//! which it plays the move most other engines play. The two terms are the
//! chance that two independent engines both follow the crowd, and that
//! neither does (when they may still pick the same other move). Two engines
//! that each follow the crowd agree often without sharing anything; the fit
//! takes that out. In validation this separated known relatives from
//! unrelated pairs far better than fitting on trap accuracy.
//!
//! `excess` is the observed value less the expected one, and `z` is the
//! excess in units of the fit's residual standard deviation.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;

use serde::Serialize;

use crate::Result;
use crate::positions::{self, Entry};
use crate::record::{self, Record, Score};
use crate::rng::Rng;
use crate::run;
use crate::stats;
use crate::tree;

#[derive(clap::Args)]
pub struct Args {
    /// Suite the field run used
    #[arg(long)]
    suite: PathBuf,
    /// Run directory of the move probe. Give it more than once to combine runs
    /// made with the same node limits, such as one per set of positions
    #[arg(long, required = true)]
    field: Vec<PathBuf>,
    /// Variants file for the evaluation probes
    #[arg(long, requires = "eval")]
    variants: Option<PathBuf>,
    /// Run directory of the evaluation probe (depth 1 on the variants file)
    #[arg(long, requires = "variants")]
    eval: Option<PathBuf>,
    /// Positions to measure on
    #[arg(long, value_enum, default_value_t = Split::Main)]
    split: Split,
    /// Bootstrap resamples for the intervals and the tree's support values
    #[arg(long, default_value_t = 200)]
    bootstrap: usize,
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// Write the analysis as JSON here
    #[arg(long)]
    json: Option<PathBuf>,
    /// Write the report as HTML here
    #[arg(long)]
    html: Option<PathBuf>,
    /// Leave this engine out entirely, as if it had not been run; can be repeated
    #[arg(long = "skip", value_name = "NAME")]
    skip: Vec<String>,
    /// Replace engine names with codes in the output, hide ids, families and
    /// file hashes, and write which code is which engine to this file
    #[arg(long, value_name = "KEYFILE")]
    blind: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Split {
    /// Positions not held out
    Main,
    /// Only held-out positions
    Holdout,
    All,
}

#[derive(Serialize)]
pub struct Analysis {
    pub cest: String,
    pub split: Split,
    pub taste_positions: usize,
    pub trap_positions: usize,
    pub limits: Vec<String>,
    /// The limit the tree, closest matches and single-limit tables use.
    pub main_limit: usize,
    pub engines: Vec<EngineRow>,
    pub pairs: Vec<PairRow>,
    pub fits: Fits,
    pub tree: Option<TreeOut>,
    pub examples: Vec<Example>,
}

#[derive(Serialize)]
pub struct EngineRow {
    pub name: String,
    pub family: Option<String>,
    pub id_name: Option<String>,
    pub files: Vec<(PathBuf, String)>,
    /// Share of trap positions solved, per limit.
    pub accuracy: Vec<Option<f64>>,
    /// Share of taste positions where it played the move most other engines
    /// played, per limit. The baseline is fitted on this.
    pub crowd: Vec<Option<f64>>,
    /// Median log effective branching factor by depth, at the largest limit.
    pub search_profile: BTreeMap<u32, f64>,
    pub mirror_exact: Option<f64>,
    pub flip_exact: Option<f64>,
    /// Engines most like this one at the main limit, by taste z.
    pub closest: Vec<(String, f64)>,
}

#[derive(Serialize)]
pub struct PairRow {
    pub a: String,
    pub b: String,
    /// Whether the families say so; `None` if either has no family.
    pub related: Option<bool>,
    pub taste: Vec<Option<Metric>>,
    pub mistakes: Vec<Option<Metric>>,
    /// Share of positions where both searches were identical, per limit.
    pub replay: Vec<Option<f64>>,
    pub search_distance: Option<f64>,
    pub tactics: Option<Metric>,
    pub wdl: Option<Metric>,
    pub options: Option<f64>,
    pub eval: Option<Metric>,
    pub eval_delta: Option<Metric>,
}

#[derive(Clone, Serialize)]
pub struct Metric {
    pub value: f64,
    pub n: usize,
    pub lo: Option<f64>,
    pub hi: Option<f64>,
    pub expected: Option<f64>,
    pub excess: Option<f64>,
    pub z: Option<f64>,
}

#[derive(Clone, Serialize)]
pub struct Fit {
    pub coefficients: Vec<f64>,
    pub residual_sd: f64,
    pub pairs: usize,
}

#[derive(Default, Serialize)]
pub struct Fits {
    pub taste: Option<Fit>,
    pub mistakes: Option<Fit>,
    pub eval: Option<Fit>,
    pub eval_delta: Option<Fit>,
}

#[derive(Serialize)]
pub struct TreeOut {
    /// Node indices below `leaves` are engines (by position in `engines`).
    pub leaves: usize,
    pub root: usize,
    pub children: Vec<Vec<usize>>,
    pub depth: Vec<f64>,
    pub order: Vec<usize>,
    /// Share of bootstrap trees that have each internal node's group of engines.
    pub support: BTreeMap<usize, f64>,
}

#[derive(Serialize)]
pub struct Example {
    pub a: String,
    pub b: String,
    pub positions: Vec<SharedMistake>,
}

#[derive(Serialize)]
pub struct SharedMistake {
    pub id: String,
    pub fen: String,
    pub best: String,
    pub played: String,
}

const MIN_PAIRED: usize = 20;

/// A pair's evaluation figures: base score correlation and score-change correlation.
type EvalPair = (Option<Raw>, Option<Raw>);

pub fn run(args: &Args) -> Result<bool> {
    let mut analysis = analyze(args)?;
    if let Some(key) = &args.blind {
        let codes = blind(&mut analysis, args.seed);
        std::fs::write(key, serde_json::to_string_pretty(&codes)?)?;
    }
    if let Some(path) = &args.json {
        std::fs::write(path, serde_json::to_string_pretty(&analysis)?)?;
    }
    if let Some(path) = &args.html {
        std::fs::write(path, crate::report::render(&analysis))?;
    }
    if args.json.is_none() && args.html.is_none() {
        println!("{}", serde_json::to_string_pretty(&analysis)?);
    }
    Ok(true)
}

/// Renames every engine to a code (E01, E02, ...) in a shuffled order and
/// removes what would identify it. Returns code to name.
fn blind(a: &mut Analysis, seed: u64) -> BTreeMap<String, String> {
    let mut order: Vec<usize> = (0..a.engines.len()).collect();
    Rng::new(seed ^ 0xb11d).shuffle(&mut order);
    let mut code = HashMap::new();
    for (k, &e) in order.iter().enumerate() {
        code.insert(a.engines[e].name.clone(), format!("E{:02}", k + 1));
    }
    let rename = |name: &mut String| *name = code[name.as_str()].clone();
    for e in &mut a.engines {
        rename(&mut e.name);
        e.family = None;
        e.id_name = None;
        e.files.clear();
        for (other, _) in &mut e.closest {
            rename(other);
        }
    }
    for p in &mut a.pairs {
        rename(&mut p.a);
        rename(&mut p.b);
        p.related = None;
    }
    for ex in &mut a.examples {
        rename(&mut ex.a);
        rename(&mut ex.b);
    }
    // List engines by code so their order says nothing about families.
    let mut by_code: Vec<usize> = (0..a.engines.len()).collect();
    by_code.sort_by(|&x, &y| a.engines[x].name.cmp(&a.engines[y].name));
    let mut new_index = vec![0; by_code.len()];
    for (new, &old) in by_code.iter().enumerate() {
        new_index[old] = new;
    }
    let mut engines: Vec<Option<EngineRow>> = a.engines.drain(..).map(Some).collect();
    a.engines = by_code
        .iter()
        .map(|&old| engines[old].take().expect("each index once"))
        .collect();
    if let Some(t) = &mut a.tree {
        let leaf = |i: usize| if i < t.leaves { new_index[i] } else { i };
        for kids in &mut t.children {
            for k in kids.iter_mut() {
                *k = leaf(*k);
            }
        }
        for o in &mut t.order {
            *o = new_index[*o];
        }
        let old_depth = t.depth.clone();
        for (old, &new) in new_index.iter().enumerate() {
            t.depth[new] = old_depth[old];
        }
    }
    code.into_iter().map(|(name, c)| (c, name)).collect()
}

/// Positions of one set, with what each player chose.
struct Set {
    entries: Vec<Entry>,
    /// Consensus best move id, for trap positions.
    best: Vec<u32>,
    /// [limit][engine][position]
    moves: Vec<Vec<Vec<Option<u32>>>>,
}

pub fn analyze(args: &Args) -> Result<Analysis> {
    let mut manifest = merged_manifest(&args.field)?;
    for name in &args.skip {
        if manifest.engines.remove(name).is_none() {
            return Err(format!("--skip {name}: no such engine in the field runs").into());
        }
    }
    let mut names: Vec<&String> = manifest.engines.keys().collect();
    names.sort_by_key(|n| {
        (
            manifest.engines[*n].family.clone().unwrap_or_default(),
            (*n).clone(),
        )
    });
    let engine_index: HashMap<&str, usize> = names
        .iter()
        .enumerate()
        .map(|(i, n)| (n.as_str(), i))
        .collect();
    let ne = names.len();
    let limits = manifest.limits.clone();
    let nl = limits.len();
    let main_limit = nl / 2;
    let top = nl - 1;

    let keep = |e: &Entry| {
        let held = e
            .field("holdout")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        match args.split {
            Split::Main => !held,
            Split::Holdout => held,
            Split::All => true,
        }
    };
    let mut interner = Interner::default();
    let mut taste = Set {
        entries: Vec::new(),
        best: Vec::new(),
        moves: Vec::new(),
    };
    let mut trap = Set {
        entries: Vec::new(),
        best: Vec::new(),
        moves: Vec::new(),
    };
    for e in positions::load(&args.suite)? {
        if !keep(&e) {
            continue;
        }
        match e.str_field("set") {
            Some("taste") => taste.entries.push(e),
            Some("trap") => {
                let best = e
                    .str_field("best")
                    .ok_or_else(|| format!("trap {} has no best move", e.id))?;
                trap.best.push(interner.id(best));
                trap.entries.push(e);
            }
            _ => {}
        }
    }
    for set in [&mut taste, &mut trap] {
        set.moves = vec![vec![vec![None; set.entries.len()]; ne]; nl];
    }
    // Where each id lives: (is_trap, index).
    let mut index: HashMap<String, (bool, usize)> = HashMap::new();
    for (i, e) in taste.entries.iter().enumerate() {
        index.insert(e.id.clone(), (false, i));
    }
    for (i, e) in trap.entries.iter().enumerate() {
        index.insert(e.id.clone(), (true, i));
    }
    let material: HashMap<String, u32> = taste
        .entries
        .iter()
        .chain(&trap.entries)
        .map(|e| (e.id.clone(), material(&e.fen)))
        .collect();

    let npos = taste.entries.len() + trap.entries.len();
    let mut signature = vec![vec![vec![0u64; npos]; ne]; nl];
    let mut ratios: Vec<BTreeMap<u32, Vec<f64>>> = vec![BTreeMap::new(); ne];
    let mut solved_at: Vec<Vec<Option<u32>>> = vec![vec![None; trap.entries.len()]; ne];
    let mut wdl: Vec<HashMap<(i32, u32), [u32; 3]>> = vec![HashMap::new(); ne];
    let limit_index: HashMap<&str, usize> = limits
        .iter()
        .enumerate()
        .map(|(i, l)| (l.as_str(), i))
        .collect();

    let mut on_record = |r: Record| {
        let (Some(&e), Some(&l), Some(&(is_trap, p))) = (
            engine_index.get(r.engine.as_str()),
            limit_index.get(r.limit.as_str()),
            index.get(&r.id),
        ) else {
            return;
        };
        let mv = r.best.as_deref().map(|m| interner.id(m));
        let set = if is_trap { &mut trap } else { &mut taste };
        set.moves[l][e][p] = mv;
        let flat = if is_trap { taste.entries.len() + p } else { p };
        signature[l][e][flat] = signature_of(&r);
        if let Some(line) = r.lines.first()
            && let (Score::Cp(cp), Some(w)) = (line.score, line.wdl)
        {
            wdl[e].entry((cp, material[&r.id])).or_insert(w);
        }
        if l != top {
            return;
        }
        for pair in r.iterations.windows(2) {
            if let (Some(a), Some(b)) = (pair[0].nodes, pair[1].nodes)
                && a > 0
                && b > a
                && pair[1].depth == pair[0].depth + 1
            {
                ratios[e]
                    .entry(pair[1].depth)
                    .or_default()
                    .push((b as f64 / a as f64).ln());
            }
        }
        if is_trap {
            let best = interner.name(trap.best[p]);
            if r.best.as_deref() == Some(best) {
                let first = r
                    .iterations
                    .iter()
                    .rev()
                    .take_while(|it| it.mv == best)
                    .last()
                    .map(|it| it.depth);
                solved_at[e][p] = first;
            }
        }
    };
    for dir in &args.field {
        record::for_each(dir, &mut on_record)?;
    }

    let accuracy: Vec<Vec<Option<f64>>> = (0..nl)
        .map(|l| {
            (0..ne)
                .map(|e| {
                    let hits: Vec<f64> = trap.moves[l][e]
                        .iter()
                        .zip(&trap.best)
                        .filter_map(|(m, b)| m.map(|m| f64::from(u8::from(m == *b))))
                        .collect();
                    stats::mean(&hits)
                })
                .collect()
        })
        .collect();

    let families: Vec<Option<&str>> = names
        .iter()
        .map(|n| manifest.engines[*n].family.as_deref())
        .collect();
    let related = |a: usize, b: usize| match (families[a], families[b]) {
        (Some(x), Some(y)) => Some(x == y),
        _ => None,
    };
    let pairs: Vec<(usize, usize)> = (0..ne)
        .flat_map(|a| (a + 1..ne).map(move |b| (a, b)))
        .collect();

    // Bootstrap draws, shared by every pair so that intervals are comparable.
    let mut rng = Rng::new(args.seed);
    let draws = |n: usize, rng: &mut Rng| -> Vec<Vec<usize>> {
        (0..args.bootstrap)
            .map(|_| (0..n).map(|_| rng.below(n.max(1))).collect())
            .collect()
    };
    let taste_draws = draws(taste.entries.len(), &mut rng);
    let trap_draws = draws(trap.entries.len(), &mut rng);

    // Indicator per position: 1 counted as a match, 0 counted as not, -1 left out.
    let taste_ind = |l: usize, a: usize, b: usize| -> Vec<i8> {
        taste.moves[l][a]
            .iter()
            .zip(&taste.moves[l][b])
            .map(|(x, y)| match (x, y) {
                (Some(x), Some(y)) => i8::from(x == y),
                _ => -1,
            })
            .collect()
    };
    let mistake_ind = |l: usize, a: usize, b: usize| -> Vec<i8> {
        trap.moves[l][a]
            .iter()
            .zip(&trap.moves[l][b])
            .zip(&trap.best)
            .map(|((x, y), best)| match (x, y) {
                (Some(x), Some(y)) if x != best && y != best => i8::from(x == y),
                _ => -1,
            })
            .collect()
    };

    let mut taste_raw: Vec<Vec<Option<Raw>>> = vec![Vec::new(); nl];
    let mut mistakes_raw: Vec<Vec<Option<Raw>>> = vec![Vec::new(); nl];
    for l in 0..nl {
        for &(a, b) in &pairs {
            taste_raw[l].push(Raw::of(&taste_ind(l, a, b), &taste_draws));
            mistakes_raw[l].push(Raw::of(&mistake_ind(l, a, b), &trap_draws));
        }
    }

    let crowd: Vec<Vec<Option<f64>>> = (0..nl).map(|l| crowd_agreement(&taste.moves[l])).collect();
    // The two terms of the baseline for a pair: both follow the crowd, neither does.
    let strength = |l: usize, a: usize, b: usize| -> Option<(f64, f64)> {
        let (x, y) = (crowd[l][a]?, crowd[l][b]?);
        Some((x * y, (1.0 - x) * (1.0 - y)))
    };
    let fit_of = |raws: &[Vec<Option<Raw>>]| -> Option<Fit> {
        let mut x = Vec::new();
        let mut y = Vec::new();
        for (l, row) in raws.iter().enumerate() {
            for (k, &(a, b)) in pairs.iter().enumerate() {
                if let (Some(false), Some(raw), Some((m, d))) =
                    (related(a, b), &row[k], strength(l, a, b))
                {
                    x.push(vec![m, d]);
                    y.push(raw.value);
                }
            }
        }
        let (coefficients, residual_sd) = stats::least_squares(&x, &y)?;
        Some(Fit {
            coefficients,
            residual_sd,
            pairs: y.len(),
        })
    };
    let fits_taste = fit_of(&taste_raw);
    let fits_mistakes = fit_of(&mistakes_raw);

    let metric = |raw: &Raw, fit: Option<&Fit>, s: Option<(f64, f64)>| -> Metric {
        let expected = fit
            .zip(s)
            .map(|(f, (m, d))| f.coefficients[0] + f.coefficients[1] * m + f.coefficients[2] * d);
        let excess = expected.map(|e| raw.value - e);
        let z = excess.zip(fit).map(|(x, f)| x / f.residual_sd.max(1e-9));
        Metric {
            value: raw.value,
            n: raw.n,
            lo: raw.lo,
            hi: raw.hi,
            expected,
            excess,
            z,
        }
    };

    // Search profiles at the largest limit.
    let profiles: Vec<BTreeMap<u32, f64>> = ratios
        .iter()
        .map(|by_depth| {
            by_depth
                .iter()
                .filter(|(_, v)| v.len() >= 50)
                .filter_map(|(&d, v)| stats::quantile(v, 0.5).map(|m| (d, m)))
                .collect()
        })
        .collect();
    let profile_distance = |a: usize, b: usize| -> Option<f64> {
        let diffs: Vec<f64> = profiles[a]
            .iter()
            .filter_map(|(d, x)| profiles[b].get(d).map(|y| (x - y).powi(2)))
            .collect();
        (diffs.len() >= 4).then(|| stats::mean(&diffs).unwrap_or(0.0).sqrt())
    };

    let tactics = |a: usize, b: usize| -> Option<Metric> {
        let (xs, ys): (Vec<f64>, Vec<f64>) = solved_at[a]
            .iter()
            .zip(&solved_at[b])
            .filter_map(|(x, y)| Some((f64::from((*x)?), f64::from((*y)?))))
            .unzip();
        if xs.len() < 30 {
            return None;
        }
        Some(plain(stats::spearman(&xs, &ys)?, xs.len()))
    };

    let wdl_match = |a: usize, b: usize| -> Option<Metric> {
        let common: Vec<bool> = wdl[a]
            .iter()
            .filter_map(|(k, w)| wdl[b].get(k).map(|v| v == w))
            .collect();
        if common.len() < MIN_PAIRED {
            return None;
        }
        let hits = common.iter().filter(|&&x| x).count();
        Some(plain(hits as f64 / common.len() as f64, common.len()))
    };

    let option_sets: Vec<HashSet<String>> = names
        .iter()
        .map(|n| {
            manifest.engines[*n]
                .options_declared
                .iter()
                .map(|o| o.to_ascii_lowercase())
                .collect()
        })
        .collect();
    let jaccard = |a: usize, b: usize| -> Option<f64> {
        let union = option_sets[a].union(&option_sets[b]).count();
        (union > 0)
            .then(|| option_sets[a].intersection(&option_sets[b]).count() as f64 / union as f64)
    };

    let replay = |l: usize, a: usize, b: usize| -> Option<f64> {
        let both: Vec<bool> = signature[l][a]
            .iter()
            .zip(&signature[l][b])
            .filter(|(x, y)| **x != 0 && **y != 0)
            .map(|(x, y)| x == y)
            .collect();
        (both.len() >= MIN_PAIRED)
            .then(|| both.iter().filter(|&&s| s).count() as f64 / both.len() as f64)
    };

    let eval = match (&args.eval, &args.variants) {
        (Some(run), Some(variants)) => Some(EvalData::load(run, variants, &engine_index)?),
        _ => None,
    };
    let eval_raw: Vec<EvalPair> = pairs
        .iter()
        .map(|&(a, b)| match &eval {
            Some(ev) => (ev.base_corr(a, b), ev.delta_corr(a, b)),
            None => (None, None),
        })
        .collect();
    let eval_fit = |pick: fn(&EvalPair) -> &Option<Raw>| -> Option<Fit> {
        let mut x = Vec::new();
        let mut y = Vec::new();
        for (k, &(a, b)) in pairs.iter().enumerate() {
            if let (Some(false), Some(raw), Some((m, d))) = (
                related(a, b),
                pick(&eval_raw[k]),
                strength(main_limit, a, b),
            ) {
                x.push(vec![m, d]);
                y.push(raw.value);
            }
        }
        let (coefficients, residual_sd) = stats::least_squares(&x, &y)?;
        Some(Fit {
            coefficients,
            residual_sd,
            pairs: y.len(),
        })
    };
    let fits_eval = eval_fit(|p| &p.0);
    let fits_delta = eval_fit(|p| &p.1);

    let mut rows = Vec::new();
    for (k, &(a, b)) in pairs.iter().enumerate() {
        rows.push(PairRow {
            a: names[a].clone(),
            b: names[b].clone(),
            related: related(a, b),
            taste: (0..nl)
                .map(|l| {
                    taste_raw[l][k]
                        .as_ref()
                        .map(|r| metric(r, fits_taste.as_ref(), strength(l, a, b)))
                })
                .collect(),
            mistakes: (0..nl)
                .map(|l| {
                    mistakes_raw[l][k]
                        .as_ref()
                        .map(|r| metric(r, fits_mistakes.as_ref(), strength(l, a, b)))
                })
                .collect(),
            replay: (0..nl).map(|l| replay(l, a, b)).collect(),
            search_distance: profile_distance(a, b),
            tactics: tactics(a, b),
            wdl: wdl_match(a, b),
            options: jaccard(a, b),
            eval: eval_raw[k]
                .0
                .as_ref()
                .map(|r| metric(r, fits_eval.as_ref(), strength(main_limit, a, b))),
            eval_delta: eval_raw[k]
                .1
                .as_ref()
                .map(|r| metric(r, fits_delta.as_ref(), strength(main_limit, a, b))),
        });
    }

    // Closest engines by taste z at the main limit.
    let z_at = |row: &PairRow| row.taste[main_limit].as_ref().and_then(|m| m.z);
    let mut closest: Vec<Vec<(String, f64)>> = vec![Vec::new(); ne];
    for (k, &(a, b)) in pairs.iter().enumerate() {
        if let Some(z) = z_at(&rows[k]) {
            closest[a].push((names[b].clone(), z));
            closest[b].push((names[a].clone(), z));
        }
    }
    for c in &mut closest {
        c.sort_by(|x, y| y.1.total_cmp(&x.1));
        c.truncate(3);
    }

    let tree = fits_taste.as_ref().and_then(|fit| {
        build_tree(ne, &pairs, main_limit, &taste, &taste_draws, &|a, b| {
            strength(main_limit, a, b).map(|(m, d)| {
                fit.coefficients[0] + fit.coefficients[1] * m + fit.coefficients[2] * d
            })
        })
    });

    // Shared mistakes for the pairs that stand out most, to check by eye.
    let mut ranked: Vec<(f64, usize)> = rows
        .iter()
        .enumerate()
        .filter_map(|(k, r)| {
            r.mistakes[main_limit]
                .as_ref()
                .and_then(|m| m.z)
                .map(|z| (z, k))
        })
        .collect();
    ranked.sort_by(|x, y| y.0.total_cmp(&x.0));
    let examples = ranked
        .iter()
        .take(10)
        .map(|&(_, k)| {
            let (a, b) = pairs[k];
            let positions = (0..trap.entries.len())
                .filter_map(|p| {
                    let (x, y) = (trap.moves[main_limit][a][p]?, trap.moves[main_limit][b][p]?);
                    (x == y && x != trap.best[p]).then(|| SharedMistake {
                        id: trap.entries[p].id.clone(),
                        fen: trap.entries[p].fen.clone(),
                        best: interner.name(trap.best[p]).to_string(),
                        played: interner.name(x).to_string(),
                    })
                })
                .take(12)
                .collect();
            Example {
                a: names[a].clone(),
                b: names[b].clone(),
                positions,
            }
        })
        .collect();

    let engines = (0..ne)
        .map(|e| EngineRow {
            name: names[e].clone(),
            family: families[e].map(str::to_string),
            id_name: manifest.engines[names[e]].id_name.clone(),
            files: manifest.engines[names[e]].files.clone(),
            accuracy: (0..nl).map(|l| accuracy[l][e]).collect(),
            crowd: (0..nl).map(|l| crowd[l][e]).collect(),
            search_profile: profiles[e].clone(),
            mirror_exact: eval.as_ref().and_then(|ev| ev.symmetry(e, "mirror")),
            flip_exact: eval.as_ref().and_then(|ev| ev.symmetry(e, "flip")),
            closest: std::mem::take(&mut closest[e]),
        })
        .collect();

    Ok(Analysis {
        cest: env!("CARGO_PKG_VERSION").to_string(),
        split: args.split,
        taste_positions: taste.entries.len(),
        trap_positions: trap.entries.len(),
        limits,
        main_limit,
        engines,
        pairs: rows,
        fits: Fits {
            taste: fits_taste,
            mistakes: fits_mistakes,
            eval: fits_eval,
            eval_delta: fits_delta,
        },
        tree,
        examples,
    })
}

/// The manifests of several run directories as one. Their limits must match,
/// and an engine in more than one must have the same files in each.
fn merged_manifest(dirs: &[PathBuf]) -> Result<run::Manifest> {
    let (first, rest) = dirs.split_first().ok_or("no field run given")?;
    let mut merged = run::read_manifest(first)?;
    for dir in rest {
        let m = run::read_manifest(dir)?;
        if m.limits != merged.limits {
            return Err(format!(
                "{} has other limits than {}",
                dir.display(),
                first.display()
            )
            .into());
        }
        for (name, info) in m.engines {
            match merged.engines.get(&name) {
                Some(old) if old.files != info.files => {
                    return Err(format!("{name} has different files in {}", dir.display()).into());
                }
                Some(_) => {}
                None => {
                    merged.engines.insert(name, info);
                }
            }
        }
    }
    Ok(merged)
}

/// For each engine, the share of positions where its move is the most
/// common move among the other engines (ties count as a match).
/// `moves` is indexed [engine][position].
fn crowd_agreement(moves: &[Vec<Option<u32>>]) -> Vec<Option<f64>> {
    let positions = moves.first().map_or(0, Vec::len);
    let mut hits = vec![0usize; moves.len()];
    let mut seen = vec![0usize; moves.len()];
    for p in 0..positions {
        let mut count: HashMap<u32, usize> = HashMap::new();
        for m in moves.iter().filter_map(|e| e[p]) {
            *count.entry(m).or_default() += 1;
        }
        for (e, row) in moves.iter().enumerate() {
            let Some(mine) = row[p] else { continue };
            let others = |m: u32| count[&m] - usize::from(m == mine);
            let top = count.keys().map(|&m| others(m)).max().unwrap_or(0);
            if top == 0 {
                continue;
            }
            seen[e] += 1;
            hits[e] += usize::from(others(mine) == top);
        }
    }
    hits.iter()
        .zip(&seen)
        .map(|(&h, &n)| (n >= MIN_PAIRED).then(|| h as f64 / n as f64))
        .collect()
}

fn plain(value: f64, n: usize) -> Metric {
    Metric {
        value,
        n,
        lo: None,
        hi: None,
        expected: None,
        excess: None,
        z: None,
    }
}

/// A share over positions with its bootstrap interval.
#[derive(Clone)]
struct Raw {
    value: f64,
    n: usize,
    lo: Option<f64>,
    hi: Option<f64>,
    /// The value in each bootstrap resample, for the tree.
    resampled: Vec<f64>,
}

impl Raw {
    fn of(indicator: &[i8], draws: &[Vec<usize>]) -> Option<Raw> {
        let share = |idx: &mut dyn Iterator<Item = usize>| {
            let (mut hits, mut n) = (0usize, 0usize);
            for i in idx {
                if indicator[i] >= 0 {
                    n += 1;
                    hits += indicator[i] as usize;
                }
            }
            (n > 0).then(|| (hits as f64 / n as f64, n))
        };
        let (value, n) = share(&mut (0..indicator.len()))?;
        if n < MIN_PAIRED {
            return None;
        }
        let resampled: Vec<f64> = draws
            .iter()
            .filter_map(|d| share(&mut d.iter().copied()).map(|s| s.0))
            .collect();
        Some(Raw {
            value,
            n,
            lo: stats::quantile(&resampled, 0.025),
            hi: stats::quantile(&resampled, 0.975),
            resampled,
        })
    }
}

/// Neighbour-joining on taste disagreement less what strength explains:
/// d(a, b) = 1 - observed + expected. Support values come from the same
/// bootstrap resamples as the intervals.
fn build_tree(
    ne: usize,
    pairs: &[(usize, usize)],
    l: usize,
    taste: &Set,
    draws: &[Vec<usize>],
    expected: &dyn Fn(usize, usize) -> Option<f64>,
) -> Option<TreeOut> {
    if ne < 3 {
        return None;
    }
    let mut raw = HashMap::new();
    for &(a, b) in pairs {
        let ind: Vec<i8> = taste.moves[l][a]
            .iter()
            .zip(&taste.moves[l][b])
            .map(|(x, y)| match (x, y) {
                (Some(x), Some(y)) => i8::from(x == y),
                _ => -1,
            })
            .collect();
        raw.insert((a, b), (Raw::of(&ind, draws)?, expected(a, b)?));
    }
    let matrix = |value: &dyn Fn(&Raw) -> f64| -> Vec<Vec<f64>> {
        let mut d = vec![vec![0.0; ne]; ne];
        for (&(a, b), (r, e)) in &raw {
            let v = 1.0 - value(r) + e;
            d[a][b] = v;
            d[b][a] = v;
        }
        d
    };
    let main = tree::neighbour_joining(&matrix(&|r| r.value));
    let rooted = main.rooted();

    let mut counts: HashMap<Vec<usize>, usize> = HashMap::new();
    for i in 0..draws.len() {
        for split in
            tree::neighbour_joining(&matrix(&|r| r.resampled.get(i).copied().unwrap_or(r.value)))
                .splits()
        {
            *counts.entry(split).or_default() += 1;
        }
    }
    let mut support = BTreeMap::new();
    for node in ne..rooted.children.len() {
        let leaves = leaves_under(&rooted.children, node, ne);
        if leaves.len() < 2 || leaves.len() > ne - 2 {
            continue;
        }
        let side: Vec<usize> = if leaves.contains(&0) {
            (0..ne).filter(|t| !leaves.contains(t)).collect()
        } else {
            leaves
        };
        let c = counts.get(&side).copied().unwrap_or(0);
        support.insert(node, c as f64 / draws.len().max(1) as f64);
    }
    Some(TreeOut {
        leaves: ne,
        root: rooted.root,
        children: rooted.children,
        depth: rooted.depth,
        order: rooted.order,
        support,
    })
}

fn leaves_under(children: &[Vec<usize>], node: usize, leaves: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut stack = vec![node];
    while let Some(x) = stack.pop() {
        if x < leaves {
            out.push(x);
        }
        stack.extend(&children[x]);
    }
    out.sort_unstable();
    out
}

/// Identifies a search exactly: its move, node count and every iteration.
fn signature_of(r: &Record) -> u64 {
    let mut h = DefaultHasher::new();
    r.best.hash(&mut h);
    r.nodes.hash(&mut h);
    for it in &r.iterations {
        (it.depth, it.nodes, &it.mv, it.score.ordinal()).hash(&mut h);
    }
    h.finish().max(1)
}

/// Material on the board as Stockfish's WDL model counts it:
/// pawns 1, knights and bishops 3, rooks 5, queens 9.
fn material(fen: &str) -> u32 {
    fen.split(' ')
        .next()
        .unwrap_or("")
        .chars()
        .map(|c| match c.to_ascii_lowercase() {
            'p' => 1,
            'n' | 'b' => 3,
            'r' => 5,
            'q' => 9,
            _ => 0,
        })
        .sum()
}

#[derive(Default)]
struct Interner {
    ids: HashMap<String, u32>,
    names: Vec<String>,
}

impl Interner {
    fn id(&mut self, s: &str) -> u32 {
        if let Some(&id) = self.ids.get(s) {
            return id;
        }
        let id = self.names.len() as u32;
        self.names.push(s.to_string());
        self.ids.insert(s.to_string(), id);
        id
    }

    fn name(&self, id: u32) -> &str {
        &self.names[id as usize]
    }
}

/// Depth-1 scores on base positions and their edited copies.
struct EvalData {
    /// Base ids, and per engine the score of each id.
    bases: Vec<String>,
    variants: Vec<(String, String, String)>,
    scores: Vec<HashMap<String, i64>>,
}

impl EvalData {
    fn load(
        run: &std::path::Path,
        variants: &std::path::Path,
        engines: &HashMap<&str, usize>,
    ) -> Result<Self> {
        let mut bases = Vec::new();
        let mut edited = Vec::new();
        for e in positions::load(variants)? {
            match (
                e.str_field("set"),
                e.str_field("parent"),
                e.str_field("edit"),
            ) {
                (Some("base"), _, _) => bases.push(e.id.clone()),
                (Some("variant"), Some(parent), Some(edit)) => {
                    edited.push((e.id.clone(), parent.to_string(), edit.to_string()))
                }
                _ => {}
            }
        }
        let mut scores = vec![HashMap::new(); engines.len()];
        record::for_each(run, |r| {
            if let (Some(&e), Some(Score::Cp(cp))) = (
                engines.get(r.engine.as_str()),
                r.lines.first().map(|l| l.score),
            ) {
                scores[e].insert(r.id, i64::from(cp));
            }
        })?;
        Ok(EvalData {
            bases,
            variants: edited,
            scores,
        })
    }

    fn base_corr(&self, a: usize, b: usize) -> Option<Raw> {
        let (xs, ys): (Vec<f64>, Vec<f64>) = self
            .bases
            .iter()
            .filter_map(|id| {
                Some((
                    *self.scores[a].get(id)? as f64,
                    *self.scores[b].get(id)? as f64,
                ))
            })
            .unzip();
        correlation_raw(&xs, &ys, stats::spearman)
    }

    fn delta_corr(&self, a: usize, b: usize) -> Option<Raw> {
        let delta = |e: usize, id: &str, parent: &str| -> Option<f64> {
            let d = self.scores[e].get(id)? - self.scores[e].get(parent)?;
            Some(d.clamp(-1000, 1000) as f64)
        };
        let (xs, ys): (Vec<f64>, Vec<f64>) = self
            .variants
            .iter()
            .filter(|(_, _, edit)| edit != "mirror" && edit != "flip")
            .filter_map(|(id, parent, _)| Some((delta(a, id, parent)?, delta(b, id, parent)?)))
            .unzip();
        correlation_raw(&xs, &ys, stats::pearson)
    }

    /// Share of copies with this edit that score exactly what their base does.
    fn symmetry(&self, e: usize, edit: &str) -> Option<f64> {
        let same: Vec<f64> = self
            .variants
            .iter()
            .filter(|(_, _, ed)| ed == edit)
            .filter_map(|(id, parent, _)| {
                Some(f64::from(u8::from(
                    self.scores[e].get(id)? == self.scores[e].get(parent)?,
                )))
            })
            .collect();
        if same.len() < MIN_PAIRED {
            None
        } else {
            stats::mean(&same)
        }
    }
}

/// A correlation with its interval from resampling the pairs of values.
fn correlation_raw(xs: &[f64], ys: &[f64], f: fn(&[f64], &[f64]) -> Option<f64>) -> Option<Raw> {
    if xs.len() < MIN_PAIRED {
        return None;
    }
    let value = f(xs, ys)?;
    let mut rng = Rng::new(xs.len() as u64);
    let resampled: Vec<f64> = (0..200)
        .filter_map(|_| {
            let idx: Vec<usize> = (0..xs.len()).map(|_| rng.below(xs.len())).collect();
            let rx: Vec<f64> = idx.iter().map(|&i| xs[i]).collect();
            let ry: Vec<f64> = idx.iter().map(|&i| ys[i]).collect();
            f(&rx, &ry)
        })
        .collect();
    Some(Raw {
        value,
        n: xs.len(),
        lo: stats::quantile(&resampled, 0.025),
        hi: stats::quantile(&resampled, 0.975),
        resampled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crowd_agreement_counts_modal_moves_of_the_others() {
        // Three engines on 20 positions: A and B always play move 1, C plays
        // move 2 on even positions. A and B always match the others' most
        // common move; C only does where it played 1.
        let a = vec![Some(1); 20];
        let c: Vec<Option<u32>> = (0..20)
            .map(|p| Some(if p % 2 == 0 { 2 } else { 1 }))
            .collect();
        let crowd = crowd_agreement(&[a.clone(), a, c]);
        assert_eq!(crowd, [Some(1.0), Some(1.0), Some(0.5)]);
    }

    #[test]
    fn material_counts_both_sides() {
        assert_eq!(
            material("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1"),
            78
        );
        assert_eq!(material("8/8/8/8/8/8/8/K6k w - - 0 1"), 0);
    }

    #[test]
    fn raw_share_and_interval() {
        // 30 matches out of 40 counted positions; 10 left out.
        let mut ind = vec![1i8; 30];
        ind.extend([0; 10]);
        ind.extend([-1; 10]);
        let mut rng = Rng::new(3);
        let draws: Vec<Vec<usize>> = (0..100)
            .map(|_| (0..ind.len()).map(|_| rng.below(ind.len())).collect())
            .collect();
        let raw = Raw::of(&ind, &draws).unwrap();
        assert_eq!((raw.value, raw.n), (0.75, 40));
        let (lo, hi) = (raw.lo.unwrap(), raw.hi.unwrap());
        assert!(lo < 0.75 && hi > 0.75 && lo > 0.5 && hi < 0.95, "{lo} {hi}");
        assert!(
            Raw::of(&[1, 0, 1], &draws[..0]).is_none(),
            "too few positions"
        );
    }
}
