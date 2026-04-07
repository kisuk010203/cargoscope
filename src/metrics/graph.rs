//! Graph-wide structural metrics: entropy, density, depth, width, tangling.

use std::collections::HashMap;

use petgraph::Direction;
use petgraph::graph::DiGraph;
use petgraph::visit::EdgeRef;
use serde::Serialize;

use crate::graph::{DepGraph, GraphEdge, GraphNode};
use crate::types::ModulePath;

use super::entropy::{build_undirected_adj, connected_components, spanning_tree_count_for_component};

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
    /// Longest directed path from any root (in-degree 0) to any leaf.
    pub max_depth: usize,
    /// Maximum number of nodes at any single depth level (BFS layers from roots).
    pub max_width: usize,
    /// Tangling index: cross_module_edges / total_edges. High = poor encapsulation.
    /// `None` if the graph has no edges.
    pub tangling: Option<f64>,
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
            max_depth: 0,
            max_width: n.min(1),
            tangling: None,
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

    let (max_depth, max_width) = compute_depth_width(g);
    let tangling = compute_tangling(g);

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
        max_depth,
        max_width,
        tangling,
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

/// Compute max depth and max width of the directed dependency graph via BFS.
fn compute_depth_width(g: &DiGraph<GraphNode, GraphEdge>) -> (usize, usize) {
    let n = g.node_count();
    if n == 0 {
        return (0, 0);
    }

    let roots: Vec<petgraph::graph::NodeIndex> = g
        .node_indices()
        .filter(|&idx| g.edges_directed(idx, Direction::Incoming).count() == 0)
        .collect();

    let starts = if roots.is_empty() {
        g.node_indices().collect::<Vec<_>>()
    } else {
        roots
    };

    let mut depth_of = vec![usize::MAX; n];
    let mut queue = std::collections::VecDeque::new();

    for &root in &starts {
        if depth_of[root.index()] == usize::MAX {
            depth_of[root.index()] = 0;
            queue.push_back(root);
        }
    }

    let mut max_depth = 0_usize;

    while let Some(node) = queue.pop_front() {
        let d = depth_of[node.index()];
        for edge in g.edges_directed(node, Direction::Outgoing) {
            let tgt = edge.target();
            if depth_of[tgt.index()] == usize::MAX {
                depth_of[tgt.index()] = d + 1;
                max_depth = max_depth.max(d + 1);
                queue.push_back(tgt);
            }
        }
    }

    let mut width_at: HashMap<usize, usize> = HashMap::new();
    for &d in &depth_of {
        if d != usize::MAX {
            *width_at.entry(d).or_insert(0) += 1;
        }
    }
    let max_width = width_at.values().copied().max().unwrap_or(0);

    (max_depth, max_width)
}

