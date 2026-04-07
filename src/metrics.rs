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

use std::collections::{HashMap, HashSet};

use petgraph::Direction;
use petgraph::algo::tarjan_scc;
use petgraph::graph::DiGraph;
use petgraph::visit::EdgeRef;
use serde::Serialize;

use crate::graph::{DepGraph, GraphEdge, GraphNode};
use crate::resolve::ResolvedCrate;
use crate::types::{ItemKind, ModulePath};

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

// ---------------------------------------------------------------------------
// Depth & width of the dependency DAG
// ---------------------------------------------------------------------------

/// Compute max depth and max width of the directed dependency graph via BFS.
///
/// Roots are nodes with in-degree 0. Depth is the longest path from any root
/// to any reachable node. Width is the maximum number of nodes at any single
/// depth level. For graphs with cycles, nodes are assigned the depth at which
/// BFS first reaches them.
fn compute_depth_width(g: &DiGraph<GraphNode, GraphEdge>) -> (usize, usize) {
    let n = g.node_count();
    if n == 0 {
        return (0, 0);
    }

    // Find roots (in-degree 0). If none (all nodes in cycles), use all nodes.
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

    // Count nodes per depth level to find max width.
    let mut width_at: HashMap<usize, usize> = HashMap::new();
    for &d in &depth_of {
        if d != usize::MAX {
            *width_at.entry(d).or_insert(0) += 1;
        }
    }
    let max_width = width_at.values().copied().max().unwrap_or(0);

    (max_depth, max_width)
}

// ---------------------------------------------------------------------------
// Tangling index
// ---------------------------------------------------------------------------

/// Compute tangling index: fraction of edges that cross module boundaries.
///
/// For each directed edge, extract the module of source and target nodes.
/// If both endpoints are `Module` nodes with different paths, the edge is
/// cross-module. For `Item` nodes the owning module is used.
/// Returns `None` if the graph has no edges.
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

// ---------------------------------------------------------------------------
// Per-module coupling metrics (Robert C. Martin)
// ---------------------------------------------------------------------------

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
    let mut trait_counts: HashMap<&ModulePath, usize> = HashMap::new();
    let mut item_counts: HashMap<&ModulePath, usize> = HashMap::new();
    for (path, module_info) in &resolved.modules {
        let traits = module_info.items.iter().filter(|i| i.kind == ItemKind::Trait).count();
        trait_counts.insert(path, traits);
        item_counts.insert(path, module_info.items.len());
    }

    let mut results = Vec::new();

    for idx in g.node_indices() {
        // Only compute coupling metrics for module nodes, skip items.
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

// ---------------------------------------------------------------------------
// Statistical helpers
// ---------------------------------------------------------------------------

/// Compute mean and population standard deviation from an iterator of `usize` values.
/// Returns `(0.0, 0.0)` if the iterator is empty.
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

// ---------------------------------------------------------------------------
// LCOM4 (Lack of Cohesion of Methods, variant 4)
// ---------------------------------------------------------------------------

/// Compute LCOM4 for a single module: the number of connected components
/// among items, where items are connected by intra-module references
/// (impl blocks, trait impls, function calls).
///
/// LCOM4 = 1 means the module is cohesive; LCOM4 > 1 suggests splitting.
/// Returns 0 for modules with no items.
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
        // Path compression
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

    // Count unique roots
    let mut roots: HashSet<usize> = HashSet::new();
    for i in 0..n {
        roots.insert(find(&mut parent, i));
    }
    roots.len()
}

// ---------------------------------------------------------------------------
// Cycle metrics (Tarjan SCC)
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Architecture Health Score (AHS)
// ---------------------------------------------------------------------------

/// Weights for the composite Architecture Health Score.
///
/// Each weight controls how much a particular metric contributes to the
/// overall score.  All weights should be non-negative; they are normalised
/// internally so their absolute magnitudes do not matter.
#[derive(Debug, Clone)]
pub struct AhsWeights {
    /// Weight for average distance from main sequence.
    pub avg_distance: f64,
    /// Weight for cycle participation ratio.
    pub cycle_ratio: f64,
    /// Weight for tangling index.
    pub tangling: f64,
    /// Weight for average LCOM4 (normalised).
    pub avg_lcom4: f64,
    /// Weight for normalised entropy.
    pub normalized_entropy: f64,
}

impl Default for AhsWeights {
    fn default() -> Self {
        Self {
            avg_distance: 0.25,
            cycle_ratio: 0.25,
            tangling: 0.20,
            avg_lcom4: 0.15,
            normalized_entropy: 0.15,
        }
    }
}

