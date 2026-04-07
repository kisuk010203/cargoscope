---
name: cargo-check
description: Run full Rust quality pipeline - format check, clippy lint, build, and test. Use when code has been modified and needs validation.
allowed-tools: "Bash"
---

# Cargo Quality Check

Run the full Rust quality pipeline:

1. **Format check**
   ```bash
   cargo fmt --check
   ```

2. **Clippy lint (strict)**
   ```bash
   cargo clippy --all-targets -- -D warnings
   ```

3. **Build**
   ```bash
   cargo build
   ```

4. **Test**
   ```bash
   cargo test
   ```

If any step fails, diagnose and fix the issue before proceeding. Report a summary of all results at the end.
