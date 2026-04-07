---
name: parse-rust
description: Work on the Rust source parsing and dependency extraction layer (Phase 1). Use when implementing or debugging syn-based AST visitors, module resolution, or use-path extraction.
user-invocable: false
paths: "src/parse/**/*.rs"
---

# Rust Parsing Layer Guidelines

When working on the parsing layer, follow these principles:

## AST Visitor Pattern
- Use `syn::visit::Visit` trait to walk the AST.
- Each extractor (use-paths, mod declarations, impl blocks, call expressions) should be a separate visitor implementing `Visit`.
- Visitors collect into a shared `ExtractionResult` struct via `&mut` reference.

## Module Resolution
- Start from `lib.rs` or `main.rs` as the crate root.
- Follow `mod foo;` declarations to resolve file paths (`foo.rs` or `foo/mod.rs`).
- Handle `#[path = "..."]` attributes for non-standard module paths.
- Build a `ModuleTree` that maps `ModulePath` (e.g., `crate::graph::builder`) to file paths.

## Use-Path Resolution
- Normalize all `use` paths to absolute crate paths.
- Expand glob imports (`use foo::*`) by resolving against the defining module's public items.
- Handle `use` aliases (`use foo::Bar as Baz`) — track both the canonical path and the local alias.

## Key Types
- `ModulePath` — newtype over `Vec<String>`, e.g., `["crate", "graph", "builder"]`
- `Dependency` — struct with `from: ModulePath`, `to: ModulePath`, `kind: DepKind`
- `DepKind` — enum: `Use`, `FieldRef`, `ParamRef`, `Calls`, `Implements`
