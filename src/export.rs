//! Graph export: DOT (Graphviz) and JSON formats.
//!
//! This module provides functions to serialize a [`DepGraph`] to two formats:
//!
//! - **DOT** – suitable for rendering with Graphviz (`dot`, `neato`, …).
//! - **JSON** – a simple `{ nodes, edges }` structure using `serde_json`.
//!
//! All public entry points accept a `&mut dyn Write` for maximum flexibility,
//! with convenience wrappers that return a `String`.

use std::collections::HashMap;
use std::fmt::Write as FmtWrite;
use std::io::Write;

use petgraph::visit::EdgeRef;
use serde::Serialize;

use crate::graph::{DepGraph, GraphNode};
use crate::metrics::{GraphMetrics, ModuleMetrics};
use crate::types::ItemKind;

// ---------------------------------------------------------------------------
// DOT export
// ---------------------------------------------------------------------------

/// Export the graph in DOT format for Graphviz rendering.
///
/// Modules are rendered as box-shaped nodes; items as ellipses.
/// Nodes are grouped into `subgraph cluster_<crate>` blocks per crate root.
/// Module fill colour scales with item count (more items → darker grey).
pub fn to_dot(graph: &DepGraph, writer: &mut dyn Write) -> std::io::Result<()> {
    let s = build_dot(graph);
    writer.write_all(s.as_bytes())
}

/// Export the graph in DOT format as a [`String`].
#[must_use]
pub fn to_dot_string(graph: &DepGraph) -> String {
    build_dot(graph)
}

/// Core DOT builder — all allocation happens here so `to_dot` and
/// `to_dot_string` share a single implementation.
fn build_dot(graph: &DepGraph) -> String {
    let g = &graph.graph;
    let mut out = String::new();

    out.push_str("digraph dep_graph {\n");
    out.push_str("    node [fontname=\"Helvetica\"];\n");
    out.push_str("    edge [fontname=\"Helvetica\" fontsize=10];\n\n");

    // --- Group node indices by crate root (first ModulePath segment). -------
    // We collect (crate_name → Vec<NodeIndex>) so we can emit subgraphs.
    let mut crate_clusters: HashMap<String, Vec<petgraph::graph::NodeIndex>> = HashMap::new();

    for idx in g.node_indices() {
        let crate_name = crate_of_node(&g[idx]);
        crate_clusters
            .entry(crate_name)
            .or_default()
            .push(idx);
    }

    // Emit one subgraph per crate, then stray nodes (no crate root).
    let mut sorted_crates: Vec<&String> = crate_clusters.keys().collect();
    sorted_crates.sort();

    for crate_name in sorted_crates {
        let indices = &crate_clusters[crate_name];
        let _ = writeln!(out, "    subgraph cluster_{} {{", dot_id(crate_name));
        let _ = writeln!(
            out,
            "        label=\"{}\";",
            dot_escape(crate_name)
        );
        out.push_str("        style=dashed;\n");

        for &idx in indices {
            let node_def = dot_node_def(idx, &g[idx]);
            let _ = writeln!(out, "        {node_def}");
        }

        out.push_str("    }\n\n");
    }

    // --- Edges. -------------------------------------------------------------
    for edge in g.edge_references() {
        let src = edge.source().index();
        let tgt = edge.target().index();
        let kind_label = edge.weight().kind.to_string();
        let item_part = edge
            .weight()
            .item_name
            .as_deref()
            .map(|n| format!(" ({n})"))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "    n{src} -> n{tgt} [label=\"{kind_label}{item_part}\"];"
        );
    }

    out.push_str("}\n");
    out
}

/// Export the graph in DOT format with color-coded nodes as a [`String`].
///
/// Nodes are colored by distance from main sequence (green → red).
/// Modules participating in cycles get a bold red border.
#[must_use]
pub fn to_dot_colored_string(graph: &DepGraph, module_metrics: &[ModuleMetrics]) -> String {
    build_dot_colored(graph, module_metrics)
}

