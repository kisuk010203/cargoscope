use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    let manifest_path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("Cargo.toml"));

    let resolved = dep_graph_gen::analyze_crate(&manifest_path)?;

    println!("Modules discovered: {}", resolved.modules.len());
    for (path, info) in &resolved.modules {
        println!(
            "  {} ({} items, {} submodules)",
            path,
            info.items.len(),
            info.submodules.len(),
        );
    }

    println!("\nDependencies: {}", resolved.dependencies.len());
    for dep in &resolved.dependencies {
        println!(
            "  {} -> {} [{}{}]",
            dep.from,
            dep.to,
            dep.kind,
            dep.item_name
                .as_ref()
                .map_or(String::new(), |n| format!(": {n}")),
        );
    }

    Ok(())
}
