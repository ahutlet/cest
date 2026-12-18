//! The analysis as one self-contained HTML page: no scripts or styles are
//! fetched, so the file can be passed around and opened anywhere.

use std::fmt::Write;

use crate::analyze::{Analysis, Metric, PairRow};

pub fn render(a: &Analysis) -> String {
    let mut h = String::new();
    let order = engine_order(a);
    let limit = &a.limits[a.main_limit];
    let _ = write!(
        h,
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>CEST report</title>
<style>{STYLE}</style>
</head>
<body class="viz-root">
<main>
<h1>CEST report</h1>
<p class="sub">CEST {cest}. {engines} engines, {taste} taste and {trap} trap positions ({split} split), limits {limits}.
Pair figures below use {limit} unless a table says otherwise.</p>
"#,
        cest = esc(&a.cest),
        engines = a.engines.len(),
        taste = a.taste_positions,
        trap = a.trap_positions,
        split = match a.split {
            crate::analyze::Split::Main => "main",
            crate::analyze::Split::Holdout => "held-out",
            crate::analyze::Split::All => "full",
        },
        limits = esc(&a.limits.join(", ")),
        limit = esc(limit),
    );

    h.push_str(HOW_TO_READ);
    strength_table(&mut h, a, &order);
    if let Some(svg) = tree_svg(a) {
        let _ = write!(
            h,
            "<h2>Family tree</h2>\n<p class=\"sub\">Neighbour-joining on taste disagreement less what \
             strength explains, at {}. The number at each branch point is the share of bootstrap trees \
             (positions resampled) that contain the same group.</p>\n{svg}\n",
            esc(limit)
        );
    }
    heatmap(&mut h, a, &order, "Taste", "taste", |p| {
        p.taste[a.main_limit].as_ref()
    });
    heatmap(&mut h, a, &order, "Shared mistakes", "mistakes", |p| {
        p.mistakes[a.main_limit].as_ref()
    });
    pair_table(&mut h, a);
    replay_table(&mut h, a);
    symmetry_table(&mut h, a, &order);
    examples(&mut h, a);
    fits(&mut h, a);
    h.push_str("</main>\n<div id=\"tip\" role=\"tooltip\"></div>\n<script>");
    h.push_str(SCRIPT);
    h.push_str("</script>\n</body>\n</html>\n");
    h
}

const HOW_TO_READ: &str = r#"<h2>How to read this</h2>
<p>Each engine searched every position at fixed node counts on one thread. Taste is how often two engines
pick the same move in positions where several moves are about equally good. Shared mistakes is, among trap
positions that both engines get wrong, how often they choose the same wrong move. Engines that often play the
move most of the field plays agree with each other often, related or not, so each figure is compared with the
value expected for two unrelated engines with the same crowd agreement, fitted on pairs from different
families. z is how far above that expectation a pair sits, in units of the spread of unrelated pairs.
A high z says two engines play alike beyond what that explains. It does not say why: shared code, a
shared net and shared training data all raise it.</p>
"#;

fn strength_table(h: &mut String, a: &Analysis, order: &[usize]) {
    h.push_str(
        "<h2>Engines</h2>\n<p class=\"sub\">Accuracy is the share of trap positions solved. Crowd is the share of taste positions on which the engine played the move most other engines played, at the main limit; the baseline is fitted on it.</p>\n",
    );
    h.push_str("<div class=\"scroll\"><table><thead><tr><th>Engine</th><th>Family</th><th>Id</th>");
    for l in &a.limits {
        let _ = write!(h, "<th class=\"num\">{}</th>", esc(l));
    }
    h.push_str("<th class=\"num\">Crowd</th><th>Closest (taste z)</th></tr></thead><tbody>\n");
    for &e in order {
        let row = &a.engines[e];
        let _ = write!(
            h,
            "<tr><td>{}</td><td>{}</td><td>{}</td>",
            esc(&row.name),
            esc(row.family.as_deref().unwrap_or("")),
            esc(row.id_name.as_deref().unwrap_or(""))
        );
        for acc in &row.accuracy {
            let _ = write!(
                h,
                "<td class=\"num\">{}</td>",
                acc.map_or("".into(), |v| format!("{:.1}%", v * 100.0))
            );
        }
        let crowd = row.crowd.get(a.main_limit).copied().flatten();
        let _ = write!(
            h,
            "<td class=\"num\">{}</td>",
            crowd.map_or("".into(), |v| format!("{:.1}%", v * 100.0))
        );
        let closest: Vec<String> = row
            .closest
            .iter()
            .map(|(n, z)| format!("{} ({z:.1})", esc(n)))
            .collect();
        let _ = writeln!(h, "<td>{}</td></tr>", closest.join(", "));
    }
    h.push_str("</tbody></table></div>\n");
}

