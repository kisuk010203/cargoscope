# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project

dep-graph-gen — a Rust project (edition 2024) for generating dependency graphs.

## Build & Test Commands

- Build: `cargo build`
- Run: `cargo run`
- Test all: `cargo test`
- Test single: `cargo test <test_name>`
- Check (fast compile check): `cargo check`
- Format: `cargo fmt`
- Lint: `cargo clippy`

## Commit Messages

Follow [Conventional Commits](https://www.conventionalcommits.org/):

```
<type>(<scope>): <short summary>
```

- **Types**: `feat`, `fix`, `refactor`, `docs`, `test`, `chore`, `perf`, `style`
- **Scope**: optional, names the module/area (e.g., `parser`, `metrics`, `graph`, `export`)
- **Subject**: imperative mood, lowercase, no period, under 72 chars
- **Body**: optional, blank line after subject, explain *why* not *what*
- **Breaking changes**: add `!` after type — `feat(graph)!: change DepGraph to generic node type`

## LSP

- Use Rust Analyzer via the LSP tool for code intelligence (go-to-definition, diagnostics, hover, references).
- Run `mcp__plugin_oh-my-claudecode_t__lsp_diagnostics` on changed `.rs` files after edits to catch errors early.

## Modern Rust Design Guidelines

### Ownership & Zero-Cost Abstractions

- **Prefer borrowing (`&T`, `&mut T`) over cloning.** Only `clone()` when ownership transfer is genuinely needed. Unnecessary clones of heap-allocated types (`String`, `Vec`, `HashMap`) are performance bugs.
- **Use `Cow<'_, T>`** (`std::borrow::Cow`) when a function may or may not need to own data. This avoids allocations on the common path.
- **Use `Arc<T>` / `Rc<T>` for shared ownership** instead of cloning large structures. Prefer `Arc` in async/threaded contexts, `Rc` in single-threaded ones.
- **Derive `Copy` + `Clone` on small, stack-only types** (enums, thin wrappers around primitives). For heap-allocated types, derive only `Clone` and use it sparingly.
- **Prefer `&str` over `String` in function parameters**, and `&[T]` over `Vec<T>`, unless the function needs to take ownership.
- **Use `Into<String>` / `AsRef<str>` bounds** on public APIs to accept both owned and borrowed strings ergonomically.

### Traits & Type Design

- **Define traits for core abstractions.** The overall pipeline (parsing, graph building, output rendering) should be expressed as traits so components are swappable and testable.
- **Use trait objects (`dyn Trait`) sparingly**; prefer generics (`impl Trait` / `<T: Trait>`) for static dispatch and inlining. Use `dyn Trait` only when dynamic dispatch is truly needed (e.g., heterogeneous collections).
- **Leverage `From`/`Into` conversions** between related types instead of ad-hoc conversion methods.
- **Implement `Display` and `Error`** for custom error types. Use `thiserror` for library errors, `anyhow` for application-level error propagation.
- **Use newtypes** to enforce type safety (e.g., `struct NodeId(usize)` instead of bare `usize`).

### Macros & Code Deduplication

- **Use macros to eliminate repeated boilerplate.** If 3+ blocks share the same structure with minor variations, extract a `macro_rules!` macro.
- **Prefer declarative macros (`macro_rules!`)** for pattern-based repetition. Reserve proc macros for derive implementations or complex AST transformations.
- **Use derive macros** (`#[derive(...)]`) liberally for standard traits: `Debug`, `Clone`, `PartialEq`, `Eq`, `Hash`, `Default`.
- **Keep macros hygienic and well-documented.** Each macro should have a doc comment with a usage example.

### Error Handling

- **Use `Result<T, E>` everywhere; never `unwrap()` or `expect()` in library code.** In `main()` or tests, `unwrap()` is acceptable with a comment explaining why it's safe.
- **Use the `?` operator** for early returns instead of nested `match` or `if let`.
- **Define a crate-level error enum** that unifies all error variants. Derive `thiserror::Error` on it.

### Patterns & Idioms

- **Prefer monadic combinators over exhaustive pattern matching.** Use `and_then`, `map`, `unwrap_or_else`, `ok_or`, `filter`, `flatten`, etc. on `Option`/`Result` when it makes the code more readable. Reserve explicit `match` for cases where each arm has distinct, non-trivial logic.
- **Use iterators and combinators** (`map`, `filter`, `collect`, `fold`) over manual loops where intent is clearer.
- **Use `impl` blocks to colocate methods** with their types. Group methods logically: constructors first, then queries, then mutations.
- **Prefer `enum` over boolean flags** for states with distinct behavior.
- **Use builder pattern** for types with many optional configuration fields.
- **Use `#[must_use]`** on functions whose return values should not be silently discarded.

### Project Structure

- Keep modules focused and small. One concept per module.
- Re-export public API items from `lib.rs` for a clean external interface.
- Place integration tests in `tests/`, unit tests in `#[cfg(test)]` submodules alongside the code they test.
