//! Graph metrics: structural entropy via Kirchhoff's Matrix Tree Theorem.
//!
//! Graph entropy is defined as `H(G) = ln(t(G))` where `t(G)` is the number
//! of undirected spanning trees. Directed edges are treated as undirected
//! (symmetric) for this computation, since dependency graphs are typically
//! DAGs and the undirected interpretation captures structural complexity.
//!
//! The computation uses the classical Kirchhoff Matrix Tree Theorem:
//!
//! 1. Build the **undirected Laplacian** `L = D - A` (where `A` is the
//!    symmetric adjacency matrix and `D` is the diagonal degree matrix).
//! 2. Delete one row and column to get an `(n-1)×(n-1)` cofactor matrix.
//! 3. `t(G) = |det(L')|` — the absolute value of the determinant.
//! 4. `H = ln(t(G))`.
//!
//! For disconnected graphs, entropy is computed per connected component
//! and summed: `H(G) = Σ ln(t(Cᵢ))`.
//!
//! The determinant is computed via LU decomposition with partial pivoting,
//! so no external linear algebra crate is needed.

use petgraph::Direction;
use petgraph::graph::DiGraph;
use petgraph::visit::EdgeRef;
use serde::Serialize;

use crate::graph::{DepGraph, GraphEdge, GraphNode};

/// Metrics computed for a [`DepGraph`].
#[derive(Debug, Clone, Serialize)]
pub struct GraphMetrics {
    /// Number of undirected spanning trees (product across connected components).
    pub spanning_tree_count: f64,
    /// Graph entropy: `ln(spanning_tree_count)`. Zero if the count is ≤ 1.
    pub entropy: f64,
    /// Number of nodes in the graph.
    pub node_count: usize,
    /// Number of edges in the graph.
    pub edge_count: usize,
    /// Normalized entropy: `entropy / ln(n)` where `n` is node count.
    /// Ranges from 0.0 (tree-like) towards higher values (densely connected).
    /// `None` if the graph has fewer than 2 nodes.
    pub normalized_entropy: Option<f64>,
    /// Number of connected components in the undirected interpretation.
    pub component_count: usize,
    /// Graph density: `edges / (n * (n - 1))` for directed graphs.
    /// `None` if the graph has fewer than 2 nodes.
    pub density: Option<f64>,
    /// Node with the highest in-degree (most depended-upon). `None` if empty.
    pub max_fan_in: Option<FanEntry>,
    /// Node with the highest out-degree (most dependencies). `None` if empty.
    pub max_fan_out: Option<FanEntry>,
}

/// A node label paired with its degree, used for fan-in/fan-out reporting.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FanEntry {
    /// Human-readable label for the node.
    pub label: String,
    /// The degree value (in-degree or out-degree).
    pub degree: usize,
}

/// Compute structural metrics for a dependency graph.
///
/// For disconnected graphs, entropy is computed per connected component
/// and summed: `H(G) = Σ ln(t(Cᵢ))`. This ensures disconnected graphs
/// still produce meaningful metrics rather than collapsing to zero.
///
/// The directed edges are treated as undirected connectivity for the
/// Kirchhoff spanning tree count, since dependency graphs are typically
/// DAGs and the undirected interpretation captures structural complexity.
/// Self-loops are ignored. Multi-edges between the same pair are collapsed.
#[must_use]
pub fn compute_metrics(dep_graph: &DepGraph) -> GraphMetrics {
    let g = &dep_graph.graph;
    let n = g.node_count();
    let e = g.edge_count();

    if n <= 1 {
        return GraphMetrics {
            spanning_tree_count: if n == 1 { 1.0 } else { 0.0 },
            entropy: 0.0,
            node_count: n,
            edge_count: e,
            normalized_entropy: None,
            component_count: n,
            density: None,
            max_fan_in: fan_in_out(dep_graph, true),
            max_fan_out: fan_in_out(dep_graph, false),
        };
    }

    // Build undirected adjacency once, reuse for components + spanning trees.
    let adj = build_undirected_adj(g);
    let components = connected_components(n, &adj);
    let component_count = components.len();

    // Compute per-component spanning tree counts and sum entropies.
    let mut total_entropy = 0.0_f64;
    let mut total_stc = 1.0_f64; // product of per-component counts
    let mut any_component_has_trees = false;

    for component in &components {
        let stc = spanning_tree_count_for_component(&adj, component);
        if stc > 0.0 {
            any_component_has_trees = true;
            total_stc *= stc;
            if stc > 1.0 {
                total_entropy += stc.ln();
            }
        }
    }

    if !any_component_has_trees {
        total_stc = 0.0;
    }

    let normalized = if n >= 2 {
        let max = (n as f64).ln();
        if max > 0.0 { Some(total_entropy / max) } else { None }
    } else {
        None
    };

    let density = {
        let max_edges = n * (n - 1); // directed graph max
        if max_edges > 0 {
            Some(e as f64 / max_edges as f64)
        } else {
            None
        }
    };

    GraphMetrics {
        spanning_tree_count: total_stc,
        entropy: total_entropy,
        node_count: n,
        edge_count: e,
        normalized_entropy: normalized,
        component_count,
        density,
        max_fan_in: fan_in_out(dep_graph, true),
        max_fan_out: fan_in_out(dep_graph, false),
    }
}