/// Bins of z above expectation; at or below 0 is neutral.
const BINS: [f64; 7] = [1.0, 2.0, 3.0, 5.0, 8.0, 12.0, f64::INFINITY];

fn bin(z: f64) -> usize {
    if z <= 0.0 {
        0
    } else {
        BINS.iter().position(|&b| z <= b).unwrap_or(6) + 1
    }
}

fn heatmap(
    h: &mut String,
    a: &Analysis,
    order: &[usize],
    title: &str,
    key: &str,
    pick: impl Fn(&PairRow) -> Option<&Metric>,
) {
    let n = order.len();
    let cell = 18.0;
    let label = 150.0;
    // Room on the right for the last column's slanted label.
    let size = label + cell * n as f64 + 10.0;
    let width = size + 80.0;
    let index = |name: &str| a.engines.iter().position(|e| e.name == name);
    let mut grid = vec![vec![None; a.engines.len()]; a.engines.len()];
    for p in &a.pairs {
        if let (Some(x), Some(y), Some(m)) = (index(&p.a), index(&p.b), pick(p)) {
            grid[x][y] = Some(m);
            grid[y][x] = Some(m);
        }
    }
    let _ = writeln!(
        h,
        "<h2>{title}</h2>\n<p class=\"sub\">z above the value expected from strength, at {}. Hover a cell for the figures; \
         the pair table below has them all.</p>",
        esc(&a.limits[a.main_limit])
    );
    let _ = write!(
        h,
        r#"<div class="scroll"><svg class="heat" width="{width}" height="{size}" viewBox="0 0 {width} {size}" role="img" aria-label="{title} z for each pair of engines">"#
    );
    for (i, &e) in order.iter().enumerate() {
        let pos = label + cell * i as f64 + cell / 2.0;
        let name = esc(&a.engines[e].name);
        let _ = write!(
            h,
            r#"<text class="lab" x="{}" y="{}" text-anchor="end" dominant-baseline="middle">{name}</text>"#,
            label - 6.0,
            pos
        );
        let _ = write!(
            h,
            r#"<text class="lab" transform="translate({pos},{}) rotate(-60)" text-anchor="start" dominant-baseline="middle">{name}</text>"#,
            label - 6.0
        );
    }
    for (i, &x) in order.iter().enumerate() {
        for (j, &y) in order.iter().enumerate() {
            if x == y {
                continue;
            }
            let (px, py) = (label + cell * j as f64 + 1.0, label + cell * i as f64 + 1.0);
            let tip = match grid[x][y] {
                Some(m) => format!(
                    "{} and {}: {} {:.1}% of {} (interval {}), expected {}, z {}",
                    a.engines[x].name,
                    a.engines[y].name,
                    key,
                    m.value * 100.0,
                    m.n,
                    interval(m),
                    m.expected
                        .map_or("n/a".into(), |e| format!("{:.1}%", e * 100.0)),
                    m.z.map_or("n/a".into(), |z| format!("{z:.1}"))
                ),
                None => format!(
                    "{} and {}: too few positions",
                    a.engines[x].name, a.engines[y].name
                ),
            };
            let class = match grid[x][y].and_then(|m| m.z) {
                Some(z) => format!("b{}", bin(z)),
                None => "na".into(),
            };
            let _ = write!(
                h,
                r#"<rect class="{class}" x="{px}" y="{py}" width="{w}" height="{w}" rx="2" data-tip="{}"/>"#,
                esc(&tip),
                w = cell - 2.0
            );
        }
    }
    h.push_str("</svg></div>\n<div class=\"legend\" aria-label=\"z bins\"><span><i class=\"b0\"></i>0 or below</span>");
    let mut lo = 0.0;
    for (k, &hi) in BINS.iter().enumerate() {
        let text = if hi.is_infinite() {
            format!("over {lo}")
        } else {
            format!("{lo} to {hi}")
        };
        let _ = write!(h, "<span><i class=\"b{}\"></i>{text}</span>", k + 1);
        lo = hi;
    }
    h.push_str("<span><i class=\"na\"></i>no figure</span></div>\n");
}

