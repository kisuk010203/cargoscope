# PLAN.md — dep-graph-gen

## Vision

A Rust-based refactoring tool that:
1. Parses a Rust repository and builds an intra-crate dependency graph
2. Computes code quality metrics (entropy and beyond) from the graph
3. (Future) Suggests and applies automatic refactorings to reduce those metrics

---

## Phase 1: Rust Source Parsing & Dependency Extraction

**Goal:** Walk a Rust crate's source tree and extract structural relationships.

### 1.1 Crate Discovery
- Use `cargo_metadata` to resolve the workspace/crate layout, edition, and module roots.
- Identify all source files belonging to the crate (follow `mod` declarations from `lib.rs`/`main.rs`).

### 1.2 AST Parsing
- Use `syn` (with `full` feature) to parse each `.rs` file into an AST.
- Extract the following items per file/module:
  - **Module declarations** (`mod foo;`, `mod foo { ... }`) — establishes the module tree.
  - **Use imports** (`use crate::x::Y`) — inter-module dependencies.
  - **Struct/Enum definitions** — fields referencing types from other modules.
  - **Trait definitions & impl blocks** (`impl Trait for Type`) — trait-type coupling.
  - **Function signatures** — parameter/return types referencing external types.
  - **Function bodies** (call expressions) — call-graph edges.

### 1.3 Name Resolution (Lightweight)
- Resolve `use` paths relative to the module tree (handle `self::`, `super::`, `crate::`).
- Map each symbol reference to its defining module. No full type inference — structural resolution is sufficient for dependency edges.

### Key Crates
| Crate | Purpose |
|---|---|
| `syn` (features: `full`, `visit`) | Parse Rust source into AST, walk with Visitor |
| `cargo_metadata` | Resolve crate layout, module roots |
| `petgraph` | Graph data structure and algorithms |
| `walkdir` | Recursive file discovery |

---

## Phase 2: Graph Construction

**Goal:** Build a typed, weighted dependency graph.

### 2.1 Node Types
- **Module** — a Rust module (file or inline `mod {}`)
- **Item** — a struct, enum, trait, function, const, type alias, or macro

### 2.2 Edge Types
- `Uses` — module A imports an item from module B
- `Defines` — module contains item (parent-child)
- `Implements` — type implements a trait
- `Calls` — function A calls function B
- `FieldRef` — struct/enum field references a type from another module
- `ParamRef` — function parameter or return type references an external type

### 2.3 Representation
- Use `petgraph::DiGraph` with custom `Node` and `Edge` enums.
- Support both **module-level** (coarse) and **item-level** (fine) views via graph projection/contraction.
- Serialize to DOT, JSON, or a custom binary format for caching.

---

## Phase 3: Code Quality Metrics

**Goal:** Compute a suite of metrics from the dependency graph that quantify architectural health. Each metric should produce per-module scores and a crate-wide aggregate.

### 3.1 Graph Entropy (Primary Metric)

**Structural Entropy (Shannon entropy of degree distribution):**
```
H_struct = -Σ p(k) log₂ p(k)
```
where `p(k)` = fraction of nodes with degree `k`.
- High entropy → many distinct dependency patterns → inconsistent architecture.
- Low entropy → uniform structure → more predictable codebase.

**Interface Entropy (per module):**
```
H_iface = -Σ (w_i / W) log₂ (w_i / W)
```
where `w_i` = weight of the i-th dependency edge, `W` = total weight.
- Measures how evenly a module spreads its dependencies. A module that depends heavily on one other module has low interface entropy (focused); one that depends lightly on many has high entropy (diffuse / potential god module).

**Change Entropy (from git history):**
```
H_change = -Σ p(f) log₂ p(f)
```
where `p(f)` = fraction of commits touching file `f` out of all file-touches.
- High change entropy → changes are scattered across many files → "shotgun surgery" smell.
- Computed per time window (e.g., last 6 months) to capture recent trends.

### 3.2 Coupling Metrics (Robert C. Martin's Package Metrics)

| Metric | Formula | Interpretation |
|---|---|---|
| **Afferent Coupling (Ca)** | # of modules that depend on this module | High Ca = many dependents, risky to change |
| **Efferent Coupling (Ce)** | # of modules this module depends on | High Ce = knows too much, hard to isolate |
| **Instability (I)** | Ce / (Ca + Ce) | 0 = maximally stable, 1 = maximally unstable |
| **Abstractness (A)** | # traits / # total items in module | 0 = fully concrete, 1 = fully abstract |
| **Distance from Main Sequence (D)** | \|A + I - 1\| | 0 = ideal balance; high = problematic |

**Zone of Pain** (A≈0, I≈0): Concrete and stable — everyone depends on it but it has no abstractions. Painful to change.
**Zone of Uselessness** (A≈1, I≈1): Abstract and unstable — no one depends on it. Dead abstractions.

### 3.3 Cyclic Dependencies

- Detect **strongly connected components** (SCCs) via Tarjan's algorithm (`petgraph::algo::tarjan_scc`).
- Each SCC of size > 1 is a dependency cycle.
- Metrics:
  - **Cycle count**: number of non-trivial SCCs.
  - **Largest cycle size**: worst-case entanglement.
  - **Cycle participation ratio**: fraction of modules involved in any cycle.