/// Core colored DOT builder.
fn build_dot_colored(graph: &DepGraph, module_metrics: &[ModuleMetrics]) -> String {
    let g = &graph.graph;
    let mut out = String::new();

    // Build lookup: module label → metrics.
    let metrics_map: HashMap<&str, &ModuleMetrics> = module_metrics
        .iter()
        .map(|m| (m.label.as_str(), m))
        .collect();

    out.push_str("digraph dep_graph {\n");
    out.push_str("    node [fontname=\"Helvetica\"];\n");
    out.push_str("    edge [fontname=\"Helvetica\" fontsize=10];\n\n");

    let mut crate_clusters: HashMap<String, Vec<petgraph::graph::NodeIndex>> = HashMap::new();
    for idx in g.node_indices() {
        let crate_name = crate_of_node(&g[idx]);
        crate_clusters.entry(crate_name).or_default().push(idx);
    }

    let mut sorted_crates: Vec<&String> = crate_clusters.keys().collect();
    sorted_crates.sort();

    for crate_name in sorted_crates {
        let indices = &crate_clusters[crate_name];
        let _ = writeln!(out, "    subgraph cluster_{} {{", dot_id(crate_name));
        let _ = writeln!(out, "        label=\"{}\";", dot_escape(crate_name));
        out.push_str("        style=dashed;\n");

        for &idx in indices {
            let node_def = dot_node_def_colored(idx, &g[idx], &metrics_map);
            let _ = writeln!(out, "        {node_def}");
        }

        out.push_str("    }\n\n");
    }

    for edge in g.edge_references() {
        let src = edge.source().index();
        let tgt = edge.target().index();
        let kind_label = edge.weight().kind.to_string();
        let item_part = edge
            .weight()
            .item_name
            .as_deref()
            .map(|n| format!(" ({n})"))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "    n{src} -> n{tgt} [label=\"{kind_label}{item_part}\"];"
        );
    }

    out.push_str("}\n");
    out
}

/// Build a colored DOT node definition.
fn dot_node_def_colored(
    idx: petgraph::graph::NodeIndex,
    node: &GraphNode,
    metrics_map: &HashMap<&str, &ModuleMetrics>,
) -> String {
    match node {
        GraphNode::Module { path, .. } => {
            let label_str = path.to_string();
            let label = dot_escape(&label_str);
            let mm = metrics_map.get(label_str.as_str());

            let fill = mm
                .and_then(|m| m.distance)
                .map(distance_to_color)
                .unwrap_or_else(|| "#CCCCCC".to_owned());

            let border = if mm.is_some_and(|m| m.in_cycle) {
                " color=\"#CC0000\" penwidth=3"
            } else {
                ""
            };

            format!(
                "n{} [label=\"{label}\" shape=box style=filled fillcolor=\"{fill}\"{border}];",
                idx.index()
            )
        }
        GraphNode::Item { name, kind, .. } => {
            let label = dot_escape(name);
            let kind_str = item_kind_str(*kind);
            format!(
                "n{} [label=\"{label}\\n<{kind_str}>\" shape=ellipse];",
                idx.index()
            )
        }
    }
}

/// Map distance-from-main-sequence (0.0–1.0) to a green→yellow→red gradient.
/// D=0 → #66CC66 (green, healthy), D=0.5 → #CCCC66 (yellow), D=1.0 → #CC6666 (red).
fn distance_to_color(d: f64) -> String {
    let d = d.clamp(0.0, 1.0);
    // Red channel: 102 → 204 as D goes 0 → 1
    let r = (102.0 + d * 102.0) as u8;
    // Green channel: 204 → 102 as D goes 0 → 1
    let green = (204.0 - d * 102.0) as u8;
    let b = 102_u8;
    format!("#{r:02X}{green:02X}{b:02X}")
}

/// Returns the first segment of the module path embedded in a node,
/// which identifies the owning crate.
fn crate_of_node(node: &GraphNode) -> String {
    match node {
        GraphNode::Module { path, .. } => {
            path.segments().first().cloned().unwrap_or_default()
        }
        GraphNode::Item { module, .. } => {
            module.segments().first().cloned().unwrap_or_default()
        }
    }
}

/// Build the DOT node definition line (without trailing newline).
fn dot_node_def(idx: petgraph::graph::NodeIndex, node: &GraphNode) -> String {
    match node {
        GraphNode::Module { path, item_count } => {
            let label = dot_escape(&path.to_string());
            let fill = module_fill_color(*item_count);
            format!(
                "n{} [label=\"{label}\" shape=box style=filled fillcolor=\"{fill}\"];",
                idx.index()
            )
        }
        GraphNode::Item { name, kind, .. } => {
            let label = dot_escape(name);
            let kind_str = item_kind_str(*kind);
            format!(
                "n{} [label=\"{label}\\n<{kind_str}>\" shape=ellipse];",
                idx.index()
            )
        }
    }
}

/// Map item count to a greyscale fill for module nodes.
/// Empty modules are white; saturates to `#555555` at 20+ items.
fn module_fill_color(item_count: usize) -> String {
    // Map 0..=20 → 255..=85 (lighter to darker).
    let clamped = item_count.min(20) as u32;
    let brightness = 255u32.saturating_sub(clamped * (255 - 85) / 20);
    format!("#{brightness:02X}{brightness:02X}{brightness:02X}")
}