fn pair_table(h: &mut String, a: &Analysis) {
    let l = a.main_limit;
    let mut rows: Vec<&PairRow> = a.pairs.iter().collect();
    rows.sort_by(|x, y| {
        let z = |p: &PairRow| {
            p.taste[l]
                .as_ref()
                .and_then(|m| m.z)
                .unwrap_or(f64::NEG_INFINITY)
        };
        z(y).total_cmp(&z(x))
    });
    let _ = writeln!(
        h,
        "<h2>All pairs</h2>\n<p class=\"sub\">Sorted by taste z at {}. Intervals are 95% bootstrap intervals over positions. \
         Tactics is the rank correlation of the depths at which both engines found trap solutions; WDL is the share of \
         equal (score, material) readings that gave the same win/draw/loss figures; options is the overlap of UCI option \
         names; search is the distance between branching-factor profiles (0 is identical).</p>",
        esc(&a.limits[l])
    );
    h.push_str(
        "<div class=\"scroll\"><table><thead><tr><th>Engines</th><th>Families</th><th class=\"num\">Taste</th>\
         <th class=\"num\">Expected</th><th class=\"num\">z</th><th class=\"num\">Shared mistakes</th><th class=\"num\">n</th>\
         <th class=\"num\">z</th><th class=\"num\">Eval z</th><th class=\"num\">Eval change z</th><th class=\"num\">Tactics</th>\
         <th class=\"num\">WDL</th><th class=\"num\">Options</th><th class=\"num\">Search</th></tr></thead><tbody>\n",
    );
    for p in rows {
        let taste = p.taste[l].as_ref();
        let mistakes = p.mistakes[l].as_ref();
        let fam = match p.related {
            Some(true) => "same",
            Some(false) => "different",
            None => "unknown",
        };
        let _ = writeln!(
            h,
            "<tr><td>{} / {}</td><td>{fam}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td>\
             <td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td>\
             <td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td>\
             <td class=\"num\">{}</td></tr>",
            esc(&p.a),
            esc(&p.b),
            taste.map_or(String::new(), |m| format!(
                "{:.1}% ({})",
                m.value * 100.0,
                interval(m)
            )),
            taste
                .and_then(|m| m.expected)
                .map_or(String::new(), |e| format!("{:.1}%", e * 100.0)),
            fmt_z(taste),
            mistakes.map_or(String::new(), |m| format!("{:.1}%", m.value * 100.0)),
            mistakes.map_or(String::new(), |m| m.n.to_string()),
            fmt_z(mistakes),
            fmt_z(p.eval.as_ref()),
            fmt_z(p.eval_delta.as_ref()),
            p.tactics
                .as_ref()
                .map_or(String::new(), |m| format!("{:.2}", m.value)),
            p.wdl
                .as_ref()
                .map_or(String::new(), |m| format!("{:.0}%", m.value * 100.0)),
            p.options
                .map_or(String::new(), |v| format!("{:.0}%", v * 100.0)),
            p.search_distance
                .map_or(String::new(), |d| format!("{d:.3}")),
        );
    }
    h.push_str("</tbody></table></div>\n");
}

