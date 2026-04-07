//! JSON graph export.

use std::io::Write;

use petgraph::visit::EdgeRef;
use serde::Serialize;

use crate::graph::{DepGraph, GraphNode};
use crate::metrics::GraphMetrics;

use super::dot::item_kind_str;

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
    fn json_string_is_valid() {
        let s = to_json_string(&tiny_graph());
        let v: serde_json::Value = serde_json::from_str(&s).expect("invalid JSON");
        assert!(v.get("nodes").is_some());
        assert!(v.get("edges").is_some());
    }

    #[test]
    fn json_node_count() {
        let s = to_json_string(&tiny_graph());
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["nodes"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn json_edge_count() {
        let s = to_json_string(&tiny_graph());
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["edges"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn json_module_node_fields() {
        let s = to_json_string(&tiny_graph());
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        let nodes = v["nodes"].as_array().unwrap();
        let module_node = nodes.iter().find(|n| n["kind"] == "module").expect("no module node");
        assert_eq!(module_node["label"], "crate::foo");
        assert_eq!(module_node["item_count"], 2);
    }

    #[test]
    fn json_item_node_fields() {
        let s = to_json_string(&tiny_graph());
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        let nodes = v["nodes"].as_array().unwrap();
        let item_node = nodes.iter().find(|n| n["kind"] == "item").expect("no item node");
        assert_eq!(item_node["label"], "MyStruct");
        assert_eq!(item_node["item_kind"], "struct");
        assert_eq!(item_node["module"], "crate::foo");
    }

    #[test]
    fn json_edge_fields() {
        let s = to_json_string(&tiny_graph());
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        let edges = v["edges"].as_array().unwrap();
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0]["kind"], "use");
        assert_eq!(edges[0]["item_name"], "MyStruct");
    }

    #[test]
    fn json_write_matches_string() {
        let g = tiny_graph();
        let mut buf = Vec::new();
        to_json(&g, &mut buf).unwrap();
        let from_write = String::from_utf8(buf).unwrap();
        assert_eq!(from_write, to_json_string(&g));
    }
}
