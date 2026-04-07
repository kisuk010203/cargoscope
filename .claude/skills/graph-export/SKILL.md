---
name: graph-export
description: Export dependency graph to DOT, JSON, or visual formats. Use when working on graph serialization or visualization output.
argument-hint: "[format: dot|json]"
allowed-tools: "Bash Read"
paths: "src/export/**/*.rs"
---

# Graph Export

Export the dependency graph in the requested format (`$ARGUMENTS`, defaults to `dot`).

## Supported Formats

### DOT (Graphviz)
- Nodes labeled with module/item names.
- Edges labeled with dependency kind.
- Color-code nodes by metric severity: green (healthy) -> yellow (warning) -> red (critical).
- Cluster subgraphs by module hierarchy.
- Render: `dot -Tsvg output.dot -o output.svg`

### JSON
- Nodes: `{ "id": "...", "kind": "module|item", "metrics": { ... } }`
- Edges: `{ "source": "...", "target": "...", "kind": "Uses|Calls|..." }`
- Compatible with d3.js force-directed layout and Cytoscape.js.

## Implementation Notes
- Use `petgraph::dot::Dot` as a starting point for DOT output, then customize with attributes.
- JSON serialization via `serde_json` with `#[derive(Serialize)]` on graph wrapper types.