/// Convert an [`ItemKind`] to a short lowercase string for node labels.
fn item_kind_str(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Struct => "struct",
        ItemKind::Enum => "enum",
        ItemKind::Trait => "trait",
        ItemKind::Function => "fn",
        ItemKind::Const => "const",
        ItemKind::TypeAlias => "type",
        ItemKind::Macro => "macro",
    }
}

/// Escape a string for use inside a DOT double-quoted attribute value.
fn dot_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// Turn an arbitrary string into a valid DOT identifier (alphanumeric + `_`).
fn dot_id(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect()
}

// ---------------------------------------------------------------------------
// JSON export
// ---------------------------------------------------------------------------

/// Serialisable representation of a single graph node.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum JsonNode<'a> {
    Module {
        id: usize,
        label: String,
        item_count: usize,
    },
    Item {
        id: usize,
        label: &'a str,
        item_kind: &'static str,
        module: String,
    },
}

/// Serialisable representation of a single graph edge.
#[derive(Serialize)]
struct JsonEdge<'a> {
    source: usize,
    target: usize,
    kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    item_name: Option<&'a str>,
}

/// Top-level JSON payload.
#[derive(Serialize)]
struct JsonGraph<'a> {
    nodes: Vec<JsonNode<'a>>,
    edges: Vec<JsonEdge<'a>>,
}

/// Export the graph in JSON format (nodes + edges arrays).
pub fn to_json(graph: &DepGraph, writer: &mut dyn Write) -> std::io::Result<()> {
    let payload = build_json(graph);
    let bytes = serde_json::to_vec_pretty(&payload)
        .map_err(std::io::Error::other)?;
    writer.write_all(&bytes)
}

/// Export the graph in JSON format as a [`String`].
#[must_use]
pub fn to_json_string(graph: &DepGraph) -> String {
    let payload = build_json(graph);
    serde_json::to_string_pretty(&payload).unwrap_or_default()
}

/// Build the serialisable [`JsonGraph`] from a [`DepGraph`].
fn build_json(graph: &DepGraph) -> JsonGraph<'_> {
    let g = &graph.graph;

    let nodes: Vec<JsonNode<'_>> = g
        .node_indices()
        .map(|idx| match &g[idx] {
            GraphNode::Module { path, item_count } => JsonNode::Module {
                id: idx.index(),
                label: path.to_string(),
                item_count: *item_count,
            },
            GraphNode::Item { name, kind, module } => JsonNode::Item {
                id: idx.index(),
                label: name.as_str(),
                item_kind: item_kind_str(*kind),
                module: module.to_string(),
            },
        })
        .collect();

    let edges: Vec<JsonEdge<'_>> = g
        .edge_references()
        .map(|e| JsonEdge {
            source: e.source().index(),
            target: e.target().index(),
            kind: e.weight().kind.to_string(),
            item_name: e.weight().item_name.as_deref(),
        })
        .collect();

    JsonGraph { nodes, edges }
}

/// Top-level JSON payload with metrics included.
#[derive(Serialize)]
struct JsonGraphWithMetrics<'a> {
    nodes: Vec<JsonNode<'a>>,
    edges: Vec<JsonEdge<'a>>,
    metrics: GraphMetrics,
}

