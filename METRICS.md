# Metrics Reference

dep-graph-gen computes structural metrics at three levels: **graph-wide**, **per-module**, and a **composite health score**. All metrics are available via `--report` and `--json --metrics`.

---

## Graph-Level Metrics (`GraphMetrics`)

### Density

```
density = edges / (n × (n - 1))
```

Ratio of actual edges to the maximum possible in a directed graph. 0.0 = sparse (few connections), 1.0 = every module depends on every other.

### Connected Components

BFS on the undirected interpretation of the graph. Counts how many isolated subgraphs exist. Ideally 1 (everything reachable). Multiple components suggest orphaned or disconnected modules.

### Max Depth / Max Width

Computed via BFS from root nodes (in-degree 0):

- **Depth**: longest directed path from any root to any reachable node. `a → b → c` = depth 2. Deep graphs have many layers of indirection.
- **Width**: maximum number of modules at any single BFS depth level. Wide + shallow = flat architecture; deep + narrow = layered architecture.

### Fan-In / Fan-Out (max)

Per-node in-degree and out-degree; the report shows the maximum across all nodes.

- **Fan-in**: how many modules depend on this one. High fan-in = critical shared dependency.
- **Fan-out**: how many modules this one depends on. High fan-out = module knows too much.

### Tangling Index

```
tangling = cross_module_edges / total_edges
```

Iterates all edges and checks whether source and target belong to different modules (via `ModulePath` comparison). 0.0 = all dependencies are internal; 1.0 = everything crosses module boundaries.

> **Note:** On a module-level graph (the default for `--report`), tangling is always 1.0 by definition since every edge connects two distinct modules. The metric is more discriminating on full item-level graphs.

### Kirchhoff Entropy

```
H(G) = ln(t(G))
```

