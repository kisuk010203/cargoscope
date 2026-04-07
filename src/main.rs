use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();

    let mut manifest_path = PathBuf::from("Cargo.toml");
    let mut format = "text";
    let mut show_metrics = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--dot" => format = "dot",
            "--json" => format = "json",
            "--metrics" => show_metrics = true,
            other => manifest_path = PathBuf::from(other),
        }
        i += 1;
    }

    if show_metrics && format == "dot" {
        anyhow::bail!("--metrics cannot be combined with --dot (use --json --metrics instead)");
    }

    let resolved = dep_graph_gen::analyze_crate(&manifest_path)?;
    let graph = dep_graph_gen::graph::DepGraph::module_graph(&resolved);

    match format {
        "dot" => {
            print!("{}", dep_graph_gen::export::to_dot_string(&graph));
        }
        "json" => {
            if show_metrics {
                print!("{}", dep_graph_gen::export::to_json_with_metrics_string(&graph));
            } else {
                print!("{}", dep_graph_gen::export::to_json_string(&graph));
            }
        }
        _ if show_metrics => {
            let metrics = dep_graph_gen::metrics::compute_metrics(&graph);
            println!("Graph: {} nodes, {} edges", metrics.node_count, metrics.edge_count);
            println!("Connected components: {}", metrics.component_count);
            if let Some(d) = metrics.density {
                println!("Graph density:       {:.4}", d);
            }
            println!("Entropy (Kirchhoff): {:.4}", metrics.entropy);
            println!("Spanning tree count: {:.0}", metrics.spanning_tree_count);
            if let Some(norm) = metrics.normalized_entropy {
                println!("Normalized entropy:  {:.4}", norm);
            }
            if let Some(ref fi) = metrics.max_fan_in {
                println!("Max fan-in:          {} ({})", fi.degree, fi.label);
            }
            if let Some(ref fo) = metrics.max_fan_out {
                println!("Max fan-out:         {} ({})", fo.degree, fo.label);
            }
        }
        _ => {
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

            println!("\nGraph: {} nodes, {} edges", graph.node_count(), graph.edge_count());

            let metrics = dep_graph_gen::metrics::compute_metrics(&graph);
            println!("\nEntropy (Kirchhoff): {:.4}", metrics.entropy);
            println!("Spanning tree count: {:.0}", metrics.spanning_tree_count);
            if let Some(norm) = metrics.normalized_entropy {
                println!("Normalized entropy:  {:.4}", norm);
            }
            println!("Connected components: {}", metrics.component_count);
            if let Some(d) = metrics.density {
                println!("Graph density:       {:.4}", d);
            }
            if let Some(ref fi) = metrics.max_fan_in {
                println!("Max fan-in:          {} ({})", fi.degree, fi.label);
            }
            if let Some(ref fo) = metrics.max_fan_out {
                println!("Max fan-out:         {} ({})", fo.degree, fo.label);
            }
        }
    }

    Ok(())
}
