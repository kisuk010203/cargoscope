# dep-graph-gen

A Rust tool that statically analyzes Rust crates and workspaces to generate module-level dependency graphs. It parses your source code (no compilation needed), resolves `use` statements across modules and crates, and exports the result as **DOT** (Graphviz), **JSON**, or a **text summary**.

## Installation

```bash
cargo install --path .
```

Or build from source:

```bash
cargo build --release
```

## Usage

```bash
dep-graph-gen [OPTIONS] <path/to/Cargo.toml>
```

If no path is given, it defaults to `Cargo.toml` in the current directory.

### Output Formats

| Flag     | Format | Description                          |
|----------|--------|--------------------------------------|
| *(none)* | Text   | Human-readable summary of modules, dependencies, and graph stats |
| `--dot`  | DOT    | Graphviz DOT format for visual rendering |
| `--json` | JSON   | Structured `{ nodes, edges }` payload |

### Examples

**Text summary:**

```bash
dep-graph-gen path/to/Cargo.toml
```

**Generate and render a visual graph (requires [Graphviz](https://graphviz.org/)):**

```bash
# SVG (best for browsers and docs)
dep-graph-gen --dot path/to/Cargo.toml > deps.dot
dot -Tsvg deps.dot -o deps.svg

# PNG
dot -Tpng deps.dot -o deps.png

# Open directly (macOS)
open deps.svg
```

**JSON export (for custom tooling):**

```bash
dep-graph-gen --json path/to/Cargo.toml > deps.json
```

## Workspace Support

For Rust workspaces with multiple crates, point at the root `Cargo.toml`. All workspace members are discovered and analyzed together, with cross-crate dependencies resolved. Each crate appears as a separate cluster in the DOT output.

## Graph Structure

- **Nodes** are modules (box-shaped) and items like structs, enums, traits, and functions (ellipse-shaped).
- **Edges** represent dependencies: `use` imports, field references, trait implementations, and function calls.
- **Clusters** group modules by crate in the DOT output.
- Module fill color darkens with item count — darker modules contain more definitions.

## Alternative Graphviz Layouts

The default `dot` engine uses a hierarchical layout. Try other engines for different styles:

```bash
neato -Tsvg deps.dot -o deps.svg   # spring-model layout
fdp -Tsvg deps.dot -o deps.svg     # force-directed
sfdp -Tsvg deps.dot -o deps.svg    # scalable force-directed (large graphs)
circo -Tsvg deps.dot -o deps.svg   # circular layout
```

## Development

```bash
cargo test          # run all tests
cargo clippy        # lint
cargo fmt           # format
```