where `t(G)` is the number of undirected spanning trees, computed via the Matrix Tree Theorem (Kirchhoff's theorem):

1. Build the undirected Laplacian `L = D - A`.
2. Delete one row and column to get the cofactor matrix `L'`.
3. `t(G) = |det(L')|` via LU decomposition with partial pivoting.
4. `H = ln(t(G))`.

For disconnected graphs, entropy is computed per connected component and summed: `H(G) = Σ ln(t(Cᵢ))`.

- Entropy = 0 → the graph is a tree (minimal connectivity, no redundant edges).
- High entropy → densely interconnected, many alternative dependency paths.

**Normalized entropy** = `H / ln(n)`. Useful for comparing graphs of different sizes, though it does not bound to [0, 1] for graphs denser than a tree.

### Cycle Metrics (`CycleMetrics`)

Computed via **Tarjan's SCC** (strongly connected components) algorithm:

- **cycle_count**: number of non-trivial SCCs (2+ nodes).
- **largest_cycle_size**: node count of the biggest cycle.
- **participation_ratio**: fraction of all nodes that participate in any cycle. `0.2` = 20% of modules are in cycles.

---

## Per-Module Metrics (`ModuleMetrics`)

These follow **Robert C. Martin's package principles** for evaluating coupling, stability, and cohesion.

### Afferent Coupling (Ca)

How many *unique* modules depend on this one. Computed by collecting incoming edges and deduplicating by source module. High Ca = many clients rely on this module.

### Efferent Coupling (Ce)

How many *unique* modules this one depends on. Computed by collecting outgoing edges and deduplicating by target module. High Ce = this module has many dependencies.

### Instability (I)

```
I = Ce / (Ca + Ce)
```

- `I = 0.0` — maximally stable: everyone depends on you, you depend on nobody.
- `I = 1.0` — maximally unstable: you depend on others, nobody depends on you.
- `None` if `Ca + Ce = 0` (isolated module).

### Abstractness (A)

```
A = trait_count / total_item_count
```

- `A = 0.0` — all concrete types (structs, functions, consts).
- `A = 1.0` — all traits/interfaces.

Computed from the resolved crate's module items, filtering by `ItemKind::Trait`.

### Distance from Main Sequence (D)

```
D = |A + I - 1|
```

The "main sequence" is the ideal line where `A + I = 1`. Modules on this line have an optimal balance of abstractness and stability.

- `D = 0.0` — perfect balance.
- `D = 1.0` — maximally imbalanced.

Two named zones of concern:

| Zone | Condition | Meaning |
|------|-----------|---------|
| **Zone of Pain** | A ≤ 0.2, I ≤ 0.2 | Concrete AND stable — painful to change because everything depends on concrete types with no abstraction layer. |
| **Zone of Uselessness** | A ≥ 0.8, I ≥ 0.8 | Abstract AND unstable — abstractions that nobody depends on; candidates for removal. |

### LCOM4 (Lack of Cohesion of Methods, variant 4)

Measures internal cohesion of a module by building an item-level graph:

1. Each item (struct, function, trait, etc.) in the module is a node.
2. Items are connected if they reference each other (via `item_connections` extracted during parsing — impl blocks, trait impls, function calls).
3. **Union-find** counts the number of connected components.

- `LCOM4 = 1` — cohesive: all items work together.
- `LCOM4 = 5` — 5 unrelated groups in one module → strong candidate for splitting.
- `LCOM4 = 0` — empty module (no items).

### God Module / Bottleneck Detection

Statistical outlier detection using the **mean + 2σ** threshold (population standard deviation):

- **God module**: `fan_out > mean(fan_out) + 2σ(fan_out)` — this module depends on too many others, indicating over-broad responsibility.
- **Bottleneck**: `fan_in > mean(fan_in) + 2σ(fan_in)` — too many modules depend on this one, creating a change bottleneck.

Both flags require the fan value to be > 0 to avoid false positives when σ = 0.

---

## Architecture Health Score (AHS)

A composite score combining five normalised sub-metrics into a single value in `[0, 1]`:

```
AHS = Σ(weight × value) / Σ(weights)
```

where `0 = healthy` and `1 = unhealthy`.

| Component | Weight | Source | Range |
|-----------|--------|--------|-------|
| Avg distance from main sequence | 0.25 | Mean of all module D values | [0, 1] |
| Cycle participation ratio | 0.25 | `participation_ratio` from cycle metrics | [0, 1] |
| Tangling index | 0.20 | `tangling` from graph metrics | [0, 1] |
| Avg LCOM4 (normalised) | 0.15 | `(lcom4 - 1) / max(lcom4 - 1)` averaged | [0, 1] |
| Normalised entropy | 0.15 | Clamped to [0, 1] | [0, 1] |

Weights are configurable via `AhsWeights`. The heaviest contributors are **distance** and **cycles** (0.25 each) since those are the most directly actionable architectural problems.

### Interpreting AHS

| AHS Range | Interpretation |
|-----------|---------------|
| 0.0 – 0.3 | Healthy — well-structured, low coupling, no cycles. |
| 0.3 – 0.5 | Moderate — some areas need attention. |
| 0.5 – 0.7 | Concerning — multiple structural issues compound. |
| 0.7 – 1.0 | Unhealthy — significant refactoring recommended. |

---

## Refactoring Suggestions

The `generate_suggestions` function analyses all metrics and produces prioritised, actionable recommendations. Suggestions are sorted by severity (HIGH → MED → LOW), then alphabetically by module.

### Crate-Wide Rules

| Rule | Trigger | Severity |
|------|---------|----------|
| Unhealthy AHS | AHS > 0.7 | HIGH |
| Moderate AHS | AHS > 0.5 | MED |
| High tangling | tangling > 0.9 | MED |
| Dependency cycles | cycle_count > 0 | HIGH |
| Wide module tree | max_width > max_depth × 3 | LOW |

### Per-Module Rules

| Rule | Trigger | Severity |
|------|---------|----------|
| Severe low cohesion | LCOM4 > 6 | HIGH |
| Low cohesion | LCOM4 > 3 | MED |
| Zone of Pain | A ≤ 0.2 and I ≤ 0.2 | MED |
| Zone of Uselessness | A ≥ 0.8 and I ≥ 0.8 | LOW |
| God module | fan-out > mean + 2σ | HIGH |
| Bottleneck | fan-in > mean + 2σ | HIGH |
| High distance | D > 0.7 | LOW |
| Cycle participant | in_cycle = true | MED |
