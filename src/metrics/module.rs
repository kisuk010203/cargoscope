//! Per-module coupling metrics following Robert C. Martin's package principles.

use std::collections::{HashMap, HashSet};

use petgraph::Direction;
use petgraph::algo::tarjan_scc;
use petgraph::visit::EdgeRef;
use serde::Serialize;

use crate::graph::{DepGraph, GraphNode};
use crate::resolve::ResolvedCrate;
use crate::types::ItemKind;

/// Per-module coupling metrics following Robert C. Martin's package principles.
#[derive(Debug, Clone, Serialize)]
pub struct ModuleMetrics {
    /// Module path label.
    pub label: String,
    /// Afferent coupling: number of modules that depend on this module.
    pub ca: usize,
    /// Efferent coupling: number of modules this module depends on.
    pub ce: usize,
    /// Instability: Ce / (Ca + Ce). 0 = stable, 1 = unstable. `None` if Ca+Ce=0.
    pub instability: Option<f64>,
    /// Abstractness: traits / total_items. 0 = concrete, 1 = abstract. `None` if no items.
    pub abstractness: Option<f64>,
    /// Distance from main sequence: |A + I - 1|. `None` if I or A is unavailable.
    pub distance: Option<f64>,
    /// In-degree (fan-in) in the module graph.
    pub fan_in: usize,
    /// Out-degree (fan-out) in the module graph.
    pub fan_out: usize,
    /// Whether this module participates in a dependency cycle.
    pub in_cycle: bool,
    /// LCOM4: number of connected components among items within this module.
    /// 1 = cohesive, >1 = module may benefit from splitting.
    pub lcom4: usize,
    /// Whether this module's fan-out exceeds mean + 2σ (potential god module).
    pub is_god_module: bool,
    /// Whether this module's fan-in exceeds mean + 2σ (critical bottleneck).
    pub is_bottleneck: bool,
}

/// Compute per-module coupling metrics from the module-level graph and resolved crate.
#[must_use]
pub fn compute_module_metrics(dep_graph: &DepGraph, resolved: &ResolvedCrate) -> Vec<ModuleMetrics> {
    let g = &dep_graph.graph;

    // Build sets of unique module dependencies (collapse parallel edges).
    let mut dependents_of: HashMap<petgraph::graph::NodeIndex, HashSet<petgraph::graph::NodeIndex>> = HashMap::new();
    let mut dependencies_of: HashMap<petgraph::graph::NodeIndex, HashSet<petgraph::graph::NodeIndex>> = HashMap::new();

    for edge in g.edge_references() {
        let src = edge.source();
        let tgt = edge.target();
        if src != tgt {
            dependencies_of.entry(src).or_default().insert(tgt);
            dependents_of.entry(tgt).or_default().insert(src);
        }
    }

    // Detect cycles via Tarjan SCC.
    let sccs = tarjan_scc(g);
    let mut in_cycle: HashSet<petgraph::graph::NodeIndex> = HashSet::new();
    for scc in &sccs {
        if scc.len() > 1 {
            for &idx in scc {
                in_cycle.insert(idx);
            }
        }
    }

    // Reverse lookup: ModulePath → item counts.
    let mut trait_counts: HashMap<&crate::types::ModulePath, usize> = HashMap::new();
    let mut item_counts: HashMap<&crate::types::ModulePath, usize> = HashMap::new();
    for (path, module_info) in &resolved.modules {
        let traits = module_info.items.iter().filter(|i| i.kind == ItemKind::Trait).count();
        trait_counts.insert(path, traits);
        item_counts.insert(path, module_info.items.len());
    }

    let mut results = Vec::new();

    for idx in g.node_indices() {
        let (label, mod_path) = match &g[idx] {
            GraphNode::Module { path, .. } => (path.to_string(), path),
            GraphNode::Item { .. } => continue,
        };

        let ca = dependents_of.get(&idx).map_or(0, |s| s.len());
        let ce = dependencies_of.get(&idx).map_or(0, |s| s.len());
        let fan_in = g.edges_directed(idx, Direction::Incoming).count();
        let fan_out = g.edges_directed(idx, Direction::Outgoing).count();

        let instability = if ca + ce > 0 {
            Some(ce as f64 / (ca + ce) as f64)
        } else {
            None
        };

        let abstractness = item_counts.get(mod_path).and_then(|&total| {
            if total > 0 {
                Some(*trait_counts.get(mod_path).unwrap_or(&0) as f64 / total as f64)
            } else {
                None
            }
        });

        let distance = match (instability, abstractness) {
            (Some(i), Some(a)) => Some((a + i - 1.0).abs()),
            _ => None,
        };

        let lcom4 = resolved
            .modules
            .get(mod_path)
            .map(|mi| compute_lcom4(&mi.items, &mi.item_connections))
            .unwrap_or(0);

        results.push(ModuleMetrics {
            label,
            ca,
            ce,
            instability,
            abstractness,
            distance,
            fan_in,
            fan_out,
            in_cycle: in_cycle.contains(&idx),
            lcom4,
            is_god_module: false,
            is_bottleneck: false,
        });
    }

    // Second pass: flag god modules (fan-out > mean+2σ) and bottlenecks (fan-in > mean+2σ).
    if results.len() >= 2 {
        let (fo_mean, fo_std) = mean_stddev(results.iter().map(|m| m.fan_out));
        let (fi_mean, fi_std) = mean_stddev(results.iter().map(|m| m.fan_in));
        let fo_threshold = fo_mean + 2.0 * fo_std;
        let fi_threshold = fi_mean + 2.0 * fi_std;

        for m in &mut results {
            m.is_god_module = m.fan_out as f64 > fo_threshold && m.fan_out > 0;
            m.is_bottleneck = m.fan_in as f64 > fi_threshold && m.fan_in > 0;
        }
    }

    // Sort by label for stable output.
    results.sort_by(|a, b| a.label.cmp(&b.label));
    results
}

