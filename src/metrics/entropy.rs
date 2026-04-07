//! Internal helpers for Kirchhoff entropy computation.
//!
//! Provides undirected adjacency construction, connected-component
//! detection, and spanning-tree counting via the Matrix Tree Theorem.

use petgraph::graph::DiGraph;
use petgraph::visit::EdgeRef;

use crate::graph::{GraphEdge, GraphNode};

/// Build a symmetric adjacency matrix from a directed graph.
/// Multi-edges are collapsed and self-loops are ignored.
pub(super) fn build_undirected_adj(g: &DiGraph<GraphNode, GraphEdge>) -> Vec<Vec<f64>> {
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
pub(super) fn connected_components(n: usize, adj: &[Vec<f64>]) -> Vec<Vec<usize>> {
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
pub(super) fn spanning_tree_count_for_component(adj: &[Vec<f64>], component: &[usize]) -> f64 {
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
pub(super) fn det_lu(matrix: &mut [Vec<f64>]) -> f64 {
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

