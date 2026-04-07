---
name: analyze
description: Analyze a target Rust repository and generate its dependency graph with metrics. Use when the user wants to run dep-graph-gen against a codebase.
argument-hint: "[path-to-rust-repo]"
allowed-tools: "Bash Read Grep Glob"
---

# Analyze Repository

Analyze the Rust repository at `$ARGUMENTS` (defaults to current directory if empty).

## Steps

1. **Validate target** — confirm the path contains a valid `Cargo.toml`.
2. **Run dep-graph-gen**
   ```bash
   cargo run -- $ARGUMENTS
   ```
3. **Review output** — summarize the dependency graph structure and key metrics.
4. **Flag issues** — highlight modules in Zone of Pain, Zone of Uselessness, god modules, and cyclic dependencies.

## Output

Present results as:
- A per-module metrics table (Ca, Ce, I, A, D, fan-in, fan-out)
- Crate-wide summary (AHS, cycle count, modularity, entropy)
- Top 5 modules needing attention, ranked by severity