fn replay_table(h: &mut String, a: &Analysis) {
    let same: Vec<&PairRow> = a
        .pairs
        .iter()
        .filter(|p| p.replay.iter().flatten().any(|&r| r >= 0.5))
        .collect();
    h.push_str("<h2>Identical searches</h2>\n<p class=\"sub\">Pairs where at least half the searches at some limit matched \
                exactly: same move, node count and every iteration. That happens with the same code and the same net.</p>\n");
    if same.is_empty() {
        h.push_str("<p>No pair.</p>\n");
        return;
    }
    h.push_str("<div class=\"scroll\"><table><thead><tr><th>Engines</th>");
    for l in &a.limits {
        let _ = write!(h, "<th class=\"num\">{}</th>", esc(l));
    }
    h.push_str("</tr></thead><tbody>\n");
    for p in same {
        let _ = write!(h, "<tr><td>{} / {}</td>", esc(&p.a), esc(&p.b));
        for r in &p.replay {
            let _ = write!(
                h,
                "<td class=\"num\">{}</td>",
                r.map_or(String::new(), |v| format!("{:.1}%", v * 100.0))
            );
        }
        h.push_str("</tr>\n");
    }
    h.push_str("</tbody></table></div>\n");
}

fn symmetry_table(h: &mut String, a: &Analysis, order: &[usize]) {
    if a.engines
        .iter()
        .all(|e| e.mirror_exact.is_none() && e.flip_exact.is_none())
    {
        return;
    }
    h.push_str("<h2>Symmetry</h2>\n<p class=\"sub\">Share of positions whose depth-1 score is exactly the same after \
                mirroring the board left to right, or after swapping the colours. Exact equality after a mirror is \
                expected from nets whose inputs are mirrored by king position.</p>\n");
    h.push_str("<div class=\"scroll\"><table><thead><tr><th>Engine</th><th class=\"num\">Mirror</th><th class=\"num\">Colour flip</th></tr></thead><tbody>\n");
    for &e in order {
        let row = &a.engines[e];
        let pct = |v: Option<f64>| v.map_or(String::new(), |v| format!("{:.1}%", v * 100.0));
        let _ = writeln!(
            h,
            "<tr><td>{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td></tr>",
            esc(&row.name),
            pct(row.mirror_exact),
            pct(row.flip_exact)
        );
    }
    h.push_str("</tbody></table></div>\n");
}

fn examples(h: &mut String, a: &Analysis) {
    if a.examples.is_empty() {
        return;
    }
    h.push_str("<h2>Shared mistakes to check</h2>\n<p class=\"sub\">For the pairs with the highest shared-mistake z, \
                trap positions where both engines played the same move that the panel rejected. Each links to the \
                position on Lichess.</p>\n");
    for ex in &a.examples {
        let _ = writeln!(
            h,
            "<h3>{} / {}</h3>\n<ul class=\"fens\">",
            esc(&ex.a),
            esc(&ex.b)
        );
        for p in &ex.positions {
            let _ = writeln!(
                h,
                "<li><a href=\"https://lichess.org/analysis/standard/{}\">{}</a> played {}, panel {}</li>",
                esc(&p.fen.replace(' ', "_")),
                esc(&p.fen),
                esc(&p.played),
                esc(&p.best)
            );
        }
        h.push_str("</ul>\n");
    }
}

fn fits(h: &mut String, a: &Analysis) {
    h.push_str("<h2>Baselines</h2>\n<p class=\"sub\">Least squares fits on pairs from different families: \
                value = b0 + b1 &times; c<sub>a</sub>c<sub>b</sub> + b2 &times; (1 &minus; c<sub>a</sub>)(1 &minus; c<sub>b</sub>), where c is the share of taste positions on which an engine plays the move most other engines play: the chance that both follow the crowd, and that neither does.</p>\n<div class=\"scroll\"><table>\
                <thead><tr><th>Figure</th><th class=\"num\">b0</th><th class=\"num\">b1</th><th class=\"num\">b2</th>\
                <th class=\"num\">Residual SD</th><th class=\"num\">Pairs</th></tr></thead><tbody>\n");
    for (name, fit) in [
        ("Taste", &a.fits.taste),
        ("Shared mistakes", &a.fits.mistakes),
        ("Eval", &a.fits.eval),
        ("Eval change", &a.fits.eval_delta),
    ] {
        if let Some(f) = fit {
            let _ = writeln!(
                h,
                "<tr><td>{name}</td><td class=\"num\">{:.4}</td><td class=\"num\">{:.4}</td><td class=\"num\">{:.4}</td>\
                 <td class=\"num\">{:.4}</td><td class=\"num\">{}</td></tr>",
                f.coefficients[0], f.coefficients[1], f.coefficients[2], f.residual_sd, f.pairs
            );
        }
    }
    h.push_str("</tbody></table></div>\n");
}

