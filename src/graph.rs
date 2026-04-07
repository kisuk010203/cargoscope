use std::collections::{HashMap, HashSet};

use petgraph::Direction;
use petgraph::graph::{DiGraph, NodeIndex};

use crate::resolve::ResolvedCrate;
use crate::types::{DepKind, ItemKind, ModulePath};

/// A node in the dependency graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphNode {
    Module {
        path: ModulePath,
        item_count: usize,
    },
    Item {
        name: String,
        kind: ItemKind,
        module: ModulePath,
    },
}

/// An edge in the dependency graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphEdge {
    pub kind: DepKind,
    pub item_name: Option<String>,
}

/// The constructed dependency graph with lookup indices.
pub struct DepGraph {
    pub graph: DiGraph<GraphNode, GraphEdge>,
    pub module_indices: HashMap<ModulePath, NodeIndex>,
    pub item_indices: HashMap<(ModulePath, String), NodeIndex>,
}

impl DepGraph {
    /// Build a full graph (module + item nodes) from resolved crate data.
    #[must_use]
    pub fn from_resolved(resolved: &ResolvedCrate) -> Self {
        let mut graph = DiGraph::new();
        let mut module_indices = HashMap::new();
        let mut item_indices = HashMap::new();

        // Add module nodes
        for (path, module_info) in &resolved.modules {
            let idx = graph.add_node(GraphNode::Module {
                path: path.clone(),
                item_count: module_info.items.len(),
            });
            module_indices.insert(path.clone(), idx);
        }

        // Add item nodes
        for (path, module_info) in &resolved.modules {
            for item in &module_info.items {
                let idx = graph.add_node(GraphNode::Item {
                    name: item.name.clone(),
                    kind: item.kind,
                    module: path.clone(),
                });
                item_indices.insert((path.clone(), item.name.clone()), idx);
            }
        }

        // Add dependency edges between module nodes
        for dep in &resolved.dependencies {
            let from_idx = module_indices.get(&dep.from);
            let to_idx = module_indices.get(&dep.to);
            if let (Some(&from), Some(&to)) = (from_idx, to_idx) {
                graph.add_edge(
                    from,
                    to,
                    GraphEdge {
                        kind: dep.kind,
                        item_name: dep.item_name.clone(),
                    },
                );
            }
        }

        Self {
            graph,
            module_indices,
            item_indices,
        }
    }

    /// Build a module-level only graph (no item nodes).
    /// Edges between modules are aggregated from item-level deps.
    #[must_use]
    pub fn module_graph(resolved: &ResolvedCrate) -> Self {
        let mut graph = DiGraph::new();
        let mut module_indices = HashMap::new();
        let item_indices = HashMap::new();

        // Add only module nodes
        for (path, module_info) in &resolved.modules {
            let idx = graph.add_node(GraphNode::Module {
                path: path.clone(),
                item_count: module_info.items.len(),
            });
            module_indices.insert(path.clone(), idx);
        }

        // Deduplicate edges: track (from_idx, to_idx, kind) triples
        let mut seen: HashSet<(NodeIndex, NodeIndex, DepKind)> = HashSet::new();

        for dep in &resolved.dependencies {
            let from_idx = module_indices.get(&dep.from);
            let to_idx = module_indices.get(&dep.to);
            if let (Some(&from), Some(&to)) = (from_idx, to_idx) {
                let triple = (from, to, dep.kind);
                if seen.insert(triple) {
                    graph.add_edge(
                        from,
                        to,
                        GraphEdge {
                            kind: dep.kind,
                            item_name: dep.item_name.clone(),
                        },
                    );
                }
            }
        }

        Self {
            graph,
            module_indices,
            item_indices,
        }
    }

