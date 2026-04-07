//! Refactoring suggestion engine: analyses metrics to produce actionable recommendations.

use serde::Serialize;

use super::cycle::CycleMetrics;
use super::graph::GraphMetrics;
use super::module::ModuleMetrics;

/// Severity level for a refactoring suggestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Severity {
    High,
    Medium,
    Low,
}

impl std::fmt::Display for Severity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::High => write!(f, "HIGH"),
            Self::Medium => write!(f, "MED"),
            Self::Low => write!(f, "LOW"),
        }
    }
}

/// A single actionable refactoring suggestion derived from metrics analysis.
#[derive(Debug, Clone, Serialize)]
pub struct Suggestion {
    pub severity: Severity,
    pub module: Option<String>,
    pub category: String,
    pub description: String,
}

/// Analyze all computed metrics and generate prioritized refactoring suggestions.
#[must_use]
pub fn generate_suggestions(
    graph_metrics: &GraphMetrics,
    cycle_metrics: &CycleMetrics,
    module_metrics: &[ModuleMetrics],
    ahs: f64,
) -> Vec<Suggestion> {
    let mut suggestions = Vec::new();

    // --- Crate-wide suggestions ---

    if ahs > 0.7 {
        suggestions.push(Suggestion {
            severity: Severity::High,
            module: None,
            category: "health".to_owned(),
            description: format!(
                "Architecture health score is {ahs:.2} (unhealthy). \
                 Consider a focused refactoring sprint targeting the highest-severity items below."
            ),
        });
    } else if ahs > 0.5 {
        suggestions.push(Suggestion {
            severity: Severity::Medium,
            module: None,
            category: "health".to_owned(),
            description: format!(
                "Architecture health score is {ahs:.2} (moderate). \
                 Address high-severity items to improve maintainability."
            ),
        });
    }

    if let Some(t) = graph_metrics.tangling
        && t > 0.9
    {
        suggestions.push(Suggestion {
            severity: Severity::Medium,
            module: None,
            category: "encapsulation".to_owned(),
            description: format!(
                "Tangling index is {t:.2} — nearly all dependencies cross module boundaries. \
                 Consider introducing facade modules or re-exporting public APIs to reduce coupling."
            ),
        });
    }

    if cycle_metrics.cycle_count > 0 {
        suggestions.push(Suggestion {
            severity: Severity::High,
            module: None,
            category: "cycle".to_owned(),
            description: format!(
                "{} dependency cycle(s) detected ({:.0}% of modules participate). \
                 Break cycles by extracting shared types into a new leaf module or inverting dependencies with traits.",
                cycle_metrics.cycle_count,
                cycle_metrics.participation_ratio * 100.0,
            ),
        });
    }

    if graph_metrics.max_depth > 0 && graph_metrics.max_width > graph_metrics.max_depth * 3 {
        suggestions.push(Suggestion {
            severity: Severity::Low,
            module: None,
            category: "structure".to_owned(),
            description: format!(
                "Module tree is very wide (width={}) relative to depth (depth={}). \
                 Consider grouping related modules under intermediate parent modules for better organisation.",
                graph_metrics.max_width, graph_metrics.max_depth,
            ),
        });
    }

    // --- Per-module suggestions ---

    for m in module_metrics {
        if m.lcom4 > 3 {
            suggestions.push(Suggestion {
                severity: if m.lcom4 > 6 { Severity::High } else { Severity::Medium },
                module: Some(m.label.clone()),
                category: "cohesion".to_owned(),
                description: format!(
                    "LCOM4={} — this module contains {} disconnected groups of items. \
                     Split into separate modules, each owning one cohesive group.",
                    m.lcom4, m.lcom4,
                ),
            });
        }

        if let (Some(a), Some(i)) = (m.abstractness, m.instability) {
            if a <= 0.2 && i <= 0.2 {
                suggestions.push(Suggestion {
                    severity: Severity::Medium,
                    module: Some(m.label.clone()),
                    category: "coupling".to_owned(),
                    description: format!(
                        "Zone of Pain (A={a:.2}, I={i:.2}): concrete and stable. \
                         Extract traits/interfaces so dependents can rely on abstractions instead of concrete types."
                    ),
                });
            }

            if a >= 0.8 && i >= 0.8 {
                suggestions.push(Suggestion {
                    severity: Severity::Low,
                    module: Some(m.label.clone()),
                    category: "coupling".to_owned(),
                    description: format!(
                        "Zone of Uselessness (A={a:.2}, I={i:.2}): highly abstract but unstable. \
                         These abstractions may be unused — consider removing or consolidating them."
                    ),
                });
            }
        }

        if m.is_god_module {
            suggestions.push(Suggestion {
                severity: Severity::High,
                module: Some(m.label.clone()),
                category: "responsibility".to_owned(),
                description: format!(
                    "God module (fan-out={}): depends on too many other modules. \
                     Break into smaller modules with focused responsibilities.",
                    m.fan_out,
                ),
            });
        }

        if m.is_bottleneck {
            suggestions.push(Suggestion {
                severity: Severity::High,
                module: Some(m.label.clone()),
                category: "coupling".to_owned(),
                description: format!(
                    "Bottleneck (fan-in={}): too many modules depend on this one. \
                     Reduce the public API surface or split into focused sub-modules.",
                    m.fan_in,
                ),
            });
        }

        if let Some(d) = m.distance
            && d > 0.7
        {
            suggestions.push(Suggestion {
                severity: Severity::Low,
                module: Some(m.label.clone()),
                category: "balance".to_owned(),
                description: format!(
                    "Distance from main sequence is {d:.2}. \
                     This module's abstractness/instability balance is off — \
                     review whether it needs more abstractions or fewer dependencies."
                ),
            });
        }

        if m.in_cycle {
            suggestions.push(Suggestion {
                severity: Severity::Medium,
                module: Some(m.label.clone()),
                category: "cycle".to_owned(),
                description: "Participates in a dependency cycle. \
                     Extract the shared dependency into a new module to break the cycle."
                    .to_owned(),
            });
        }
    }

    suggestions.sort_by(|a, b| {
        a.severity.cmp(&b.severity).then_with(|| {
            let a_mod = a.module.as_deref().unwrap_or("");
            let b_mod = b.module.as_deref().unwrap_or("");
            a_mod.cmp(b_mod)
        })
    });

    suggestions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_default_gm() -> GraphMetrics {
        GraphMetrics {
            spanning_tree_count: 1.0, entropy: 0.0, node_count: 3, edge_count: 2,
            normalized_entropy: Some(0.1), component_count: 1, density: Some(0.33),
            max_fan_in: None, max_fan_out: None, max_depth: 2, max_width: 1,
            tangling: Some(0.3),
        }
    }

    fn make_default_cm() -> CycleMetrics {
        CycleMetrics { cycle_count: 0, largest_cycle_size: 0, participation_ratio: 0.0 }
    }

    fn make_module_mm(label: &str, lcom4: usize, fan_in: usize, fan_out: usize,
                      abstractness: Option<f64>, instability: Option<f64>,
                      in_cycle: bool, is_god: bool, is_bottleneck: bool) -> ModuleMetrics {
        let distance = match (abstractness, instability) {
            (Some(a), Some(i)) => Some((a + i - 1.0).abs()),
            _ => None,
        };
        ModuleMetrics {
            label: label.to_owned(), ca: fan_in, ce: fan_out,
            instability, abstractness, distance, fan_in, fan_out,
            in_cycle, lcom4, is_god_module: is_god, is_bottleneck,
        }
    }

    #[test]
    fn suggestion_lcom4_split() {
        let suggestions = generate_suggestions(&make_default_gm(), &make_default_cm(),
            &[make_module_mm("crate::big", 5, 1, 1, Some(0.5), Some(0.5), false, false, false)], 0.2);
        assert!(suggestions.iter().any(|s| s.category == "cohesion" && s.module.as_deref() == Some("crate::big")));
    }

    #[test]
    fn suggestion_zone_of_pain() {
        let suggestions = generate_suggestions(&make_default_gm(), &make_default_cm(),
            &[make_module_mm("crate::types", 0, 5, 0, Some(0.0), Some(0.0), false, false, false)], 0.2);
        assert!(suggestions.iter().any(|s| s.category == "coupling" && s.description.contains("Zone of Pain")));
    }

    #[test]
    fn suggestion_cycle_participants() {
        let cm = CycleMetrics { cycle_count: 1, largest_cycle_size: 3, participation_ratio: 0.5 };
        let mm = vec![
            make_module_mm("crate::a", 1, 1, 1, Some(0.5), Some(0.5), true, false, false),
            make_module_mm("crate::b", 1, 1, 1, Some(0.5), Some(0.5), true, false, false),
        ];
        let suggestions = generate_suggestions(&make_default_gm(), &cm, &mm, 0.3);
        assert!(suggestions.iter().any(|s| s.category == "cycle" && s.module.is_none()));
        assert!(suggestions.iter().any(|s| s.category == "cycle" && s.module.as_deref() == Some("crate::a")));
    }

    #[test]
    fn suggestion_healthy_no_suggestions() {
        let mm = vec![
            make_module_mm("crate::a", 1, 1, 1, Some(0.5), Some(0.5), false, false, false),
            make_module_mm("crate::b", 1, 1, 1, Some(0.5), Some(0.5), false, false, false),
        ];
        let suggestions = generate_suggestions(&make_default_gm(), &make_default_cm(), &mm, 0.2);
        assert!(suggestions.is_empty());
    }

    #[test]
    fn suggestion_sorted_by_severity() {
        let gm = GraphMetrics { tangling: Some(0.95), ..make_default_gm() };
        let cm = CycleMetrics { cycle_count: 1, largest_cycle_size: 2, participation_ratio: 0.5 };
        let mm = vec![
            make_module_mm("crate::a", 1, 1, 1, Some(0.5), Some(0.5), true, false, false),
            make_module_mm("crate::z", 7, 1, 1, Some(0.5), Some(0.5), false, false, false),
        ];
        let suggestions = generate_suggestions(&gm, &cm, &mm, 0.8);
        assert_eq!(suggestions[0].severity, Severity::High);
        let severities: Vec<Severity> = suggestions.iter().map(|s| s.severity).collect();
        for w in severities.windows(2) {
            assert!(w[0] <= w[1]);
        }
    }

    #[test]
    fn suggestion_god_module() {
        let suggestions = generate_suggestions(&make_default_gm(), &make_default_cm(),
            &[make_module_mm("crate::hub", 1, 0, 8, Some(0.0), Some(1.0), false, true, false)], 0.3);
        assert!(suggestions.iter().any(|s| s.category == "responsibility" && s.description.contains("God module")));
    }

    #[test]
    fn suggestion_bottleneck() {
        let suggestions = generate_suggestions(&make_default_gm(), &make_default_cm(),
            &[make_module_mm("crate::core", 1, 10, 0, Some(0.0), Some(0.0), false, false, true)], 0.3);
        assert!(suggestions.iter().any(|s| s.category == "coupling" && s.description.contains("Bottleneck")));
    }
}