fn tree_svg(a: &Analysis) -> Option<String> {
    let t = a.tree.as_ref()?;
    let row = 18.0;
    let width = 460.0;
    let label = 170.0;
    let max = t
        .order
        .iter()
        .map(|&l| t.depth[l])
        .fold(0.0f64, f64::max)
        .max(1e-9);
    let x = |node: usize| 10.0 + t.depth[node] / max * (width - label - 20.0);
    let mut y = vec![0.0; t.children.len()];
    for (i, &leaf) in t.order.iter().enumerate() {
        y[leaf] = 10.0 + row * i as f64 + row / 2.0;
    }
    // Children before parents, so each node's height is the middle of its children's.
    let mut post = Vec::new();
    let mut stack = vec![(t.root, false)];
    while let Some((node, done)) = stack.pop() {
        if done {
            post.push(node);
        } else {
            stack.push((node, true));
            stack.extend(t.children[node].iter().map(|&c| (c, false)));
        }
    }
    let span = |kids: &[usize], y: &[f64]| {
        kids.iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &c| {
                (lo.min(y[c]), hi.max(y[c]))
            })
    };
    for &node in &post {
        if !t.children[node].is_empty() {
            let (lo, hi) = span(&t.children[node], &y);
            y[node] = (lo + hi) / 2.0;
        }
    }
    let height = 20.0 + row * t.order.len() as f64;
    let mut s = format!(
        r#"<div class="scroll"><svg class="tree" width="{width}" height="{height}" viewBox="0 0 {width} {height}" role="img" aria-label="Family tree of the engines">"#
    );
    for &node in &post {
        let kids = &t.children[node];
        if kids.is_empty() {
            continue;
        }
        let (lo, hi) = span(kids, &y);
        let _ = write!(
            s,
            r#"<path class="edge" d="M{:.1},{lo:.1}V{hi:.1}"/>"#,
            x(node)
        );
        for &c in kids {
            let _ = write!(
                s,
                r#"<path class="edge" d="M{:.1},{:.1}H{:.1}"/>"#,
                x(node),
                y[c],
                x(c)
            );
        }
        if let Some(sup) = t.support.get(&node) {
            let _ = write!(
                s,
                r#"<text class="sup" x="{:.1}" y="{:.1}" text-anchor="end">{:.0}</text>"#,
                x(node) - 3.0,
                y[node] - 4.0,
                sup * 100.0
            );
        }
    }
    for &leaf in &t.order {
        let e = &a.engines[leaf];
        let _ = write!(
            s,
            r#"<text class="lab" x="{:.1}" y="{:.1}" dominant-baseline="middle">{}</text>"#,
            x(leaf) + 5.0,
            y[leaf],
            esc(&e.name)
        );
    }
    s.push_str("</svg></div>");
    Some(s)
}

fn engine_order(a: &Analysis) -> Vec<usize> {
    match &a.tree {
        Some(t) => t.order.clone(),
        None => (0..a.engines.len()).collect(),
    }
}

fn interval(m: &Metric) -> String {
    match (m.lo, m.hi) {
        (Some(lo), Some(hi)) => format!("{:.1} to {:.1}%", lo * 100.0, hi * 100.0),
        _ => "n/a".into(),
    }
}

