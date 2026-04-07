---
name: test-fixture
description: Create or manage test fixture Rust projects used for integration testing dep-graph-gen. Use when adding test cases or debugging parser output against known code structures.
allowed-tools: "Bash Read Write Glob"
---

# Test Fixture Management

Create or modify test fixture Rust projects in `tests/fixtures/`.

## Structure
```
tests/fixtures/
  simple_crate/          # Minimal crate: 2 modules, no cycles
  cyclic_deps/           # Crate with intentional circular dependencies
  deep_hierarchy/        # Deeply nested module tree
  god_module/            # One module that imports everything
  well_structured/       # Clean architecture, low metrics baseline
```

## Guidelines
- Each fixture is a valid Rust crate with its own `Cargo.toml` (edition 2024).
- Fixtures should be **minimal** — only enough code to exercise the target scenario.
- Include a `README.md` in each fixture documenting the expected graph structure and metric values.
- Fixture crates do NOT need to compile — `syn` parses source text, not compiled code. But prefer compilable fixtures when possible for validation.

## When Adding a Fixture
1. Create the directory and `Cargo.toml`.
2. Write the minimal Rust source files.
3. Document expected dependency edges in the fixture's `README.md`.
4. Add an integration test in `tests/` that parses the fixture and asserts the expected graph.