    /// Get the number of nodes.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.graph.node_count()
    }

    /// Get the number of edges.
    #[must_use]
    pub fn edge_count(&self) -> usize {
        self.graph.edge_count()
    }

    /// Get in-degree (fan-in) for a node.
    #[must_use]
    pub fn in_degree(&self, idx: NodeIndex) -> usize {
        self.graph
            .edges_directed(idx, Direction::Incoming)
            .count()
    }

    /// Get out-degree (fan-out) for a node.
    #[must_use]
    pub fn out_degree(&self, idx: NodeIndex) -> usize {
        self.graph
            .edges_directed(idx, Direction::Outgoing)
            .count()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use super::*;
    use crate::resolve::ResolvedCrate;
    use crate::types::{Dependency, DepKind, ItemInfo, ItemKind, ModuleInfo, ModulePath, Visibility};

    fn make_module(path: ModulePath, items: Vec<ItemInfo>) -> ModuleInfo {
        ModuleInfo {
            path: path.clone(),
            file_path: PathBuf::from("src/lib.rs"),
            items,
            submodules: vec![],
            dependencies: vec![],
            item_connections: vec![],
        }
    }

    fn make_item(name: &str, kind: ItemKind, module: &ModulePath) -> ItemInfo {
        ItemInfo {
            name: name.to_owned(),
            kind,
            visibility: Visibility::Public,
            defined_in: module.clone(),
        }
    }

    /// Build a minimal resolved crate with two modules and one dep between them.
    fn two_module_resolved() -> ResolvedCrate {
        let a = ModulePath::from(["crate", "a"]);
        let b = ModulePath::from(["crate", "b"]);

        let item_a = make_item("Foo", ItemKind::Struct, &a);
        let item_b = make_item("bar", ItemKind::Function, &b);

        let mut modules = HashMap::new();
        modules.insert(a.clone(), make_module(a.clone(), vec![item_a]));
        modules.insert(b.clone(), make_module(b.clone(), vec![item_b]));

        let dependencies = vec![Dependency {
            from: b.clone(),
            to: a.clone(),
            kind: DepKind::Use,
            item_name: Some("Foo".to_owned()),
        }];

        ResolvedCrate { modules, dependencies }
    }

    #[test]
    fn from_resolved_node_count() {
        let resolved = two_module_resolved();
        let dg = DepGraph::from_resolved(&resolved);
        // 2 module nodes + 2 item nodes = 4
        assert_eq!(dg.node_count(), 4);
    }

    #[test]
    fn from_resolved_edge_count() {
        let resolved = two_module_resolved();
        let dg = DepGraph::from_resolved(&resolved);
        // 1 dep edge between modules
        assert_eq!(dg.edge_count(), 1);
    }

    #[test]
    fn from_resolved_module_indices_populated() {
        let resolved = two_module_resolved();
        let dg = DepGraph::from_resolved(&resolved);
        assert_eq!(dg.module_indices.len(), 2);
        assert!(dg.module_indices.contains_key(&ModulePath::from(["crate", "a"])));
        assert!(dg.module_indices.contains_key(&ModulePath::from(["crate", "b"])));
    }

    #[test]
    fn from_resolved_item_indices_populated() {
        let resolved = two_module_resolved();
        let dg = DepGraph::from_resolved(&resolved);
        assert_eq!(dg.item_indices.len(), 2);
        let a = ModulePath::from(["crate", "a"]);
        let b = ModulePath::from(["crate", "b"]);
        assert!(dg.item_indices.contains_key(&(a, "Foo".to_owned())));
        assert!(dg.item_indices.contains_key(&(b, "bar".to_owned())));
    }

    #[test]
    fn from_resolved_degrees() {
        let resolved = two_module_resolved();
        let dg = DepGraph::from_resolved(&resolved);

        let a = ModulePath::from(["crate", "a"]);
        let b = ModulePath::from(["crate", "b"]);
        let idx_a = dg.module_indices[&a];
        let idx_b = dg.module_indices[&b];

        // b -> a: a has in-degree 1, b has out-degree 1
        assert_eq!(dg.in_degree(idx_a), 1);
        assert_eq!(dg.out_degree(idx_a), 0);
        assert_eq!(dg.in_degree(idx_b), 0);
        assert_eq!(dg.out_degree(idx_b), 1);
    }

    #[test]
    fn module_graph_no_item_nodes() {
        let resolved = two_module_resolved();
        let dg = DepGraph::module_graph(&resolved);
        // Only 2 module nodes, no item nodes
        assert_eq!(dg.node_count(), 2);
        assert_eq!(dg.item_indices.len(), 0);
    }

    #[test]
    fn module_graph_edge_count() {
        let resolved = two_module_resolved();
        let dg = DepGraph::module_graph(&resolved);
        assert_eq!(dg.edge_count(), 1);
    }

    #[test]
    fn module_graph_deduplicates_edges() {
        let a = ModulePath::from(["crate", "a"]);
        let b = ModulePath::from(["crate", "b"]);

        let mut modules = HashMap::new();
        modules.insert(a.clone(), make_module(a.clone(), vec![]));
        modules.insert(b.clone(), make_module(b.clone(), vec![]));

        // Two deps with the same (from, to, kind) — should be deduplicated to one edge
        let dependencies = vec![
            Dependency {
                from: b.clone(),
                to: a.clone(),
                kind: DepKind::Use,
                item_name: Some("Foo".to_owned()),
            },
            Dependency {
                from: b.clone(),
                to: a.clone(),
                kind: DepKind::Use,
                item_name: Some("Bar".to_owned()),
            },
        ];

        let resolved = ResolvedCrate { modules, dependencies };
        let dg = DepGraph::module_graph(&resolved);
        assert_eq!(dg.edge_count(), 1);
    }

    #[test]
    fn module_graph_different_kinds_not_deduplicated() {
        let a = ModulePath::from(["crate", "a"]);
        let b = ModulePath::from(["crate", "b"]);

        let mut modules = HashMap::new();
        modules.insert(a.clone(), make_module(a.clone(), vec![]));
        modules.insert(b.clone(), make_module(b.clone(), vec![]));

        // Same (from, to) but different kinds — both should be kept
        let dependencies = vec![
            Dependency {
                from: b.clone(),
                to: a.clone(),
                kind: DepKind::Use,
                item_name: None,
            },
            Dependency {
                from: b.clone(),
                to: a.clone(),
                kind: DepKind::Calls,
                item_name: None,
            },
        ];

        let resolved = ResolvedCrate { modules, dependencies };
        let dg = DepGraph::module_graph(&resolved);
        assert_eq!(dg.edge_count(), 2);
    }

    #[test]
    fn no_modules_empty_graph() {
        let resolved = ResolvedCrate {
            modules: HashMap::new(),
            dependencies: vec![],
        };
        let dg = DepGraph::from_resolved(&resolved);
        assert_eq!(dg.node_count(), 0);
        assert_eq!(dg.edge_count(), 0);
    }

    #[test]
    fn dep_to_unknown_module_skipped() {
        let a = ModulePath::from(["crate", "a"]);
        let unknown = ModulePath::from(["crate", "unknown"]);

        let mut modules = HashMap::new();
        modules.insert(a.clone(), make_module(a.clone(), vec![]));

        // Dependency references a module not in the modules map
        let dependencies = vec![Dependency {
            from: a.clone(),
            to: unknown,
            kind: DepKind::Use,
            item_name: None,
        }];

        let resolved = ResolvedCrate { modules, dependencies };
        let dg = DepGraph::from_resolved(&resolved);
        // Edge should be silently dropped
        assert_eq!(dg.edge_count(), 0);
    }
}