fn fmt_z(m: Option<&Metric>) -> String {
    m.and_then(|m| m.z)
        .map_or(String::new(), |z| format!("{z:.1}"))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

const STYLE: &str = r#"
.viz-root {
  color-scheme: light;
  --surface-1: #ffffff; --page: #f9f9f9; --text-primary: #191919; --text-secondary: #666666;
  --grid: #e7e7e7; --axis: #c2c2c2; --neutral: #efefef; --border: rgba(11,11,11,0.10);
  --b1: #b6d5f8; --b2: #84b9f3; --b3: #519ced; --b4: #257de0; --b5: #1b64be; --b6: #0f4a96; --b7: #0e3d7e;
}
@media (prefers-color-scheme: dark) {
  :root:where(:not([data-theme="light"])) .viz-root {
    color-scheme: dark;
    --surface-1: #191919; --page: #0b0b0b; --text-primary: #efefef; --text-secondary: #9c9c9c;
    --grid: #303030; --axis: #474747; --neutral: #383838; --border: rgba(255,255,255,0.10);
    --b1: #0f4a96; --b2: #1757ac; --b3: #2370cd; --b4: #338ced; --b5: #6aabf1; --b6: #9dc8f7; --b7: #cce3fd;
  }
}
:root[data-theme="dark"] .viz-root {
  color-scheme: dark;
  --surface-1: #191919; --page: #0b0b0b; --text-primary: #efefef; --text-secondary: #9c9c9c;
  --grid: #303030; --axis: #474747; --neutral: #383838; --border: rgba(255,255,255,0.10);
  --b1: #0f4a96; --b2: #1757ac; --b3: #2370cd; --b4: #338ced; --b5: #6aabf1; --b6: #9dc8f7; --b7: #cce3fd;
}
body { margin: 0; background: var(--page); color: var(--text-primary);
  font: 15px/1.5 system-ui, -apple-system, "Segoe UI", sans-serif; }
main { max-width: 1100px; margin: 0 auto; padding: 24px; background: var(--surface-1); }
h1 { font-size: 26px; margin: 0 0 4px; }
h2 { font-size: 19px; margin: 32px 0 4px; }
h3 { font-size: 15px; margin: 16px 0 4px; }
.sub { color: var(--text-secondary); margin: 0 0 12px; }
.scroll { overflow-x: auto; }
table { border-collapse: collapse; font-size: 13px; }
th, td { padding: 4px 8px; border-bottom: 1px solid var(--grid); text-align: left; white-space: nowrap; }
th { color: var(--text-secondary); font-weight: 600; }
.num { text-align: right; font-variant-numeric: tabular-nums; }
svg text { fill: var(--text-primary); font-size: 11px; }
svg .lab { fill: var(--text-secondary); }
svg .sup { fill: var(--text-secondary); font-size: 9px; }
.edge { stroke: var(--axis); stroke-width: 2; fill: none; }
.heat rect:hover { stroke: var(--text-primary); stroke-width: 1.5; }
.b0 { fill: var(--neutral); background: var(--neutral); }
.b1 { fill: var(--b1); background: var(--b1); } .b2 { fill: var(--b2); background: var(--b2); }
.b3 { fill: var(--b3); background: var(--b3); } .b4 { fill: var(--b4); background: var(--b4); }
.b5 { fill: var(--b5); background: var(--b5); } .b6 { fill: var(--b6); background: var(--b6); }
.b7 { fill: var(--b7); background: var(--b7); }
.na { fill: none; stroke: var(--grid); background: none; border: 1px solid var(--grid); }
.legend { display: flex; flex-wrap: wrap; gap: 12px; font-size: 12px; color: var(--text-secondary); margin: 8px 0; }
.legend i { display: inline-block; width: 12px; height: 12px; border-radius: 2px; margin-right: 4px; vertical-align: -2px; }
.fens { font-size: 12px; font-family: ui-monospace, monospace; }
a { color: var(--b4); }
#tip { position: fixed; pointer-events: none; display: none; max-width: 360px; padding: 6px 8px; font-size: 12px;
  background: var(--surface-1); color: var(--text-primary); border: 1px solid var(--border); border-radius: 4px;
  box-shadow: 0 2px 8px rgba(0,0,0,0.15); }
"#;

const SCRIPT: &str = r#"
const tip = document.getElementById("tip");
document.addEventListener("pointermove", (e) => {
  const t = e.target.closest ? e.target.closest("[data-tip]") : null;
  if (!t) { tip.style.display = "none"; return; }
  tip.textContent = t.getAttribute("data-tip");
  tip.style.display = "block";
  const x = Math.min(e.clientX + 12, window.innerWidth - tip.offsetWidth - 8);
  tip.style.left = x + "px";
  tip.style.top = (e.clientY + 14) + "px";
});
"#;
