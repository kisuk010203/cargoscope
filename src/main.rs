use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();

    let mut manifest_path = PathBuf::from("Cargo.toml");
    let mut format = "text";
    let mut show_metrics = false;
    let mut show_report = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--dot" => format = "dot",
            "--json" => format = "json",
            "--metrics" => show_metrics = true,
            "--report" => show_report = true,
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
            let module_metrics = dep_graph_gen::metrics::compute_module_metrics(&graph, &resolved);
            print!("{}", dep_graph_gen::export::to_dot_colored_string(&graph, &module_metrics));
        }
        "json" => {
            if show_metrics {
                print!("{}", dep_graph_gen::export::to_json_with_metrics_string(&graph));
            } else {
                print!("{}", dep_graph_gen::export::to_json_string(&graph));
            }
        }
        _ if show_report => {
            print_report(&graph, &resolved);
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

fn print_report(
    graph: &dep_graph_gen::graph::DepGraph,
    resolved: &dep_graph_gen::resolve::ResolvedCrate,
) {
    let graph_metrics = dep_graph_gen::metrics::compute_metrics(graph);
    let cycle_metrics = dep_graph_gen::metrics::compute_cycle_metrics(graph);
    let module_metrics = dep_graph_gen::metrics::compute_module_metrics(graph, resolved);

    let ahs = dep_graph_gen::metrics::compute_ahs(
        &graph_metrics,
        &cycle_metrics,
        &module_metrics,
        &dep_graph_gen::metrics::AhsWeights::default(),
    );

    // --- Per-module table ---
    let max_label = module_metrics.iter().map(|m| m.label.len()).max().unwrap_or(6).max(6);

    println!(
        "{:<width$}  {:>3}  {:>3}  {:>5}  {:>5}  {:>5}  {:>4}  {:>4}  {:>5}  {:>5}",
        "Module", "Ca", "Ce", "I", "A", "D", "F-in", "F-out", "Cycle", "LCOM4",
        width = max_label,
    );
    println!("{}", "-".repeat(max_label + 50));

    let mut flagged: Vec<(&str, &str)> = Vec::new();

    for m in &module_metrics {
        let i_str = m.instability.map_or("  -  ".to_owned(), |v| format!("{v:.2}"));
        let a_str = m.abstractness.map_or("  -  ".to_owned(), |v| format!("{v:.2}"));
        let d_str = m.distance.map_or("  -  ".to_owned(), |v| format!("{v:.2}"));
        let cycle_str = if m.in_cycle { "  Y" } else { "  -" };
        let lcom4_str = if m.lcom4 > 0 {
            format!("{:>5}", m.lcom4)
        } else {
            "    -".to_owned()
        };

        println!(
            "{:<width$}  {:>3}  {:>3}  {:>5}  {:>5}  {:>5}  {:>4}  {:>4}  {:>5}  {}",
            m.label, m.ca, m.ce, i_str, a_str, d_str, m.fan_in, m.fan_out, cycle_str, lcom4_str,
            width = max_label,
        );

        // Flag zones.
        if let (Some(a), Some(i)) = (m.abstractness, m.instability) {
            if a <= 0.2 && i <= 0.2 {
                flagged.push((&m.label, "Zone of Pain (concrete + stable)"));
            } else if a >= 0.8 && i >= 0.8 {
                flagged.push((&m.label, "Zone of Uselessness (abstract + unstable)"));
            }
        }
        if m.is_god_module {
            flagged.push((&m.label, "God module (fan-out > mean+2\u{03c3})"));
        }
        if m.is_bottleneck {
            flagged.push((&m.label, "Bottleneck (fan-in > mean+2\u{03c3})"));
        }
    }

    // --- Flags ---
    if !flagged.is_empty() {
        println!("\nFlags:");
        for (label, reason) in &flagged {
            println!("  ! {label}: {reason}");
        }
    }

    // --- Crate-wide summary ---
    println!("\n--- Crate Summary ---");
    println!("Modules:             {}", graph_metrics.node_count);
    println!("Dependencies:        {}", graph_metrics.edge_count);
    println!("Connected components:{}", graph_metrics.component_count);
    if let Some(d) = graph_metrics.density {
        println!("Graph density:       {:.4}", d);
    }
    println!("Entropy (Kirchhoff): {:.4}", graph_metrics.entropy);
    if let Some(norm) = graph_metrics.normalized_entropy {
        println!("Normalized entropy:  {:.4}", norm);
    }

    let avg_instability: f64 = {
        let vals: Vec<f64> = module_metrics.iter().filter_map(|m| m.instability).collect();
        if vals.is_empty() { 0.0 } else { vals.iter().sum::<f64>() / vals.len() as f64 }
    };
    println!("Avg instability:     {:.4}", avg_instability);
    println!("Max depth:           {}", graph_metrics.max_depth);
    println!("Max width:           {}", graph_metrics.max_width);
    if let Some(t) = graph_metrics.tangling {
        println!("Tangling index:      {:.4}", t);
    }

    println!("Cycles:              {}", cycle_metrics.cycle_count);
    if cycle_metrics.cycle_count > 0 {
        println!("Largest cycle:       {} nodes", cycle_metrics.largest_cycle_size);
        println!("Cycle participation: {:.1}%", cycle_metrics.participation_ratio * 100.0);
    }

    println!("Health score (AHS):  {:.4} (0=healthy, 1=unhealthy)", ahs);

    // --- Refactoring suggestions ---
    let suggestions = dep_graph_gen::metrics::generate_suggestions(
        &graph_metrics, &cycle_metrics, &module_metrics, ahs,
    );
    if !suggestions.is_empty() {
        println!("\n--- Refactoring Suggestions ({}) ---", suggestions.len());
        for s in &suggestions {
            let module_str = s.module.as_deref().unwrap_or("(crate-wide)");
            println!("  [{:>4}] {:<12} {} — {}", s.severity, s.category, module_str, s.description);
        }
    }
}
