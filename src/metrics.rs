//! Graph metrics: structural entropy via Kirchhoff's Matrix Tree Theorem.
//!
//! Graph entropy is defined as `H(G) = ln(t(G))` where `t(G)` is the number
//! of spanning arborescences (directed spanning trees). For a directed graph
//! this is computed via Tutte's directed Matrix Tree Theorem:
//!
//! 1. Build the **in-degree Laplacian** `L = D_in - A` (where `A` is the
//!    adjacency matrix and `D_in` is the diagonal matrix of in-degrees).
//! 2. Delete the row and column of a chosen root node to get an `(n-1)×(n-1)` matrix.
//! 3. `t(G) = |det(L')|` — the absolute value of the determinant.
//! 4. `H = ln(t(G))`.
//!
//! The determinant is computed via LU decomposition with partial pivoting,
//! so no external linear algebra crate is needed.

use petgraph::graph::DiGraph;
use petgraph::visit::EdgeRef;

use crate::graph::{DepGraph, GraphEdge, GraphNode};

/// Metrics computed for a [`DepGraph`].
#[derive(Debug, Clone)]
pub struct GraphMetrics {
    /// Number of directed spanning arborescences (spanning tree count).
    /// For undirected interpretation, this counts rooted spanning trees.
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
}

/// Compute structural metrics for a dependency graph.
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
        };
    }

    let stc = spanning_tree_count_undirected(g);
    let entropy = if stc > 1.0 { stc.ln() } else { 0.0 };
    let normalized = if n >= 2 {
        let max = (n as f64).ln();
        if max > 0.0 { Some(entropy / max) } else { None }
    } else {
        None
    };

    GraphMetrics {
        spanning_tree_count: stc,
        entropy,
        node_count: n,
        edge_count: e,
        normalized_entropy: normalized,
    }
}

/// Compute the number of spanning trees via Kirchhoff's Matrix Tree Theorem
/// on the undirected interpretation of the graph.
///
/// Directed edges are treated as undirected (a→b and b→a both contribute
/// the same undirected edge {a,b}). The Laplacian `L = D - A` is built
/// from the resulting symmetric adjacency matrix, and the spanning tree
/// count is `det(L')` where `L'` has one row and column removed.
fn spanning_tree_count_undirected(g: &DiGraph<GraphNode, GraphEdge>) -> f64 {
    let n = g.node_count();
    if n <= 1 {
        return if n == 1 { 1.0 } else { 0.0 };
    }

    // Build symmetric adjacency matrix (collapse multi-edges, ignore self-loops).
    let mut adj = vec![vec![0.0_f64; n]; n];
    for edge in g.edge_references() {
        let s = edge.source().index();
        let t = edge.target().index();
        if s != t {
            adj[s][t] = 1.0;
            adj[t][s] = 1.0;
        }
    }

    // Laplacian: L[i][i] = degree(i), L[i][j] = -adj[i][j] for i ≠ j.
    let mut laplacian = vec![vec![0.0_f64; n]; n];
    for i in 0..n {
        let mut deg = 0.0;
        for j in 0..n {
            if i != j {
                laplacian[i][j] = -adj[i][j];
                deg += adj[i][j];
            }
        }
        laplacian[i][i] = deg;
    }

    // Remove row 0 and column 0 to get the (n-1)×(n-1) cofactor.
    let m = n - 1;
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
    for i in 0..n {
        det *= matrix[i][i];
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
    fn disconnected_graph_zero_trees() {
        // Two disconnected nodes — no spanning arborescence.
        let mut g = DiGraph::new();
        g.add_node(module_node("a"));
        g.add_node(module_node("b"));
        let m = compute_metrics(&wrap(g));
        assert!((m.spanning_tree_count).abs() < 1e-9);
        assert_eq!(m.entropy, 0.0);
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
}