/// Composite Architecture Health Score in `[0, 1]` where 0 = healthy, 1 = unhealthy.
///
/// The score is a weighted sum of normalised sub-metrics:
/// - **avg_distance**: mean distance from the main sequence across modules (already in \[0,1\]).
/// - **cycle_ratio**: fraction of modules participating in dependency cycles.
/// - **tangling**: cross-module edge ratio (0 = encapsulated, 1 = everything crosses).
/// - **avg_lcom4**: mean LCOM4 across modules, normalised by `(lcom4 - 1) / (max_items - 1)`.
/// - **normalized_entropy**: from `GraphMetrics` (higher = more complex).
#[must_use]
pub fn compute_ahs(
    graph_metrics: &GraphMetrics,
    cycle_metrics: &CycleMetrics,
    module_metrics: &[ModuleMetrics],
    weights: &AhsWeights,
) -> f64 {
    let total_weight = weights.avg_distance
        + weights.cycle_ratio
        + weights.tangling
        + weights.avg_lcom4
        + weights.normalized_entropy;

    if total_weight <= 0.0 || module_metrics.is_empty() {
        return 0.0;
    }

    // Average distance from main sequence (already in [0,1]).
    let avg_d = {
        let vals: Vec<f64> = module_metrics.iter().filter_map(|m| m.distance).collect();
        if vals.is_empty() { 0.0 } else { vals.iter().sum::<f64>() / vals.len() as f64 }
    };

    // Cycle participation ratio (already in [0,1]).
    let cycle_r = cycle_metrics.participation_ratio;

    // Tangling index (already in [0,1], default to 0 if unavailable).
    let tang = graph_metrics.tangling.unwrap_or(0.0);

    // Average LCOM4, normalised: (lcom4 - 1) / max(lcom4 - 1) across modules.
    // If all modules have lcom4 <= 1, contribution is 0.
    let avg_lcom4_norm = {
        let raw: Vec<f64> = module_metrics
            .iter()
            .filter(|m| m.lcom4 > 0)
            .map(|m| (m.lcom4 as f64 - 1.0).max(0.0))
            .collect();
        let max_val = raw.iter().copied().fold(0.0_f64, f64::max);
        if max_val > 0.0 {
            let sum: f64 = raw.iter().map(|v| v / max_val).sum();
            sum / raw.len() as f64
        } else {
            0.0
        }
    };

    // Normalised entropy (already in a reasonable range; clamp to [0,1]).
    let norm_ent = graph_metrics.normalized_entropy.unwrap_or(0.0).clamp(0.0, 1.0);

    let weighted_sum = weights.avg_distance * avg_d
        + weights.cycle_ratio * cycle_r
        + weights.tangling * tang
        + weights.avg_lcom4 * avg_lcom4_norm
        + weights.normalized_entropy * norm_ent;

    (weighted_sum / total_weight).clamp(0.0, 1.0)
}

// ---------------------------------------------------------------------------
// Refactoring suggestions
// ---------------------------------------------------------------------------

/// Severity level for a refactoring suggestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Severity {
    /// Must address — structural risk or maintenance hazard.
    High,
    /// Should address — meaningful improvement to architecture quality.
    Medium,
    /// Nice to have — minor improvement opportunity.
    Low,
}

impl std::fmt::Display for Severity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::High => write!(f, "HIGH"),
            Self::Medium => write!(f, "MED"),
            Self::Low => write!(f, "LOW"),
        }
    }
}

/// A single actionable refactoring suggestion derived from metrics analysis.
#[derive(Debug, Clone, Serialize)]
pub struct Suggestion {
    /// How urgent this suggestion is.
    pub severity: Severity,
    /// The module this suggestion applies to, or `None` for crate-wide suggestions.
    pub module: Option<String>,
    /// Short category tag (e.g. "cohesion", "coupling", "cycle").
    pub category: String,
    /// Human-readable, actionable description of what to do.
    pub description: String,
}

