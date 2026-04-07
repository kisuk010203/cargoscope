//! DOT (Graphviz) graph export.

use std::collections::HashMap;
use std::fmt::Write as FmtWrite;
use std::io::Write;

use petgraph::visit::EdgeRef;

use crate::graph::{DepGraph, GraphNode};
use crate::metrics::ModuleMetrics;
use crate::types::ItemKind;

/// Export the graph in DOT format for Graphviz rendering.
pub fn to_dot(graph: &DepGraph, writer: &mut dyn Write) -> std::io::Result<()> {
    let s = build_dot(graph);
    writer.write_all(s.as_bytes())
}

/// Export the graph in DOT format as a [`String`].
#[must_use]
pub fn to_dot_string(graph: &DepGraph) -> String {
    build_dot(graph)
}

/// Core DOT builder.
fn build_dot(graph: &DepGraph) -> String {
    let g = &graph.graph;
    let mut out = String::new();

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
            let node_def = dot_node_def(idx, &g[idx]);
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
        let _ = writeln!(out, "    n{src} -> n{tgt} [label=\"{kind_label}{item_part}\"];");
    }

    out.push_str("}\n");
    out
}

/// Export the graph in DOT format with color-coded nodes as a [`String`].
#[must_use]
pub fn to_dot_colored_string(graph: &DepGraph, module_metrics: &[ModuleMetrics]) -> String {
    build_dot_colored(graph, module_metrics)
}

/// Core colored DOT builder.
fn build_dot_colored(graph: &DepGraph, module_metrics: &[ModuleMetrics]) -> String {
    let g = &graph.graph;
    let mut out = String::new();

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
        let _ = writeln!(out, "    n{src} -> n{tgt} [label=\"{kind_label}{item_part}\"];");
    }

    out.push_str("}\n");
    out
}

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

fn distance_to_color(d: f64) -> String {
    let d = d.clamp(0.0, 1.0);
    let r = (102.0 + d * 102.0) as u8;
    let green = (204.0 - d * 102.0) as u8;
    let b = 102_u8;
    format!("#{r:02X}{green:02X}{b:02X}")
}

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

fn module_fill_color(item_count: usize) -> String {
    let clamped = item_count.min(20) as u32;
    let brightness = 255u32.saturating_sub(clamped * (255 - 85) / 20);
    format!("#{brightness:02X}{brightness:02X}{brightness:02X}")
}

pub(super) fn item_kind_str(kind: ItemKind) -> &'static str {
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

fn dot_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

fn dot_id(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DepGraph, GraphEdge, GraphNode};
    use crate::types::{DepKind, ItemKind, ModulePath};
    use petgraph::graph::DiGraph;
    use std::collections::HashMap;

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
        g.add_edge(mod_idx, item_idx, GraphEdge {
            kind: DepKind::Use,
            item_name: Some("MyStruct".to_owned()),
        });

        let mut module_indices = HashMap::new();
        module_indices.insert(mod_path.clone(), mod_idx);
        let mut item_indices = HashMap::new();
        item_indices.insert((mod_path, "MyStruct".to_owned()), item_idx);

        DepGraph { graph: g, module_indices, item_indices }
    }

    #[test]
    fn dot_string_starts_with_digraph() {
        let s = to_dot_string(&tiny_graph());
        assert!(s.starts_with("digraph dep_graph {"));
    }

    #[test]
    fn dot_contains_module_node() {
        let s = to_dot_string(&tiny_graph());
        assert!(s.contains("crate::foo"));
        assert!(s.contains("shape=box"));
    }

    #[test]
    fn dot_contains_item_node() {
        let s = to_dot_string(&tiny_graph());
        assert!(s.contains("MyStruct"));
        assert!(s.contains("shape=ellipse"));
    }

    #[test]
    fn dot_contains_edge() {
        let s = to_dot_string(&tiny_graph());
        assert!(s.contains("->"));
        assert!(s.contains("use"));
    }

    #[test]
    fn dot_contains_cluster_subgraph() {
        let s = to_dot_string(&tiny_graph());
        assert!(s.contains("subgraph cluster_crate"));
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
        assert_eq!(module_fill_color(20), "#555555");
        assert_eq!(module_fill_color(100), "#555555");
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