### 3.4 Depth & Width of Dependency Tree

- **Max depth**: longest path from a root (entry point) to a leaf.
- **Average depth**: mean shortest path from roots.
- Deep trees → long chains of transitive dependencies → fragile to changes at the bottom.

### 3.5 Fan-in / Fan-out

- **Fan-in**: in-degree of a module node (≈ Ca).
- **Fan-out**: out-degree of a module node (≈ Ce).
- Flag modules where `fan_out > 2σ` above mean as **god modules**.
- Flag modules where `fan_in > 2σ` above mean as **critical bottlenecks**.

### 3.6 Graph Modularity (Newman's Q)

```
Q = (1/2m) Σ [A_ij - (k_i * k_j)/(2m)] δ(c_i, c_j)
```
- Measures how well the dependency graph decomposes into clusters (Rust module hierarchy vs actual dependency clusters).
- Low Q → the module hierarchy doesn't reflect actual dependency structure → architecture has drifted from intent.

### 3.7 Cohesion (Adapted LCOM4)

- For each module, build a sub-graph of items within the module connected by internal references.
- **LCOM4** = number of connected components in this sub-graph.
- LCOM4 = 1 → cohesive module. LCOM4 > 1 → module should probably be split.

### 3.8 Tangling Index

```
T = cross_module_edges / total_edges
```
- High tangling → modules are not well-encapsulated.

### 3.9 Composite Score

Combine metrics into a single **Architecture Health Score (AHS)**:
```
AHS = w₁·norm(H_struct) + w₂·norm(avg_D) + w₃·norm(cycle_ratio)
    + w₄·norm(1-Q) + w₅·norm(avg_LCOM4) + w₆·norm(T)
    + w₇·norm(H_change)
```
Weights configurable; defaults TBD via empirical calibration against known good/bad repos.

---

## Phase 4: Reporting & Visualization

### 4.1 CLI Output
- Per-module table: Ca, Ce, I, A, D, fan-in, fan-out, LCOM4, cycle membership.
- Crate-wide summary: AHS, cycle count, modularity Q, structural entropy.
- Highlight modules in **Zone of Pain** / **Zone of Uselessness** / **god modules** / **cycles**.

### 4.2 Graph Export
- **DOT format** — render with Graphviz (`dot`, `neato`).
- **JSON** — for web-based visualization (d3.js, Cytoscape.js).
- Color-code nodes by metric severity (green → red gradient).

### 4.3 Diff Mode
- Compare metrics between two git revisions.
- Show which modules improved/degraded and by how much.
- Useful as a CI gate: "fail if AHS increased by > X%."

---

## Phase 5 (Future): Automatic Refactoring

### 5.1 Refactoring Suggestions
Based on metric violations, suggest:
- **Cycle breaking**: identify the minimum edge cut to eliminate an SCC; suggest moving items or introducing a trait boundary.
- **Module splitting**: for modules with LCOM4 > 1, propose splitting along connected components.
- **Dependency inversion**: for Zone-of-Pain modules, suggest extracting traits to decouple.
- **Module merging**: for tiny modules with tight mutual coupling, suggest merging.
- **Facade introduction**: for god modules (high fan-out), suggest grouping dependencies behind a facade.

### 5.2 Automatic Application
- Use `syn` to parse → transform → pretty-print modified ASTs.
- Use `rustfmt` to normalize output.
- Generate a git branch with the refactored code.
- Re-run metrics to verify improvement (hill-climbing: only accept changes that reduce AHS).

### 5.3 LLM-Assisted Refactoring (Stretch)
- For complex refactors (e.g., extracting a trait from concrete code), use an LLM to generate the refactored code.
- Validate with `cargo check` + metric re-evaluation.

---

## Implementation Order

```
Phase 1.1  Crate discovery (cargo_metadata)
Phase 1.2  AST parsing (syn visitor)
Phase 1.3  Lightweight name resolution
Phase 2    Graph construction (petgraph)
Phase 3.3  Cycle detection (quick win, high value)
Phase 3.2  Coupling metrics (Ca, Ce, I, A, D)
Phase 3.5  Fan-in/Fan-out + god module detection
Phase 3.1  Entropy metrics (structural, interface)
Phase 3.7  Cohesion (LCOM4)
Phase 3.6  Modularity (Newman's Q)
Phase 3.4  Depth/Width
Phase 3.8  Tangling index
Phase 3.1* Change entropy (git history integration)
Phase 3.9  Composite AHS
Phase 4.1  CLI reporting
Phase 4.2  Graph export (DOT, JSON)
Phase 4.3  Diff mode
Phase 5    Future refactoring engine
```

---

## Open Questions

- Should we support workspace-level (multi-crate) analysis from the start, or single-crate only?
- What granularity for the default view: module-level or item-level?
- Should change entropy weight recent commits more heavily (exponential decay)?
- How to handle macro-generated code (e.g., `derive` expansions) — ignore or approximate?
- Calibration: what AHS thresholds map to "healthy" / "warning" / "critical"?