/// Analyze all computed metrics and generate prioritized refactoring suggestions.
///
/// Returns suggestions sorted by severity (High first), then alphabetically by module.
#[must_use]
pub fn generate_suggestions(
    graph_metrics: &GraphMetrics,
    cycle_metrics: &CycleMetrics,
    module_metrics: &[ModuleMetrics],
    ahs: f64,
) -> Vec<Suggestion> {
    let mut suggestions = Vec::new();

    // --- Crate-wide suggestions ---

    if ahs > 0.7 {
        suggestions.push(Suggestion {
            severity: Severity::High,
            module: None,
            category: "health".to_owned(),
            description: format!(
                "Architecture health score is {ahs:.2} (unhealthy). \
                 Consider a focused refactoring sprint targeting the highest-severity items below."
            ),
        });
    } else if ahs > 0.5 {
        suggestions.push(Suggestion {
            severity: Severity::Medium,
            module: None,
            category: "health".to_owned(),
            description: format!(
                "Architecture health score is {ahs:.2} (moderate). \
                 Address high-severity items to improve maintainability."
            ),
        });
    }

    if let Some(t) = graph_metrics.tangling {
        if t > 0.9 {
            suggestions.push(Suggestion {
                severity: Severity::Medium,
                module: None,
                category: "encapsulation".to_owned(),
                description: format!(
                    "Tangling index is {t:.2} — nearly all dependencies cross module boundaries. \
                     Consider introducing facade modules or re-exporting public APIs to reduce coupling."
                ),
            });
        }
    }

    if cycle_metrics.cycle_count > 0 {
        suggestions.push(Suggestion {
            severity: Severity::High,
            module: None,
            category: "cycle".to_owned(),
            description: format!(
                "{} dependency cycle(s) detected ({:.0}% of modules participate). \
                 Break cycles by extracting shared types into a new leaf module or inverting dependencies with traits.",
                cycle_metrics.cycle_count,
                cycle_metrics.participation_ratio * 100.0,
            ),
        });
    }

    if graph_metrics.max_depth > 0 && graph_metrics.max_width > graph_metrics.max_depth * 3 {
        suggestions.push(Suggestion {
            severity: Severity::Low,
            module: None,
            category: "structure".to_owned(),
            description: format!(
                "Module tree is very wide (width={}) relative to depth (depth={}). \
                 Consider grouping related modules under intermediate parent modules for better organisation.",
                graph_metrics.max_width, graph_metrics.max_depth,
            ),
        });
    }

    // --- Per-module suggestions ---

    for m in module_metrics {
        // LCOM4: low cohesion
        if m.lcom4 > 3 {
            suggestions.push(Suggestion {
                severity: if m.lcom4 > 6 { Severity::High } else { Severity::Medium },
                module: Some(m.label.clone()),
                category: "cohesion".to_owned(),
                description: format!(
                    "LCOM4={} — this module contains {} disconnected groups of items. \
                     Split into separate modules, each owning one cohesive group.",
                    m.lcom4, m.lcom4,
                ),
            });
        }

        // Zone of Pain: concrete + stable (hard to change, everything depends on it)
        if let (Some(a), Some(i)) = (m.abstractness, m.instability) {
            if a <= 0.2 && i <= 0.2 {
                suggestions.push(Suggestion {
                    severity: Severity::Medium,
                    module: Some(m.label.clone()),
                    category: "coupling".to_owned(),
                    description: format!(
                        "Zone of Pain (A={a:.2}, I={i:.2}): concrete and stable. \
                         Extract traits/interfaces so dependents can rely on abstractions instead of concrete types."
                    ),
                });
            }

            // Zone of Uselessness: abstract + unstable (nobody uses these abstractions)
            if a >= 0.8 && i >= 0.8 {
                suggestions.push(Suggestion {
                    severity: Severity::Low,
                    module: Some(m.label.clone()),
                    category: "coupling".to_owned(),
                    description: format!(
                        "Zone of Uselessness (A={a:.2}, I={i:.2}): highly abstract but unstable. \
                         These abstractions may be unused — consider removing or consolidating them."
                    ),
                });
            }
        }

        // God module
        if m.is_god_module {
            suggestions.push(Suggestion {
                severity: Severity::High,
                module: Some(m.label.clone()),
                category: "responsibility".to_owned(),
                description: format!(
                    "God module (fan-out={}): depends on too many other modules. \
                     Break into smaller modules with focused responsibilities.",
                    m.fan_out,
                ),
            });
        }

        // Bottleneck
        if m.is_bottleneck {
            suggestions.push(Suggestion {
                severity: Severity::High,
                module: Some(m.label.clone()),
                category: "coupling".to_owned(),
                description: format!(
                    "Bottleneck (fan-in={}): too many modules depend on this one. \
                     Reduce the public API surface or split into focused sub-modules.",
                    m.fan_in,
                ),
            });
        }

        // High distance from main sequence
        if let Some(d) = m.distance {
            if d > 0.7 {
                suggestions.push(Suggestion {
                    severity: Severity::Low,
                    module: Some(m.label.clone()),
                    category: "balance".to_owned(),
                    description: format!(
                        "Distance from main sequence is {d:.2}. \
                         This module's abstractness/instability balance is off — \
                         review whether it needs more abstractions or fewer dependencies."
                    ),
                });
            }
        }

        // Cycle participant
        if m.in_cycle {
            suggestions.push(Suggestion {
                severity: Severity::Medium,
                module: Some(m.label.clone()),
                category: "cycle".to_owned(),
                description: "Participates in a dependency cycle. \
                     Extract the shared dependency into a new module to break the cycle."
                    .to_owned(),
            });
        }
    }

    // Sort: High first, then Medium, then Low; within same severity, by module name.
    suggestions.sort_by(|a, b| {
        a.severity.cmp(&b.severity).then_with(|| {
            let a_mod = a.module.as_deref().unwrap_or("");
            let b_mod = b.module.as_deref().unwrap_or("");
            a_mod.cmp(b_mod)
        })
    });

    suggestions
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
    use crate::types::{DepKind, ItemInfo, ItemKind, ModulePath};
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

    // -----------------------------------------------------------------------
    // Cycle metrics tests
    // -----------------------------------------------------------------------

    #[test]
    fn cycle_metrics_dag() {
        // a -> b -> c (DAG, no cycles)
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
        // a -> b -> c -> a (3-node cycle)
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
        // a -> b -> c -> b (cycle b<->c), d standalone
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
        assert!((cm.participation_ratio - 0.5).abs() < 1e-9); // 2 of 4 nodes
    }

    // -----------------------------------------------------------------------
    // Coupling metrics tests
    // -----------------------------------------------------------------------

    fn make_resolved_for_coupling() -> (DepGraph, ResolvedCrate) {
        use crate::types::{Dependency, ItemInfo, ModuleInfo, Visibility};

        let a = ModulePath::from(vec!["crate".to_owned(), "a".to_owned()]);
        let b = ModulePath::from(vec!["crate".to_owned(), "b".to_owned()]);
        let c = ModulePath::from(vec!["crate".to_owned(), "c".to_owned()]);

        // Module a: 1 trait + 1 struct (abstractness = 0.5)
        // Module b: 2 functions (abstractness = 0.0)
        // Module c: 1 trait (abstractness = 1.0)
        let mut modules = HashMap::new();
        modules.insert(a.clone(), ModuleInfo {
            path: a.clone(),
            file_path: std::path::PathBuf::from("src/a.rs"),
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
            file_path: std::path::PathBuf::from("src/b.rs"),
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
            file_path: std::path::PathBuf::from("src/c.rs"),
            items: vec![
                ItemInfo { name: "BarTrait".to_owned(), kind: ItemKind::Trait, visibility: Visibility::Public, defined_in: c.clone() },
            ],
            submodules: vec![],
            dependencies: vec![],
            item_connections: vec![],
        });

        // b -> a, c -> a: Ca(a)=2, Ce(a)=0
        // b -> a: Ce(b)=1, Ca(b)=0
        // c -> a: Ce(c)=1, Ca(c)=0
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

        assert_eq!(a_metrics.ca, 2); // b and c depend on a
        assert_eq!(a_metrics.ce, 0);
        assert_eq!(b_metrics.ca, 0);
        assert_eq!(b_metrics.ce, 1); // b depends on a
    }

    #[test]
    fn coupling_instability() {
        let (graph, resolved) = make_resolved_for_coupling();
        let mm = compute_module_metrics(&graph, &resolved);

        let a_metrics = mm.iter().find(|m| m.label.ends_with("::a")).unwrap();
        let b_metrics = mm.iter().find(|m| m.label.ends_with("::b")).unwrap();

        // a: I = 0/(2+0) = 0.0 (maximally stable)
        assert!((a_metrics.instability.unwrap() - 0.0).abs() < 1e-9);
        // b: I = 1/(0+1) = 1.0 (maximally unstable)
        assert!((b_metrics.instability.unwrap() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn coupling_abstractness() {
        let (graph, resolved) = make_resolved_for_coupling();
        let mm = compute_module_metrics(&graph, &resolved);

        let a_metrics = mm.iter().find(|m| m.label.ends_with("::a")).unwrap();
        let b_metrics = mm.iter().find(|m| m.label.ends_with("::b")).unwrap();
        let c_metrics = mm.iter().find(|m| m.label.ends_with("::c")).unwrap();

        // a: 1 trait / 2 items = 0.5
        assert!((a_metrics.abstractness.unwrap() - 0.5).abs() < 1e-9);
        // b: 0 traits / 2 items = 0.0
        assert!((b_metrics.abstractness.unwrap() - 0.0).abs() < 1e-9);
        // c: 1 trait / 1 item = 1.0
        assert!((c_metrics.abstractness.unwrap() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn coupling_distance_from_main_sequence() {
        let (graph, resolved) = make_resolved_for_coupling();
        let mm = compute_module_metrics(&graph, &resolved);

        let a_metrics = mm.iter().find(|m| m.label.ends_with("::a")).unwrap();
        // a: D = |A + I - 1| = |0.5 + 0.0 - 1| = 0.5
        assert!((a_metrics.distance.unwrap() - 0.5).abs() < 1e-9);

        let b_metrics = mm.iter().find(|m| m.label.ends_with("::b")).unwrap();
        // b: D = |0.0 + 1.0 - 1| = 0.0 (on the main sequence)
        assert!((b_metrics.distance.unwrap() - 0.0).abs() < 1e-9);
    }

    // -----------------------------------------------------------------------
    // God module & bottleneck tests
    // -----------------------------------------------------------------------

    #[test]
    fn god_module_flagged_when_fan_out_exceeds_threshold() {
        use crate::types::{Dependency, ModuleInfo};

        // Module "hub" fans out to a, b, c, d, e (fan-out=5).
        // Modules a–e have fan-out=0. Mean fan-out ≈ 0.83, σ small → hub > mean+2σ.
        let hub = ModulePath::from(vec!["crate".to_owned(), "hub".to_owned()]);
        let targets: Vec<ModulePath> = (b'a'..=b'e')
            .map(|c| ModulePath::from(vec!["crate".to_owned(), String::from(c as char)]))
            .collect();

        let mut modules = HashMap::new();
        modules.insert(hub.clone(), ModuleInfo {
            path: hub.clone(),
            file_path: std::path::PathBuf::from("src/hub.rs"),
            items: vec![],
            submodules: vec![],
            dependencies: vec![],
            item_connections: vec![],
        });
        for t in &targets {
            modules.insert(t.clone(), ModuleInfo {
                path: t.clone(),
                file_path: std::path::PathBuf::from(format!("src/{}.rs", t.name())),
                items: vec![],
                submodules: vec![],
                dependencies: vec![],
                item_connections: vec![],
            });
        }

        let dependencies: Vec<Dependency> = targets
            .iter()
            .map(|t| Dependency {
                from: hub.clone(),
                to: t.clone(),
                kind: DepKind::Use,
                item_name: None,
            })
            .collect();

        let resolved = ResolvedCrate { modules, dependencies };
        let graph = crate::graph::DepGraph::module_graph(&resolved);
        let mm = compute_module_metrics(&graph, &resolved);

        let hub_m = mm.iter().find(|m| m.label.contains("hub")).unwrap();
        assert!(hub_m.is_god_module, "hub should be flagged as god module");
        assert!(!hub_m.is_bottleneck);

        // None of the targets should be god modules
        for m in &mm {
            if !m.label.contains("hub") {
                assert!(!m.is_god_module, "{} should not be god module", m.label);
            }
        }
    }

    #[test]
    fn bottleneck_flagged_when_fan_in_exceeds_threshold() {
        use crate::types::{Dependency, ModuleInfo};

        // Module "core" is depended on by a, b, c, d, e (fan-in=5).
        let core = ModulePath::from(vec!["crate".to_owned(), "core".to_owned()]);
        let sources: Vec<ModulePath> = (b'a'..=b'e')
            .map(|c| ModulePath::from(vec!["crate".to_owned(), String::from(c as char)]))
            .collect();

        let mut modules = HashMap::new();
        modules.insert(core.clone(), ModuleInfo {
            path: core.clone(),
            file_path: std::path::PathBuf::from("src/core.rs"),
            items: vec![],
            submodules: vec![],
            dependencies: vec![],
            item_connections: vec![],
        });
        for s in &sources {
            modules.insert(s.clone(), ModuleInfo {
                path: s.clone(),
                file_path: std::path::PathBuf::from(format!("src/{}.rs", s.name())),
                items: vec![],
                submodules: vec![],
                dependencies: vec![],
                item_connections: vec![],
            });
        }

        let dependencies: Vec<Dependency> = sources
            .iter()
            .map(|s| Dependency {
                from: s.clone(),
                to: core.clone(),
                kind: DepKind::Use,
                item_name: None,
            })
            .collect();

        let resolved = ResolvedCrate { modules, dependencies };
        let graph = crate::graph::DepGraph::module_graph(&resolved);
        let mm = compute_module_metrics(&graph, &resolved);

        let core_m = mm.iter().find(|m| m.label.contains("core")).unwrap();
        assert!(core_m.is_bottleneck, "core should be flagged as bottleneck");
        assert!(!core_m.is_god_module);
    }

    #[test]
    fn no_flags_when_uniform_distribution() {
        use crate::types::{Dependency, ModuleInfo};

        // a -> b, b -> c: uniform fan-out/in, no flags
        let a = ModulePath::from(vec!["crate".to_owned(), "a".to_owned()]);
        let b = ModulePath::from(vec!["crate".to_owned(), "b".to_owned()]);
        let c = ModulePath::from(vec!["crate".to_owned(), "c".to_owned()]);

        let mut modules = HashMap::new();
        for p in [&a, &b, &c] {
            modules.insert(p.clone(), ModuleInfo {
                path: p.clone(),
                file_path: std::path::PathBuf::from("src/x.rs"),
                items: vec![],
                submodules: vec![],
                dependencies: vec![],
                item_connections: vec![],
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
            assert!(!m.is_god_module, "{} should not be god module", m.label);
            assert!(!m.is_bottleneck, "{} should not be bottleneck", m.label);
        }
    }

    // -----------------------------------------------------------------------
    // Depth & width tests
    // -----------------------------------------------------------------------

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
        // a -> b -> c: depth=2, width=1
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
        // a -> {b, c, d}: depth=1, width=3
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

    // -----------------------------------------------------------------------
    // Tangling tests
    // -----------------------------------------------------------------------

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
        // Module graph: a -> b, all edges cross modules → tangling = 1.0
        let mut g = DiGraph::new();
        let a = g.add_node(module_node("a"));
        let b = g.add_node(module_node("b"));
        g.add_edge(a, b, GraphEdge { kind: DepKind::Use, item_name: None });
        let m = compute_metrics(&wrap(g));
        assert!((m.tangling.unwrap() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn tangling_self_edges_are_intra_module() {
        // Items in the same module connected → tangling = 0.0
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
        // 2 edges: 1 intra-module, 1 cross-module → tangling = 0.5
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
        // Intra-module edge
        g.add_edge(item_a1, item_a2, GraphEdge { kind: DepKind::Calls, item_name: None });
        // Cross-module edge
        g.add_edge(item_a1, item_b1, GraphEdge { kind: DepKind::Use, item_name: None });
        let m = compute_metrics(&wrap(g));
        assert!((m.tangling.unwrap() - 0.5).abs() < 1e-9);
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
        let items = vec![
            ItemInfo {
                name: "Foo".to_owned(),
                kind: ItemKind::Struct,
                visibility: crate::types::Visibility::Public,
                defined_in: ModulePath::from(["crate", "m"]),
            },
        ];
        assert_eq!(compute_lcom4(&items, &[]), 1);
    }

    #[test]
    fn lcom4_two_unrelated_items() {
        let m = ModulePath::from(["crate", "m"]);
        let items = vec![
            ItemInfo { name: "Foo".to_owned(), kind: ItemKind::Struct, visibility: crate::types::Visibility::Public, defined_in: m.clone() },
            ItemInfo { name: "Bar".to_owned(), kind: ItemKind::Struct, visibility: crate::types::Visibility::Public, defined_in: m.clone() },
        ];
        // No connections → 2 components
        assert_eq!(compute_lcom4(&items, &[]), 2);
    }

    #[test]
    fn lcom4_connected_items() {
        let m = ModulePath::from(["crate", "m"]);
        let items = vec![
            ItemInfo { name: "Foo".to_owned(), kind: ItemKind::Struct, visibility: crate::types::Visibility::Public, defined_in: m.clone() },
            ItemInfo { name: "bar_fn".to_owned(), kind: ItemKind::Function, visibility: crate::types::Visibility::Public, defined_in: m.clone() },
        ];
        // Foo connected to bar_fn via impl block → 1 component
        let connections = vec![("Foo".to_owned(), "bar_fn".to_owned())];
        assert_eq!(compute_lcom4(&items, &connections), 1);
    }

    #[test]
    fn lcom4_transitive_connection() {
        let m = ModulePath::from(["crate", "m"]);
        let items = vec![
            ItemInfo { name: "A".to_owned(), kind: ItemKind::Struct, visibility: crate::types::Visibility::Public, defined_in: m.clone() },
            ItemInfo { name: "B".to_owned(), kind: ItemKind::Function, visibility: crate::types::Visibility::Public, defined_in: m.clone() },
            ItemInfo { name: "C".to_owned(), kind: ItemKind::Function, visibility: crate::types::Visibility::Public, defined_in: m.clone() },
        ];
        // A-B connected, B-C connected → all in one component
        let connections = vec![
            ("A".to_owned(), "B".to_owned()),
            ("B".to_owned(), "C".to_owned()),
        ];
        assert_eq!(compute_lcom4(&items, &connections), 1);
    }

    #[test]
    fn lcom4_two_clusters() {
        let m = ModulePath::from(["crate", "m"]);
        let items = vec![
            ItemInfo { name: "A".to_owned(), kind: ItemKind::Struct, visibility: crate::types::Visibility::Public, defined_in: m.clone() },
            ItemInfo { name: "B".to_owned(), kind: ItemKind::Function, visibility: crate::types::Visibility::Public, defined_in: m.clone() },
            ItemInfo { name: "C".to_owned(), kind: ItemKind::Struct, visibility: crate::types::Visibility::Public, defined_in: m.clone() },
            ItemInfo { name: "D".to_owned(), kind: ItemKind::Function, visibility: crate::types::Visibility::Public, defined_in: m.clone() },
        ];
        // A-B connected, C-D connected → 2 components
        let connections = vec![
            ("A".to_owned(), "B".to_owned()),
            ("C".to_owned(), "D".to_owned()),
        ];
        assert_eq!(compute_lcom4(&items, &connections), 2);
    }

    // -----------------------------------------------------------------------
    // Architecture Health Score tests
    // -----------------------------------------------------------------------

    fn healthy_metrics() -> (GraphMetrics, CycleMetrics, Vec<ModuleMetrics>) {
        let gm = GraphMetrics {
            spanning_tree_count: 1.0,
            entropy: 0.0,
            node_count: 3,
            edge_count: 2,
            normalized_entropy: Some(0.1),
            component_count: 1,
            density: Some(0.33),
            max_fan_in: None,
            max_fan_out: None,
            max_depth: 2,
            max_width: 1,
            tangling: Some(0.1),
        };
        let cm = CycleMetrics {
            cycle_count: 0,
            largest_cycle_size: 0,
            participation_ratio: 0.0,
        };
        let mm = vec![
            ModuleMetrics {
                label: "a".to_owned(), ca: 1, ce: 0, instability: Some(0.0),
                abstractness: Some(0.5), distance: Some(0.1), fan_in: 1, fan_out: 0,
                in_cycle: false, lcom4: 1, is_god_module: false, is_bottleneck: false,
            },
            ModuleMetrics {
                label: "b".to_owned(), ca: 0, ce: 1, instability: Some(1.0),
                abstractness: Some(0.0), distance: Some(0.0), fan_in: 0, fan_out: 1,
                in_cycle: false, lcom4: 1, is_god_module: false, is_bottleneck: false,
            },
        ];
        (gm, cm, mm)
    }

    #[test]
    fn ahs_healthy_codebase_low_score() {
        let (gm, cm, mm) = healthy_metrics();
        let score = compute_ahs(&gm, &cm, &mm, &AhsWeights::default());
        assert!(score < 0.3, "healthy codebase should have AHS < 0.3, got {score}");
    }

    #[test]
    fn ahs_unhealthy_codebase_high_score() {
        let gm = GraphMetrics {
            spanning_tree_count: 100.0,
            entropy: 4.6,
            node_count: 5,
            edge_count: 10,
            normalized_entropy: Some(0.9),
            component_count: 1,
            density: Some(0.8),
            max_fan_in: None,
            max_fan_out: None,
            max_depth: 4,
            max_width: 3,
            tangling: Some(0.9),
        };
        let cm = CycleMetrics {
            cycle_count: 2,
            largest_cycle_size: 4,
            participation_ratio: 0.8,
        };
        let mm = vec![
            ModuleMetrics {
                label: "x".to_owned(), ca: 0, ce: 4, instability: Some(1.0),
                abstractness: Some(0.0), distance: Some(0.8), fan_in: 0, fan_out: 4,
                in_cycle: true, lcom4: 5, is_god_module: true, is_bottleneck: false,
            },
            ModuleMetrics {
                label: "y".to_owned(), ca: 4, ce: 0, instability: Some(0.0),
                abstractness: Some(0.0), distance: Some(0.9), fan_in: 4, fan_out: 0,
                in_cycle: true, lcom4: 3, is_god_module: false, is_bottleneck: true,
            },
        ];
        let score = compute_ahs(&gm, &cm, &mm, &AhsWeights::default());
        assert!(score > 0.6, "unhealthy codebase should have AHS > 0.6, got {score}");
    }

    #[test]
    fn ahs_zero_on_empty_modules() {
        let gm = GraphMetrics {
            spanning_tree_count: 0.0, entropy: 0.0, node_count: 0, edge_count: 0,
            normalized_entropy: None, component_count: 0, density: None,
            max_fan_in: None, max_fan_out: None, max_depth: 0, max_width: 0,
            tangling: None,
        };
        let cm = CycleMetrics { cycle_count: 0, largest_cycle_size: 0, participation_ratio: 0.0 };
        let score = compute_ahs(&gm, &cm, &[], &AhsWeights::default());
        assert!((score - 0.0).abs() < 1e-9);
    }

    #[test]
    fn ahs_respects_custom_weights() {
        let (gm, cm, mm) = healthy_metrics();
        // Zero out all weights except tangling, which is 0.1 → score ≈ 0.1
        let weights = AhsWeights {
            avg_distance: 0.0,
            cycle_ratio: 0.0,
            tangling: 1.0,
            avg_lcom4: 0.0,
            normalized_entropy: 0.0,
        };
        let score = compute_ahs(&gm, &cm, &mm, &weights);
        assert!((score - 0.1).abs() < 1e-9, "expected ~0.1, got {score}");
    }

    // -----------------------------------------------------------------------
    // Suggestion engine tests
    // -----------------------------------------------------------------------

    fn make_default_gm() -> GraphMetrics {
        GraphMetrics {
            spanning_tree_count: 1.0, entropy: 0.0, node_count: 3, edge_count: 2,
            normalized_entropy: Some(0.1), component_count: 1, density: Some(0.33),
            max_fan_in: None, max_fan_out: None, max_depth: 2, max_width: 1,
            tangling: Some(0.3),
        }
    }

    fn make_default_cm() -> CycleMetrics {
        CycleMetrics { cycle_count: 0, largest_cycle_size: 0, participation_ratio: 0.0 }
    }

    fn make_module_mm(label: &str, lcom4: usize, fan_in: usize, fan_out: usize,
                      abstractness: Option<f64>, instability: Option<f64>,
                      in_cycle: bool, is_god: bool, is_bottleneck: bool) -> ModuleMetrics {
        let distance = match (abstractness, instability) {
            (Some(a), Some(i)) => Some((a + i - 1.0).abs()),
            _ => None,
        };
        ModuleMetrics {
            label: label.to_owned(), ca: fan_in, ce: fan_out,
            instability, abstractness, distance, fan_in, fan_out,
            in_cycle, lcom4, is_god_module: is_god, is_bottleneck,
        }
    }

    #[test]
    fn suggestion_lcom4_split() {
        let gm = make_default_gm();
        let cm = make_default_cm();
        let mm = vec![make_module_mm("crate::big", 5, 1, 1, Some(0.5), Some(0.5), false, false, false)];
        let suggestions = generate_suggestions(&gm, &cm, &mm, 0.2);
        assert!(
            suggestions.iter().any(|s| s.category == "cohesion" && s.module.as_deref() == Some("crate::big")),
            "expected cohesion suggestion for LCOM4=5, got: {suggestions:?}"
        );
    }

    #[test]
    fn suggestion_zone_of_pain() {
        let gm = make_default_gm();
        let cm = make_default_cm();
        let mm = vec![make_module_mm("crate::types", 0, 5, 0, Some(0.0), Some(0.0), false, false, false)];
        let suggestions = generate_suggestions(&gm, &cm, &mm, 0.2);
        assert!(
            suggestions.iter().any(|s| s.category == "coupling" && s.description.contains("Zone of Pain")),
            "expected Zone of Pain suggestion, got: {suggestions:?}"
        );
    }

    #[test]
    fn suggestion_cycle_participants() {
        let gm = make_default_gm();
        let cm = CycleMetrics { cycle_count: 1, largest_cycle_size: 3, participation_ratio: 0.5 };
        let mm = vec![
            make_module_mm("crate::a", 1, 1, 1, Some(0.5), Some(0.5), true, false, false),
            make_module_mm("crate::b", 1, 1, 1, Some(0.5), Some(0.5), true, false, false),
        ];
        let suggestions = generate_suggestions(&gm, &cm, &mm, 0.3);
        // Should have a crate-wide cycle suggestion + per-module cycle suggestions
        assert!(
            suggestions.iter().any(|s| s.category == "cycle" && s.module.is_none()),
            "expected crate-wide cycle suggestion"
        );
        assert!(
            suggestions.iter().any(|s| s.category == "cycle" && s.module.as_deref() == Some("crate::a")),
            "expected per-module cycle suggestion for crate::a"
        );
    }

    #[test]
    fn suggestion_healthy_no_suggestions() {
        let gm = make_default_gm();
        let cm = make_default_cm();
        let mm = vec![
            make_module_mm("crate::a", 1, 1, 1, Some(0.5), Some(0.5), false, false, false),
            make_module_mm("crate::b", 1, 1, 1, Some(0.5), Some(0.5), false, false, false),
        ];
        let suggestions = generate_suggestions(&gm, &cm, &mm, 0.2);
        assert!(suggestions.is_empty(), "healthy codebase should produce no suggestions, got: {suggestions:?}");
    }

    #[test]
    fn suggestion_sorted_by_severity() {
        let gm = GraphMetrics {
            tangling: Some(0.95),
            ..make_default_gm()
        };
        let cm = CycleMetrics { cycle_count: 1, largest_cycle_size: 2, participation_ratio: 0.5 };
        let mm = vec![
            make_module_mm("crate::a", 1, 1, 1, Some(0.5), Some(0.5), true, false, false),
            make_module_mm("crate::z", 7, 1, 1, Some(0.5), Some(0.5), false, false, false),
        ];
        let suggestions = generate_suggestions(&gm, &cm, &mm, 0.8);
        // First suggestions should be High severity
        assert_eq!(suggestions[0].severity, Severity::High);
        // Verify ordering: all High before Medium before Low
        let severities: Vec<Severity> = suggestions.iter().map(|s| s.severity).collect();
        for w in severities.windows(2) {
            assert!(w[0] <= w[1], "suggestions not sorted by severity: {severities:?}");
        }
    }

    #[test]
    fn suggestion_god_module() {
        let gm = make_default_gm();
        let cm = make_default_cm();
        let mm = vec![make_module_mm("crate::hub", 1, 0, 8, Some(0.0), Some(1.0), false, true, false)];
        let suggestions = generate_suggestions(&gm, &cm, &mm, 0.3);
        assert!(
            suggestions.iter().any(|s| s.category == "responsibility" && s.description.contains("God module")),
            "expected god module suggestion, got: {suggestions:?}"
        );
    }

    #[test]
    fn suggestion_bottleneck() {
        let gm = make_default_gm();
        let cm = make_default_cm();
        let mm = vec![make_module_mm("crate::core", 1, 10, 0, Some(0.0), Some(0.0), false, false, true)];
        let suggestions = generate_suggestions(&gm, &cm, &mm, 0.3);
        assert!(
            suggestions.iter().any(|s| s.category == "coupling" && s.description.contains("Bottleneck")),
            "expected bottleneck suggestion, got: {suggestions:?}"
        );
    }
}
