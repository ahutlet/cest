//! Neighbour-joining trees from a distance matrix, rooted at the midpoint
//! of the longest leaf-to-leaf path for drawing.

use std::collections::BTreeSet;

/// An unrooted tree. Nodes `0..leaves` are the taxa; the rest are internal.
#[derive(Clone, Debug)]
pub struct Tree {
    pub leaves: usize,
    /// (a, b, length) for every edge.
    pub edges: Vec<(usize, usize, f64)>,
}

/// Saitou and Nei's neighbour-joining. Negative branch lengths are set to 0.
pub fn neighbour_joining(dist: &[Vec<f64>]) -> Tree {
    let n = dist.len();
    let mut d: Vec<Vec<f64>> = dist.to_vec();
    let mut active: Vec<usize> = (0..n).collect();
    let mut edges = Vec::new();
    let mut next = n;
    // d is indexed by node; internal nodes get rows as they are made.
    let grow = |d: &mut Vec<Vec<f64>>, size: usize| {
        for row in d.iter_mut() {
            row.resize(size, 0.0);
        }
        d.resize(size, vec![0.0; size]);
    };
    while active.len() > 2 {
        let m = active.len() as f64;
        let r: Vec<f64> = active
            .iter()
            .map(|&i| active.iter().map(|&j| d[i][j]).sum())
            .collect();
        let mut best = (f64::INFINITY, 0, 1);
        for a in 0..active.len() {
            for b in a + 1..active.len() {
                let q = (m - 2.0) * d[active[a]][active[b]] - r[a] - r[b];
                if q < best.0 {
                    best = (q, a, b);
                }
            }
        }
        let (_, a, b) = best;
        let (i, j) = (active[a], active[b]);
        let u = next;
        next += 1;
        grow(&mut d, next);
        let li = (d[i][j] / 2.0 + (r[a] - r[b]) / (2.0 * (m - 2.0))).max(0.0);
        let lj = (d[i][j] - li).max(0.0);
        edges.push((u, i, li));
        edges.push((u, j, lj));
        for &k in &active {
            if k != i && k != j {
                let v = (d[i][k] + d[j][k] - d[i][j]) / 2.0;
                d[u][k] = v;
                d[k][u] = v;
            }
        }
        active.retain(|&k| k != i && k != j);
        active.push(u);
    }
    if let [x, y] = active[..] {
        edges.push((x, y, d[x][y].max(0.0)));
    }
    Tree { leaves: n, edges }
}

impl Tree {
    fn nodes(&self) -> usize {
        self.edges
            .iter()
            .map(|&(a, b, _)| a.max(b) + 1)
            .max()
            .unwrap_or(self.leaves)
    }

    fn adjacency(&self) -> Vec<Vec<(usize, f64)>> {
        let mut adj = vec![Vec::new(); self.nodes()];
        for &(a, b, l) in &self.edges {
            adj[a].push((b, l));
            adj[b].push((a, l));
        }
        adj
    }

    /// The taxa split off by each internal edge, as the side without taxon 0.
    pub fn splits(&self) -> BTreeSet<Vec<usize>> {
        let adj = self.adjacency();
        let mut out = BTreeSet::new();
        for &(a, b, _) in &self.edges {
            if a < self.leaves || b < self.leaves {
                continue;
            }
            let mut side = Vec::new();
            let mut stack = vec![(b, a)];
            while let Some((node, from)) = stack.pop() {
                if node < self.leaves {
                    side.push(node);
                }
                stack.extend(
                    adj[node]
                        .iter()
                        .filter(|&&(x, _)| x != from)
                        .map(|&(x, _)| (x, node)),
                );
            }
            if side.contains(&0) {
                side = (0..self.leaves).filter(|t| !side.contains(t)).collect();
            }
            side.sort_unstable();
            if side.len() > 1 && side.len() < self.leaves - 1 {
                out.insert(side);
            }
        }
        out
    }