/// Export the graph in JSON format with metrics included as a [`String`].
#[must_use]
pub fn to_json_with_metrics_string(graph: &DepGraph) -> String {
    let base = build_json(graph);
    let metrics = crate::metrics::compute_metrics(graph);
    let payload = JsonGraphWithMetrics {
        nodes: base.nodes,
        edges: base.edges,
        metrics,
    };
    serde_json::to_string_pretty(&payload).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DepGraph, GraphEdge, GraphNode};
    use crate::types::{DepKind, ItemKind, ModulePath};
    use petgraph::graph::DiGraph;
    use std::collections::HashMap;

    /// Build a minimal two-node, one-edge graph for testing.
    ///
    /// Graph:
    ///   Module("crate::foo", 2 items) --use--> Item("MyStruct", struct, crate::foo)
    fn tiny_graph() -> DepGraph {
        let mut g: DiGraph<GraphNode, GraphEdge> = DiGraph::new();

        let mod_path = ModulePath::from(["crate", "foo"]);
        let mod_idx = g.add_node(GraphNode::Module {
            path: mod_path.clone(),
            item_count: 2,
        });

        let item_idx = g.add_node(GraphNode::Item {
            name: "MyStruct".to_owned(),
            kind: ItemKind::Struct,
            module: mod_path.clone(),
        });

        g.add_edge(
            mod_idx,
            item_idx,
            GraphEdge {
                kind: DepKind::Use,
                item_name: Some("MyStruct".to_owned()),
            },
        );

        let mut module_indices = HashMap::new();
        module_indices.insert(mod_path.clone(), mod_idx);

        let mut item_indices = HashMap::new();
        item_indices.insert((mod_path, "MyStruct".to_owned()), item_idx);

        DepGraph {
            graph: g,
            module_indices,
            item_indices,
        }
    }

    // -----------------------------------------------------------------------
    // DOT tests
    // -----------------------------------------------------------------------

    #[test]
    fn dot_string_starts_with_digraph() {
        let g = tiny_graph();
        let s = to_dot_string(&g);
        assert!(s.starts_with("digraph dep_graph {"), "got: {s}");
    }

    #[test]
    fn dot_contains_module_node() {
        let g = tiny_graph();
        let s = to_dot_string(&g);
        assert!(s.contains("crate::foo"), "module label missing:\n{s}");
        assert!(s.contains("shape=box"), "module shape missing:\n{s}");
    }

    #[test]
    fn dot_contains_item_node() {
        let g = tiny_graph();
        let s = to_dot_string(&g);
        assert!(s.contains("MyStruct"), "item label missing:\n{s}");
        assert!(s.contains("shape=ellipse"), "item shape missing:\n{s}");
    }

    #[test]
    fn dot_contains_edge() {
        let g = tiny_graph();
        let s = to_dot_string(&g);
        assert!(s.contains("->"), "no edges in DOT output:\n{s}");
        assert!(s.contains("use"), "edge kind label missing:\n{s}");
    }

    #[test]
    fn dot_contains_cluster_subgraph() {
        let g = tiny_graph();
        let s = to_dot_string(&g);
        assert!(
            s.contains("subgraph cluster_crate"),
            "cluster subgraph missing:\n{s}"
        );
    }

    #[test]
    fn dot_write_matches_string() {
        let g = tiny_graph();
        let mut buf = Vec::new();
        to_dot(&g, &mut buf).unwrap();
        let from_write = String::from_utf8(buf).unwrap();
        assert_eq!(from_write, to_dot_string(&g));
    }

    #[test]
    fn module_fill_color_empty_is_white() {
        assert_eq!(module_fill_color(0), "#FFFFFF");
    }

    #[test]
    fn module_fill_color_saturates() {
        // 20+ items → #555555
        assert_eq!(module_fill_color(20), "#555555");
        assert_eq!(module_fill_color(100), "#555555");
    }

    // -----------------------------------------------------------------------
    // JSON tests
    // -----------------------------------------------------------------------

    #[test]
    fn json_string_is_valid() {
        let g = tiny_graph();
        let s = to_json_string(&g);
        let v: serde_json::Value = serde_json::from_str(&s).expect("invalid JSON");
        assert!(v.get("nodes").is_some());
        assert!(v.get("edges").is_some());
    }

    #[test]
    fn json_node_count() {
        let g = tiny_graph();
        let s = to_json_string(&g);
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["nodes"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn json_edge_count() {
        let g = tiny_graph();
        let s = to_json_string(&g);
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["edges"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn json_module_node_fields() {
        let g = tiny_graph();
        let s = to_json_string(&g);
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        let nodes = v["nodes"].as_array().unwrap();
        let module_node = nodes
            .iter()
            .find(|n| n["kind"] == "module")
            .expect("no module node");
        assert_eq!(module_node["label"], "crate::foo");
        assert_eq!(module_node["item_count"], 2);
    }

    #[test]
    fn json_item_node_fields() {
        let g = tiny_graph();
        let s = to_json_string(&g);
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        let nodes = v["nodes"].as_array().unwrap();
        let item_node = nodes
            .iter()
            .find(|n| n["kind"] == "item")
            .expect("no item node");
        assert_eq!(item_node["label"], "MyStruct");
        assert_eq!(item_node["item_kind"], "struct");
        assert_eq!(item_node["module"], "crate::foo");
    }

    #[test]
    fn json_edge_fields() {
        let g = tiny_graph();
        let s = to_json_string(&g);
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        let edges = v["edges"].as_array().unwrap();
        assert_eq!(edges.len(), 1);
        let edge = &edges[0];
        assert_eq!(edge["kind"], "use");
        assert_eq!(edge["item_name"], "MyStruct");
    }

    #[test]
    fn json_write_matches_string() {
        let g = tiny_graph();
        let mut buf = Vec::new();
        to_json(&g, &mut buf).unwrap();
        let from_write = String::from_utf8(buf).unwrap();
        assert_eq!(from_write, to_json_string(&g));
    }

    #[test]
    fn dot_escape_handles_quotes() {
        assert_eq!(dot_escape("he said \"hi\""), "he said \\\"hi\\\"");
    }

    #[test]
    fn dot_escape_handles_backslash() {
        assert_eq!(dot_escape("a\\b"), "a\\\\b");
    }
}