/// Find the node with the highest in-degree (`incoming = true`) or
/// out-degree (`incoming = false`).
fn fan_in_out(dep_graph: &DepGraph, incoming: bool) -> Option<FanEntry> {
    let g = &dep_graph.graph;
    let dir = if incoming {
        Direction::Incoming
    } else {
        Direction::Outgoing
    };

    g.node_indices()
        .map(|idx| {
            let deg = g.edges_directed(idx, dir).count();
            (idx, deg)
        })
        .filter(|&(_, deg)| deg > 0)
        .max_by_key(|&(_, deg)| deg)
        .map(|(idx, degree)| {
            let label = match &g[idx] {
                GraphNode::Module { path, .. } => path.to_string(),
                GraphNode::Item { name, module, .. } => format!("{module}::{name}"),
            };
            FanEntry { label, degree }
        })
}

/// Build a symmetric adjacency matrix from a directed graph.
/// Multi-edges are collapsed and self-loops are ignored.
fn build_undirected_adj(g: &DiGraph<GraphNode, GraphEdge>) -> Vec<Vec<f64>> {
    let n = g.node_count();
    let mut adj = vec![vec![0.0_f64; n]; n];
    for edge in g.edge_references() {
        let s = edge.source().index();
        let t = edge.target().index();
        if s != t {
            adj[s][t] = 1.0;
            adj[t][s] = 1.0;
        }
    }
    adj
}

/// Find connected components using BFS on the undirected adjacency matrix.
/// Returns a Vec of components, each being a sorted Vec of node indices.
fn connected_components(n: usize, adj: &[Vec<f64>]) -> Vec<Vec<usize>> {
    let mut visited = vec![false; n];
    let mut components = Vec::new();

    for start in 0..n {
        if visited[start] {
            continue;
        }
        let mut component = Vec::new();
        let mut queue = std::collections::VecDeque::new();
        queue.push_back(start);
        visited[start] = true;

        while let Some(node) = queue.pop_front() {
            component.push(node);
            for (neighbor, &weight) in adj[node].iter().enumerate() {
                if weight > 0.0 && !visited[neighbor] {
                    visited[neighbor] = true;
                    queue.push_back(neighbor);
                }
            }
        }

        component.sort_unstable();
        components.push(component);
    }

    components
}

/// Compute the spanning tree count for a single connected component
/// using Kirchhoff's Matrix Tree Theorem.
///
/// Builds the Laplacian sub-matrix for the given node indices and
/// computes `|det(L')|` where `L'` has one row and column removed.
fn spanning_tree_count_for_component(adj: &[Vec<f64>], component: &[usize]) -> f64 {
    let k = component.len();
    if k <= 1 {
        return if k == 1 { 1.0 } else { 0.0 };
    }

    // Build k×k Laplacian for this component.
    let mut laplacian = vec![vec![0.0_f64; k]; k];
    for (ci, &i) in component.iter().enumerate() {
        let mut deg = 0.0;
        for (cj, &j) in component.iter().enumerate() {
            if ci != cj {
                laplacian[ci][cj] = -adj[i][j];
                deg += adj[i][j];
            }
        }
        laplacian[ci][ci] = deg;
    }

    // Remove row 0 and column 0 to get (k-1)×(k-1) cofactor.
    let m = k - 1;
    let mut minor = vec![vec![0.0_f64; m]; m];
    for i in 0..m {
        for j in 0..m {
            minor[i][j] = laplacian[i + 1][j + 1];
        }
    }

    det_lu(&mut minor).abs().round()
}

