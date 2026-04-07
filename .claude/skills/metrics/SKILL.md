---
name: metrics
description: Work on code quality metric computation (Phase 3). Use when implementing entropy, coupling, cohesion, cycle detection, or composite scoring.
user-invocable: false
paths: "src/metrics/**/*.rs"
---

# Metrics Implementation Guidelines

When implementing or modifying metrics, follow these principles:

## Trait Design
Every metric must implement the `Metric` trait:
```rust
pub trait Metric {
    type Output;
    fn name(&self) -> &str;
    fn compute(&self, graph: &DepGraph) -> Self::Output;
    fn severity(&self, output: &Self::Output) -> Severity; // Ok, Warning, Critical
}
```

## Per-Module vs Crate-Wide
- Each metric should produce **per-module scores** via `compute_module(&self, graph: &DepGraph, module: NodeIndex) -> f64`.
- Crate-wide aggregates derive from per-module scores (mean, max, distribution).

## Normalization
- All metrics fed into the composite AHS must be normalized to `[0.0, 1.0]` via min-max or z-score.
- Higher normalized value = worse health.

## Metric Catalog

| Metric | Module | Key Algorithm |
|--------|--------|---------------|
| Structural Entropy | `entropy.rs` | Shannon entropy of degree distribution |
| Interface Entropy | `entropy.rs` | Shannon entropy of edge weight distribution per node |
| Change Entropy | `git_entropy.rs` | Shannon entropy over git file-touch frequencies |
| Ca, Ce, I, A, D | `coupling.rs` | Martin's package metrics |
| Cycle Detection | `cycles.rs` | Tarjan's SCC (`petgraph::algo::tarjan_scc`) |
| Fan-in/Fan-out | `fan.rs` | In-degree / out-degree with statistical outlier detection |
| Modularity (Q) | `modularity.rs` | Newman's modularity against module hierarchy |
| Cohesion (LCOM4) | `cohesion.rs` | Connected components within per-module subgraph |
| Tangling Index | `tangling.rs` | Cross-module edge ratio |
| Composite AHS | `composite.rs` | Weighted sum of normalized metrics |

## Testing
- Each metric needs unit tests with hand-crafted small graphs where the expected value is analytically known.
- Use `petgraph` to build test graphs inline; do not depend on parsing real Rust source in metric tests.
