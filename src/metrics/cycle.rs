//! Cycle metrics via Tarjan's strongly connected components.

use petgraph::algo::tarjan_scc;
use serde::Serialize;

use crate::graph::DepGraph;

/// Cycle-related metrics computed from strongly connected components.
#[derive(Debug, Clone, Serialize)]
pub struct CycleMetrics {
    /// Number of non-trivial SCCs (cycles with 2+ nodes).
    pub cycle_count: usize,
    /// Size of the largest cycle (0 if no cycles).
    pub largest_cycle_size: usize,
    /// Fraction of nodes participating in any cycle.
    pub participation_ratio: f64,
}

/// Detect cycles in the dependency graph via Tarjan's SCC algorithm.
#[must_use]
pub fn compute_cycle_metrics(dep_graph: &DepGraph) -> CycleMetrics {
    let g = &dep_graph.graph;
    let n = g.node_count();

    let sccs = tarjan_scc(g);
    let non_trivial: Vec<&Vec<_>> = sccs.iter().filter(|scc| scc.len() > 1).collect();

    let cycle_count = non_trivial.len();
    let largest_cycle_size = non_trivial.iter().map(|scc| scc.len()).max().unwrap_or(0);
    let nodes_in_cycles: usize = non_trivial.iter().map(|scc| scc.len()).sum();
    let participation_ratio = if n > 0 {
        nodes_in_cycles as f64 / n as f64
    } else {
        0.0
    };

    CycleMetrics {
        cycle_count,
        largest_cycle_size,
        participation_ratio,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DepGraph, GraphEdge, GraphNode};
    use crate::types::{DepKind, ModulePath};
    use petgraph::graph::DiGraph;
    use std::collections::HashMap;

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
    fn cycle_metrics_dag() {
        let mut g = DiGraph::new();
        let a = g.add_node(module_node("a"));
        let b = g.add_node(module_node("b"));
        let c = g.add_node(module_node("c"));
        g.add_edge(a, b, GraphEdge { kind: DepKind::Use, item_name: None });
        g.add_edge(b, c, GraphEdge { kind: DepKind::Use, item_name: None });
        let cm = compute_cycle_metrics(&wrap(g));
        assert_eq!(cm.cycle_count, 0);
        assert_eq!(cm.largest_cycle_size, 0);
        assert!((cm.participation_ratio).abs() < 1e-9);
    }

    #[test]
    fn cycle_metrics_single_cycle() {
        let mut g = DiGraph::new();
        let a = g.add_node(module_node("a"));
        let b = g.add_node(module_node("b"));
        let c = g.add_node(module_node("c"));
        g.add_edge(a, b, GraphEdge { kind: DepKind::Use, item_name: None });
        g.add_edge(b, c, GraphEdge { kind: DepKind::Use, item_name: None });
        g.add_edge(c, a, GraphEdge { kind: DepKind::Use, item_name: None });
        let cm = compute_cycle_metrics(&wrap(g));
        assert_eq!(cm.cycle_count, 1);
        assert_eq!(cm.largest_cycle_size, 3);
        assert!((cm.participation_ratio - 1.0).abs() < 1e-9);
    }

    #[test]
    fn cycle_metrics_partial_participation() {
        let mut g = DiGraph::new();
        let a = g.add_node(module_node("a"));
        let b = g.add_node(module_node("b"));
        let c = g.add_node(module_node("c"));
        g.add_node(module_node("d"));
        g.add_edge(a, b, GraphEdge { kind: DepKind::Use, item_name: None });
        g.add_edge(b, c, GraphEdge { kind: DepKind::Use, item_name: None });
        g.add_edge(c, b, GraphEdge { kind: DepKind::Use, item_name: None });
        let cm = compute_cycle_metrics(&wrap(g));
        assert_eq!(cm.cycle_count, 1);
        assert_eq!(cm.largest_cycle_size, 2);
        assert!((cm.participation_ratio - 0.5).abs() < 1e-9);
    }
}