    /// Lays the tree out for drawing: each node's distance from a root at
    /// the midpoint of the longest leaf-to-leaf path, its children, and the
    /// leaves in drawing order.
    pub fn rooted(&self) -> Rooted {
        let adj = self.adjacency();
        let far = |start: usize| -> (Vec<f64>, Vec<usize>) {
            let mut dist = vec![f64::NAN; adj.len()];
            let mut parent = vec![usize::MAX; adj.len()];
            dist[start] = 0.0;
            let mut stack = vec![start];
            while let Some(x) = stack.pop() {
                for &(y, l) in &adj[x] {
                    if dist[y].is_nan() {
                        dist[y] = dist[x] + l;
                        parent[y] = x;
                        stack.push(y);
                    }
                }
            }
            (dist, parent)
        };
        let leaf_max = |dist: &[f64]| {
            (0..self.leaves)
                .max_by(|&a, &b| dist[a].total_cmp(&dist[b]))
                .unwrap_or(0)
        };
        let a = leaf_max(&far(0).0);
        let (dist_a, parent) = far(a);
        let b = leaf_max(&dist_a);
        let half = dist_a[b] / 2.0;

        // Walk from b towards a until the midpoint lies on the edge just crossed.
        let mut node = b;
        while parent[node] != usize::MAX && dist_a[parent[node]] > half {
            node = parent[node];
        }
        let up = parent[node];
        let root = adj.len();
        let mut children = vec![Vec::new(); adj.len() + 1];
        let mut depth = vec![0.0; adj.len() + 1];
        let mut visit = Vec::new();
        if up == usize::MAX {
            // A single taxon.
            return Rooted {
                root: node,
                children,
                depth,
                order: vec![node],
            };
        }
        let (to_node, to_up) = (dist_a[node] - half, half - dist_a[up]);
        visit.push((node, root, to_node));
        visit.push((up, root, to_up));
        while let Some((x, from, len)) = visit.pop() {
            depth[x] = depth[from] + len;
            children[from].push(x);
            for &(y, l) in &adj[x] {
                let came_from = if from == root {
                    if x == node { up } else { node }
                } else {
                    from
                };
                if y != came_from {
                    visit.push((y, x, l));
                }
            }
        }
        let mut order = Vec::new();
        let mut stack = vec![root];
        while let Some(x) = stack.pop() {
            if x < self.leaves {
                order.push(x);
            }
            stack.extend(children[x].iter().rev());
        }
        Rooted {
            root,
            children,
            depth,
            order,
        }
    }
}

pub struct Rooted {
    pub root: usize,
    pub children: Vec<Vec<usize>>,
    pub depth: Vec<f64>,
    pub order: Vec<usize>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Distances on a known tree: ((A:1,B:2):3,(C:1,D:1):1).
    fn four() -> Vec<Vec<f64>> {
        vec![
            vec![0.0, 3.0, 6.0, 6.0],
            vec![3.0, 0.0, 7.0, 7.0],
            vec![6.0, 7.0, 0.0, 2.0],
            vec![6.0, 7.0, 2.0, 0.0],
        ]
    }

    #[test]
    fn recovers_an_additive_tree() {
        let tree = neighbour_joining(&four());
        assert_eq!(tree.splits(), BTreeSet::from([vec![2, 3]]));
        let total: f64 = tree.edges.iter().map(|e| e.2).sum();
        assert!((total - 9.0).abs() < 1e-9, "{:?}", tree.edges);
    }

    #[test]
    fn midpoint_root_and_leaf_order() {
        let rooted = neighbour_joining(&four()).rooted();
        let mut order = rooted.order.clone();
        assert_eq!(order.len(), 4);
        // A and B sit together, as do C and D.
        let pos = |t: usize| order.iter().position(|&x| x == t).unwrap() as i32;
        assert_eq!((pos(0) - pos(1)).abs(), 1);
        assert_eq!((pos(2) - pos(3)).abs(), 1);
        // The longest path is B to C or D (7); each lies 3.5 from the root.
        assert!((rooted.depth[1] - 3.5).abs() < 1e-9);
        order.sort_unstable();
        assert_eq!(order, [0, 1, 2, 3]);
    }
}