/// Compute the determinant of a square matrix via LU decomposition
/// with partial pivoting.
#[allow(clippy::needless_range_loop)] // indices required for in-place row operations
fn det_lu(matrix: &mut [Vec<f64>]) -> f64 {
    let n = matrix.len();
    if n == 0 {
        return 1.0;
    }
    if n == 1 {
        return matrix[0][0];
    }

    let mut sign = 1.0_f64;

    for col in 0..n {
        // Partial pivoting: find the row with the largest absolute value in this column.
        let mut max_row = col;
        let mut max_val = matrix[col][col].abs();
        for row in (col + 1)..n {
            let val = matrix[row][col].abs();
            if val > max_val {
                max_val = val;
                max_row = row;
            }
        }

        if max_val < 1e-12 {
            return 0.0; // Singular matrix — no spanning trees.
        }

        if max_row != col {
            matrix.swap(col, max_row);
            sign = -sign;
        }

        let pivot = matrix[col][col];
        for row in (col + 1)..n {
            let factor = matrix[row][col] / pivot;
            for j in (col + 1)..n {
                matrix[row][j] -= factor * matrix[col][j];
            }
            matrix[row][col] = 0.0;
        }
    }

    let mut det = sign;
    for (i, row) in matrix.iter().enumerate().take(n) {
        det *= row[i];
    }
    det
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DepGraph, GraphEdge, GraphNode};
    use crate::types::{DepKind, ModulePath};
    use petgraph::graph::DiGraph;
    use std::collections::HashMap;

    /// Helper: build a DepGraph from a raw DiGraph.
    fn wrap(g: DiGraph<GraphNode, GraphEdge>) -> DepGraph {
        DepGraph {
            module_indices: HashMap::new(),
            item_indices: HashMap::new(),
            graph: g,
        }
    }

    fn module_node(name: &str) -> GraphNode {
        GraphNode::Module {
            path: ModulePath::from(vec![name.to_owned()]),
            item_count: 0,
        }
    }

    #[test]
    fn empty_graph() {
        let g: DiGraph<GraphNode, GraphEdge> = DiGraph::new();
        let m = compute_metrics(&wrap(g));
        assert_eq!(m.spanning_tree_count, 0.0);
        assert_eq!(m.entropy, 0.0);
    }

    #[test]
    fn single_node() {
        let mut g = DiGraph::new();
        g.add_node(module_node("a"));
        let m = compute_metrics(&wrap(g));
        assert_eq!(m.spanning_tree_count, 1.0);
        assert_eq!(m.entropy, 0.0);
    }

    #[test]
    fn two_nodes_one_edge() {
        // a -> b: undirected {a,b} — exactly 1 spanning tree.
        let mut g = DiGraph::new();
        let a = g.add_node(module_node("a"));
        let b = g.add_node(module_node("b"));
        g.add_edge(a, b, GraphEdge { kind: DepKind::Use, item_name: None });
        let m = compute_metrics(&wrap(g));
        assert!((m.spanning_tree_count - 1.0).abs() < 1e-9);
        assert_eq!(m.entropy, 0.0);
    }

    #[test]
    fn triangle_chain() {
        // a -> b -> c: undirected path a-b-c — exactly 1 spanning tree.
        let mut g = DiGraph::new();
        let a = g.add_node(module_node("a"));
        let b = g.add_node(module_node("b"));
        let c = g.add_node(module_node("c"));
        g.add_edge(a, b, GraphEdge { kind: DepKind::Use, item_name: None });
        g.add_edge(b, c, GraphEdge { kind: DepKind::Use, item_name: None });
        let m = compute_metrics(&wrap(g));
        assert!((m.spanning_tree_count - 1.0).abs() < 1e-9);
    }

    #[test]
    fn triangle_all_edges() {
        // a -> b, b -> c, c -> a: undirected K3 — 3 spanning trees.
        let mut g = DiGraph::new();
        let a = g.add_node(module_node("a"));
        let b = g.add_node(module_node("b"));
        let c = g.add_node(module_node("c"));
        g.add_edge(a, b, GraphEdge { kind: DepKind::Use, item_name: None });
        g.add_edge(b, c, GraphEdge { kind: DepKind::Use, item_name: None });
        g.add_edge(c, a, GraphEdge { kind: DepKind::Use, item_name: None });
        let m = compute_metrics(&wrap(g));
        assert!((m.spanning_tree_count - 3.0).abs() < 1e-9);
        assert!(m.entropy > 0.0);
    }

    #[test]
    fn complete_graph_4() {
        // K4 undirected has 4^2 = 16 spanning trees (Cayley: n^(n-2) = 4^2).
        let mut g = DiGraph::new();
        let nodes: Vec<_> = (0..4)
            .map(|i| g.add_node(module_node(&format!("n{i}"))))
            .collect();
        for i in 0..4 {
            for j in (i + 1)..4 {
                g.add_edge(nodes[i], nodes[j], GraphEdge { kind: DepKind::Use, item_name: None });
            }
        }
        let m = compute_metrics(&wrap(g));
        assert!((m.spanning_tree_count - 16.0).abs() < 1e-9);
        assert!(m.entropy > 0.0);
    }

    #[test]
    fn disconnected_singletons_no_entropy() {
        // Two disconnected single nodes — each has 1 spanning tree, product = 1.
        let mut g = DiGraph::new();
        g.add_node(module_node("a"));
        g.add_node(module_node("b"));
        let m = compute_metrics(&wrap(g));
        assert!((m.spanning_tree_count - 1.0).abs() < 1e-9);
        assert_eq!(m.entropy, 0.0);
    }

    #[test]
    fn disconnected_components_with_cycles() {
        // Component 1: K3 (a-b-c) — 3 spanning trees
        // Component 2: K3 (d-e-f) — 3 spanning trees
        // Total STC = 3 * 3 = 9, entropy = ln(3) + ln(3) = 2*ln(3)
        let mut g = DiGraph::new();
        let a = g.add_node(module_node("a"));
        let b = g.add_node(module_node("b"));
        let c = g.add_node(module_node("c"));
        let d = g.add_node(module_node("d"));
        let e = g.add_node(module_node("e"));
        let f = g.add_node(module_node("f"));

        let edge = || GraphEdge { kind: DepKind::Use, item_name: None };

        // K3: a-b-c
        g.add_edge(a, b, edge());
        g.add_edge(b, c, edge());
        g.add_edge(c, a, edge());

        // K3: d-e-f
        g.add_edge(d, e, edge());
        g.add_edge(e, f, edge());
        g.add_edge(f, d, edge());

        let m = compute_metrics(&wrap(g));
        assert!((m.spanning_tree_count - 9.0).abs() < 1e-9);
        let expected_entropy = 2.0 * 3.0_f64.ln();
        assert!((m.entropy - expected_entropy).abs() < 1e-9);
        assert!(m.entropy > 0.0, "disconnected graph with cycles must have non-zero entropy");
    }

    #[test]
    fn det_lu_identity() {
        let mut m = vec![
            vec![1.0, 0.0, 0.0],
            vec![0.0, 1.0, 0.0],
            vec![0.0, 0.0, 1.0],
        ];
        assert!((det_lu(&mut m) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn det_lu_known_2x2() {
        // [[3, 8], [4, 6]] → det = 3*6 - 8*4 = -14
        let mut m = vec![vec![3.0, 8.0], vec![4.0, 6.0]];
        assert!((det_lu(&mut m) - (-14.0)).abs() < 1e-9);
    }

    #[test]
    fn component_count_connected() {
        // K3 is fully connected — 1 component.
        let mut g = DiGraph::new();
        let a = g.add_node(module_node("a"));
        let b = g.add_node(module_node("b"));
        let c = g.add_node(module_node("c"));
        g.add_edge(a, b, GraphEdge { kind: DepKind::Use, item_name: None });
        g.add_edge(b, c, GraphEdge { kind: DepKind::Use, item_name: None });
        let m = compute_metrics(&wrap(g));
        assert_eq!(m.component_count, 1);
    }

    #[test]
    fn component_count_disconnected() {
        let mut g = DiGraph::new();
        let a = g.add_node(module_node("a"));
        let b = g.add_node(module_node("b"));
        g.add_node(module_node("c")); // isolated
        g.add_edge(a, b, GraphEdge { kind: DepKind::Use, item_name: None });
        let m = compute_metrics(&wrap(g));
        assert_eq!(m.component_count, 2);
    }

    #[test]
    fn density_complete_graph() {
        // K4: 6 directed edges (we add i->j for i<j), density = 6 / (4*3) = 0.5
        let mut g = DiGraph::new();
        let nodes: Vec<_> = (0..4)
            .map(|i| g.add_node(module_node(&format!("n{i}"))))
            .collect();
        for i in 0..4 {
            for j in (i + 1)..4 {
                g.add_edge(nodes[i], nodes[j], GraphEdge { kind: DepKind::Use, item_name: None });
            }
        }
        let m = compute_metrics(&wrap(g));
        assert!((m.density.unwrap() - 0.5).abs() < 1e-9);
    }

    #[test]
    fn fan_in_out_identification() {
        // a -> b, c -> b: b has fan-in 2, a and c have fan-out 1.
        let mut g = DiGraph::new();
        let a = g.add_node(module_node("a"));
        let b = g.add_node(module_node("b"));
        let c = g.add_node(module_node("c"));
        g.add_edge(a, b, GraphEdge { kind: DepKind::Use, item_name: None });
        g.add_edge(c, b, GraphEdge { kind: DepKind::Use, item_name: None });
        let m = compute_metrics(&wrap(g));
        assert_eq!(m.max_fan_in.as_ref().unwrap().degree, 2);
        assert!(m.max_fan_in.as_ref().unwrap().label.contains("b"));
        assert_eq!(m.max_fan_out.as_ref().unwrap().degree, 1);
    }
}