/// Compute tangling index: fraction of edges that cross module boundaries.
fn compute_tangling(g: &DiGraph<GraphNode, GraphEdge>) -> Option<f64> {
    let total = g.edge_count();
    if total == 0 {
        return None;
    }

    let module_of = |idx: petgraph::graph::NodeIndex| -> &ModulePath {
        match &g[idx] {
            GraphNode::Module { path, .. } => path,
            GraphNode::Item { module, .. } => module,
        }
    };

    let cross = g
        .edge_references()
        .filter(|e| module_of(e.source()) != module_of(e.target()))
        .count();

    Some(cross as f64 / total as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DepGraph, GraphEdge, GraphNode};
    use crate::types::{DepKind, ItemKind, ModulePath};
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
        let mut g = DiGraph::new();
        g.add_node(module_node("a"));
        g.add_node(module_node("b"));
        let m = compute_metrics(&wrap(g));
        assert!((m.spanning_tree_count - 1.0).abs() < 1e-9);
        assert_eq!(m.entropy, 0.0);
    }

    #[test]
    fn disconnected_components_with_cycles() {
        let mut g = DiGraph::new();
        let a = g.add_node(module_node("a"));
        let b = g.add_node(module_node("b"));
        let c = g.add_node(module_node("c"));
        let d = g.add_node(module_node("d"));
        let e = g.add_node(module_node("e"));
        let f = g.add_node(module_node("f"));

        let edge = || GraphEdge { kind: DepKind::Use, item_name: None };

        g.add_edge(a, b, edge());
        g.add_edge(b, c, edge());
        g.add_edge(c, a, edge());
        g.add_edge(d, e, edge());
        g.add_edge(e, f, edge());
        g.add_edge(f, d, edge());

        let m = compute_metrics(&wrap(g));
        assert!((m.spanning_tree_count - 9.0).abs() < 1e-9);
        let expected_entropy = 2.0 * 3.0_f64.ln();
        assert!((m.entropy - expected_entropy).abs() < 1e-9);
    }

    #[test]
    fn component_count_connected() {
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
        g.add_node(module_node("c"));
        g.add_edge(a, b, GraphEdge { kind: DepKind::Use, item_name: None });
        let m = compute_metrics(&wrap(g));
        assert_eq!(m.component_count, 2);
    }

    #[test]
    fn density_complete_graph() {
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

    #[test]
    fn depth_width_empty() {
        let g: DiGraph<GraphNode, GraphEdge> = DiGraph::new();
        let m = compute_metrics(&wrap(g));
        assert_eq!(m.max_depth, 0);
        assert_eq!(m.max_width, 0);
    }

    #[test]
    fn depth_width_single_node() {
        let mut g = DiGraph::new();
        g.add_node(module_node("a"));
        let m = compute_metrics(&wrap(g));
        assert_eq!(m.max_depth, 0);
        assert_eq!(m.max_width, 1);
    }

    #[test]
    fn depth_width_linear_chain() {
        let mut g = DiGraph::new();
        let a = g.add_node(module_node("a"));
        let b = g.add_node(module_node("b"));
        let c = g.add_node(module_node("c"));
        g.add_edge(a, b, GraphEdge { kind: DepKind::Use, item_name: None });
        g.add_edge(b, c, GraphEdge { kind: DepKind::Use, item_name: None });
        let m = compute_metrics(&wrap(g));
        assert_eq!(m.max_depth, 2);
        assert_eq!(m.max_width, 1);
    }

    #[test]
    fn depth_width_fan_out() {
        let mut g = DiGraph::new();
        let a = g.add_node(module_node("a"));
        let b = g.add_node(module_node("b"));
        let c = g.add_node(module_node("c"));
        let d = g.add_node(module_node("d"));
        g.add_edge(a, b, GraphEdge { kind: DepKind::Use, item_name: None });
        g.add_edge(a, c, GraphEdge { kind: DepKind::Use, item_name: None });
        g.add_edge(a, d, GraphEdge { kind: DepKind::Use, item_name: None });
        let m = compute_metrics(&wrap(g));
        assert_eq!(m.max_depth, 1);
        assert_eq!(m.max_width, 3);
    }

    #[test]
    fn tangling_no_edges() {
        let mut g = DiGraph::new();
        g.add_node(module_node("a"));
        g.add_node(module_node("b"));
        let m = compute_metrics(&wrap(g));
        assert!(m.tangling.is_none());
    }

    #[test]
    fn tangling_all_cross_module() {
        let mut g = DiGraph::new();
        let a = g.add_node(module_node("a"));
        let b = g.add_node(module_node("b"));
        g.add_edge(a, b, GraphEdge { kind: DepKind::Use, item_name: None });
        let m = compute_metrics(&wrap(g));
        assert!((m.tangling.unwrap() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn tangling_self_edges_are_intra_module() {
        let mod_path = ModulePath::from(vec!["crate".to_owned(), "foo".to_owned()]);
        let mut g = DiGraph::new();
        let item_a = g.add_node(GraphNode::Item {
            name: "A".to_owned(),
            kind: ItemKind::Struct,
            module: mod_path.clone(),
        });
        let item_b = g.add_node(GraphNode::Item {
            name: "B".to_owned(),
            kind: ItemKind::Function,
            module: mod_path.clone(),
        });
        g.add_edge(item_a, item_b, GraphEdge { kind: DepKind::Calls, item_name: None });
        let m = compute_metrics(&wrap(g));
        assert!((m.tangling.unwrap() - 0.0).abs() < 1e-9);
    }

    #[test]
    fn tangling_mixed() {
        let mod_a = ModulePath::from(vec!["crate".to_owned(), "a".to_owned()]);
        let mod_b = ModulePath::from(vec!["crate".to_owned(), "b".to_owned()]);
        let mut g = DiGraph::new();
        let item_a1 = g.add_node(GraphNode::Item {
            name: "A1".to_owned(),
            kind: ItemKind::Struct,
            module: mod_a.clone(),
        });
        let item_a2 = g.add_node(GraphNode::Item {
            name: "A2".to_owned(),
            kind: ItemKind::Function,
            module: mod_a.clone(),
        });
        let item_b1 = g.add_node(GraphNode::Item {
            name: "B1".to_owned(),
            kind: ItemKind::Struct,
            module: mod_b.clone(),
        });
        g.add_edge(item_a1, item_a2, GraphEdge { kind: DepKind::Calls, item_name: None });
        g.add_edge(item_a1, item_b1, GraphEdge { kind: DepKind::Use, item_name: None });
        let m = compute_metrics(&wrap(g));
        assert!((m.tangling.unwrap() - 0.5).abs() < 1e-9);
    }

    #[test]
    fn det_lu_identity() {
        use super::super::entropy::det_lu;
        let mut m = vec![
            vec![1.0, 0.0, 0.0],
            vec![0.0, 1.0, 0.0],
            vec![0.0, 0.0, 1.0],
        ];
        assert!((det_lu(&mut m) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn det_lu_known_2x2() {
        use super::super::entropy::det_lu;
        let mut m = vec![vec![3.0, 8.0], vec![4.0, 6.0]];
        assert!((det_lu(&mut m) - (-14.0)).abs() < 1e-9);
    }
}