/// Compute mean and population standard deviation from an iterator of `usize` values.
fn mean_stddev(values: impl Iterator<Item = usize>) -> (f64, f64) {
    let vals: Vec<f64> = values.map(|v| v as f64).collect();
    let n = vals.len();
    if n == 0 {
        return (0.0, 0.0);
    }
    let mean = vals.iter().sum::<f64>() / n as f64;
    let variance = vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n as f64;
    (mean, variance.sqrt())
}

/// Compute LCOM4 for a single module: the number of connected components
/// among items, where items are connected by intra-module references.
fn compute_lcom4(items: &[crate::types::ItemInfo], connections: &[(String, String)]) -> usize {
    let n = items.len();
    if n == 0 {
        return 0;
    }

    let name_to_idx: HashMap<&str, usize> = items
        .iter()
        .enumerate()
        .map(|(i, item)| (item.name.as_str(), i))
        .collect();

    // Union-Find
    let mut parent: Vec<usize> = (0..n).collect();

    fn find(parent: &mut [usize], x: usize) -> usize {
        let mut root = x;
        while parent[root] != root {
            root = parent[root];
        }
        let mut cur = x;
        while cur != root {
            let next = parent[cur];
            parent[cur] = root;
            cur = next;
        }
        root
    }

    for (a, b) in connections {
        if let (Some(&ia), Some(&ib)) = (name_to_idx.get(a.as_str()), name_to_idx.get(b.as_str()))
        {
            let ra = find(&mut parent, ia);
            let rb = find(&mut parent, ib);
            if ra != rb {
                parent[ra] = rb;
            }
        }
    }

    let mut roots: HashSet<usize> = HashSet::new();
    for i in 0..n {
        roots.insert(find(&mut parent, i));
    }
    roots.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Dependency, DepKind, ItemInfo, ItemKind, ModuleInfo, ModulePath, Visibility};
    use std::path::PathBuf;

    // -----------------------------------------------------------------------
    // Coupling metrics tests
    // -----------------------------------------------------------------------

    fn make_resolved_for_coupling() -> (DepGraph, ResolvedCrate) {
        let a = ModulePath::from(vec!["crate".to_owned(), "a".to_owned()]);
        let b = ModulePath::from(vec!["crate".to_owned(), "b".to_owned()]);
        let c = ModulePath::from(vec!["crate".to_owned(), "c".to_owned()]);

        let mut modules = HashMap::new();
        modules.insert(a.clone(), ModuleInfo {
            path: a.clone(),
            file_path: PathBuf::from("src/a.rs"),
            items: vec![
                ItemInfo { name: "FooTrait".to_owned(), kind: ItemKind::Trait, visibility: Visibility::Public, defined_in: a.clone() },
                ItemInfo { name: "FooStruct".to_owned(), kind: ItemKind::Struct, visibility: Visibility::Public, defined_in: a.clone() },
            ],
            submodules: vec![],
            dependencies: vec![],
            item_connections: vec![],
        });
        modules.insert(b.clone(), ModuleInfo {
            path: b.clone(),
            file_path: PathBuf::from("src/b.rs"),
            items: vec![
                ItemInfo { name: "bar_fn".to_owned(), kind: ItemKind::Function, visibility: Visibility::Public, defined_in: b.clone() },
                ItemInfo { name: "baz_fn".to_owned(), kind: ItemKind::Function, visibility: Visibility::Public, defined_in: b.clone() },
            ],
            submodules: vec![],
            dependencies: vec![],
            item_connections: vec![],
        });
        modules.insert(c.clone(), ModuleInfo {
            path: c.clone(),
            file_path: PathBuf::from("src/c.rs"),
            items: vec![
                ItemInfo { name: "BarTrait".to_owned(), kind: ItemKind::Trait, visibility: Visibility::Public, defined_in: c.clone() },
            ],
            submodules: vec![],
            dependencies: vec![],
            item_connections: vec![],
        });

        let dependencies = vec![
            Dependency { from: b.clone(), to: a.clone(), kind: DepKind::Use, item_name: None },
            Dependency { from: c.clone(), to: a.clone(), kind: DepKind::Use, item_name: None },
        ];

        let resolved = ResolvedCrate { modules, dependencies };
        let graph = crate::graph::DepGraph::module_graph(&resolved);
        (graph, resolved)
    }

    #[test]
    fn coupling_ca_ce() {
        let (graph, resolved) = make_resolved_for_coupling();
        let mm = compute_module_metrics(&graph, &resolved);
        let a_metrics = mm.iter().find(|m| m.label.ends_with("::a")).unwrap();
        let b_metrics = mm.iter().find(|m| m.label.ends_with("::b")).unwrap();
        assert_eq!(a_metrics.ca, 2);
        assert_eq!(a_metrics.ce, 0);
        assert_eq!(b_metrics.ca, 0);
        assert_eq!(b_metrics.ce, 1);
    }

    #[test]
    fn coupling_instability() {
        let (graph, resolved) = make_resolved_for_coupling();
        let mm = compute_module_metrics(&graph, &resolved);
        let a_metrics = mm.iter().find(|m| m.label.ends_with("::a")).unwrap();
        let b_metrics = mm.iter().find(|m| m.label.ends_with("::b")).unwrap();
        assert!((a_metrics.instability.unwrap() - 0.0).abs() < 1e-9);
        assert!((b_metrics.instability.unwrap() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn coupling_abstractness() {
        let (graph, resolved) = make_resolved_for_coupling();
        let mm = compute_module_metrics(&graph, &resolved);
        let a_metrics = mm.iter().find(|m| m.label.ends_with("::a")).unwrap();
        let b_metrics = mm.iter().find(|m| m.label.ends_with("::b")).unwrap();
        let c_metrics = mm.iter().find(|m| m.label.ends_with("::c")).unwrap();
        assert!((a_metrics.abstractness.unwrap() - 0.5).abs() < 1e-9);
        assert!((b_metrics.abstractness.unwrap() - 0.0).abs() < 1e-9);
        assert!((c_metrics.abstractness.unwrap() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn coupling_distance_from_main_sequence() {
        let (graph, resolved) = make_resolved_for_coupling();
        let mm = compute_module_metrics(&graph, &resolved);
        let a_metrics = mm.iter().find(|m| m.label.ends_with("::a")).unwrap();
        assert!((a_metrics.distance.unwrap() - 0.5).abs() < 1e-9);
        let b_metrics = mm.iter().find(|m| m.label.ends_with("::b")).unwrap();
        assert!((b_metrics.distance.unwrap() - 0.0).abs() < 1e-9);
    }

    // -----------------------------------------------------------------------
    // God module & bottleneck tests
    // -----------------------------------------------------------------------

    #[test]
    fn god_module_flagged_when_fan_out_exceeds_threshold() {
        let hub = ModulePath::from(vec!["crate".to_owned(), "hub".to_owned()]);
        let targets: Vec<ModulePath> = (b'a'..=b'e')
            .map(|c| ModulePath::from(vec!["crate".to_owned(), String::from(c as char)]))
            .collect();

        let mut modules = HashMap::new();
        modules.insert(hub.clone(), ModuleInfo {
            path: hub.clone(), file_path: PathBuf::from("src/hub.rs"),
            items: vec![], submodules: vec![], dependencies: vec![], item_connections: vec![],
        });
        for t in &targets {
            modules.insert(t.clone(), ModuleInfo {
                path: t.clone(), file_path: PathBuf::from(format!("src/{}.rs", t.name())),
                items: vec![], submodules: vec![], dependencies: vec![], item_connections: vec![],
            });
        }

        let dependencies: Vec<Dependency> = targets.iter()
            .map(|t| Dependency { from: hub.clone(), to: t.clone(), kind: DepKind::Use, item_name: None })
            .collect();

        let resolved = ResolvedCrate { modules, dependencies };
        let graph = crate::graph::DepGraph::module_graph(&resolved);
        let mm = compute_module_metrics(&graph, &resolved);

        let hub_m = mm.iter().find(|m| m.label.contains("hub")).unwrap();
        assert!(hub_m.is_god_module);
        assert!(!hub_m.is_bottleneck);
    }

    #[test]
    fn bottleneck_flagged_when_fan_in_exceeds_threshold() {
        let core = ModulePath::from(vec!["crate".to_owned(), "core".to_owned()]);
        let sources: Vec<ModulePath> = (b'a'..=b'e')
            .map(|c| ModulePath::from(vec!["crate".to_owned(), String::from(c as char)]))
            .collect();

        let mut modules = HashMap::new();
        modules.insert(core.clone(), ModuleInfo {
            path: core.clone(), file_path: PathBuf::from("src/core.rs"),
            items: vec![], submodules: vec![], dependencies: vec![], item_connections: vec![],
        });
        for s in &sources {
            modules.insert(s.clone(), ModuleInfo {
                path: s.clone(), file_path: PathBuf::from(format!("src/{}.rs", s.name())),
                items: vec![], submodules: vec![], dependencies: vec![], item_connections: vec![],
            });
        }

        let dependencies: Vec<Dependency> = sources.iter()
            .map(|s| Dependency { from: s.clone(), to: core.clone(), kind: DepKind::Use, item_name: None })
            .collect();

        let resolved = ResolvedCrate { modules, dependencies };
        let graph = crate::graph::DepGraph::module_graph(&resolved);
        let mm = compute_module_metrics(&graph, &resolved);

        let core_m = mm.iter().find(|m| m.label.contains("core")).unwrap();
        assert!(core_m.is_bottleneck);
        assert!(!core_m.is_god_module);
    }

    #[test]
    fn no_flags_when_uniform_distribution() {
        let a = ModulePath::from(vec!["crate".to_owned(), "a".to_owned()]);
        let b = ModulePath::from(vec!["crate".to_owned(), "b".to_owned()]);
        let c = ModulePath::from(vec!["crate".to_owned(), "c".to_owned()]);

        let mut modules = HashMap::new();
        for p in [&a, &b, &c] {
            modules.insert(p.clone(), ModuleInfo {
                path: p.clone(), file_path: PathBuf::from("src/x.rs"),
                items: vec![], submodules: vec![], dependencies: vec![], item_connections: vec![],
            });
        }

        let dependencies = vec![
            Dependency { from: a.clone(), to: b.clone(), kind: DepKind::Use, item_name: None },
            Dependency { from: b.clone(), to: c.clone(), kind: DepKind::Use, item_name: None },
        ];

        let resolved = ResolvedCrate { modules, dependencies };
        let graph = crate::graph::DepGraph::module_graph(&resolved);
        let mm = compute_module_metrics(&graph, &resolved);

        for m in &mm {
            assert!(!m.is_god_module);
            assert!(!m.is_bottleneck);
        }
    }

    // -----------------------------------------------------------------------
    // LCOM4 tests
    // -----------------------------------------------------------------------

    #[test]
    fn lcom4_empty_module() {
        assert_eq!(compute_lcom4(&[], &[]), 0);
    }

    #[test]
    fn lcom4_single_item() {
        let items = vec![ItemInfo {
            name: "Foo".to_owned(), kind: ItemKind::Struct,
            visibility: Visibility::Public, defined_in: ModulePath::from(["crate", "m"]),
        }];
        assert_eq!(compute_lcom4(&items, &[]), 1);
    }

    #[test]
    fn lcom4_two_unrelated_items() {
        let m = ModulePath::from(["crate", "m"]);
        let items = vec![
            ItemInfo { name: "Foo".to_owned(), kind: ItemKind::Struct, visibility: Visibility::Public, defined_in: m.clone() },
            ItemInfo { name: "Bar".to_owned(), kind: ItemKind::Struct, visibility: Visibility::Public, defined_in: m.clone() },
        ];
        assert_eq!(compute_lcom4(&items, &[]), 2);
    }

    #[test]
    fn lcom4_connected_items() {
        let m = ModulePath::from(["crate", "m"]);
        let items = vec![
            ItemInfo { name: "Foo".to_owned(), kind: ItemKind::Struct, visibility: Visibility::Public, defined_in: m.clone() },
            ItemInfo { name: "bar_fn".to_owned(), kind: ItemKind::Function, visibility: Visibility::Public, defined_in: m.clone() },
        ];
        let connections = vec![("Foo".to_owned(), "bar_fn".to_owned())];
        assert_eq!(compute_lcom4(&items, &connections), 1);
    }

    #[test]
    fn lcom4_transitive_connection() {
        let m = ModulePath::from(["crate", "m"]);
        let items = vec![
            ItemInfo { name: "A".to_owned(), kind: ItemKind::Struct, visibility: Visibility::Public, defined_in: m.clone() },
            ItemInfo { name: "B".to_owned(), kind: ItemKind::Function, visibility: Visibility::Public, defined_in: m.clone() },
            ItemInfo { name: "C".to_owned(), kind: ItemKind::Function, visibility: Visibility::Public, defined_in: m.clone() },
        ];
        let connections = vec![
            ("A".to_owned(), "B".to_owned()),
            ("B".to_owned(), "C".to_owned()),
        ];
        assert_eq!(compute_lcom4(&items, &connections), 1);
    }

    #[test]
    fn lcom4_two_groups() {
        let m = ModulePath::from(["crate", "m"]);
        let items = vec![
            ItemInfo { name: "A".to_owned(), kind: ItemKind::Struct, visibility: Visibility::Public, defined_in: m.clone() },
            ItemInfo { name: "B".to_owned(), kind: ItemKind::Function, visibility: Visibility::Public, defined_in: m.clone() },
            ItemInfo { name: "C".to_owned(), kind: ItemKind::Struct, visibility: Visibility::Public, defined_in: m.clone() },
            ItemInfo { name: "D".to_owned(), kind: ItemKind::Function, visibility: Visibility::Public, defined_in: m.clone() },
        ];
        let connections = vec![
            ("A".to_owned(), "B".to_owned()),
            ("C".to_owned(), "D".to_owned()),
        ];
        assert_eq!(compute_lcom4(&items, &connections), 2);
    }
}
