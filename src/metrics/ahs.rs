//! Composite Architecture Health Score (AHS).

use serde::Serialize;

use super::cycle::CycleMetrics;
use super::graph::GraphMetrics;
use super::module::ModuleMetrics;

/// Weights for the composite Architecture Health Score.
#[derive(Debug, Clone, Serialize)]
pub struct AhsWeights {
    pub avg_distance: f64,
    pub cycle_ratio: f64,
    pub tangling: f64,
    pub avg_lcom4: f64,
    pub normalized_entropy: f64,
}

impl Default for AhsWeights {
    fn default() -> Self {
        Self {
            avg_distance: 0.25,
            cycle_ratio: 0.25,
            tangling: 0.20,
            avg_lcom4: 0.15,
            normalized_entropy: 0.15,
        }
    }
}

/// Composite Architecture Health Score in `[0, 1]` where 0 = healthy, 1 = unhealthy.
#[must_use]
pub fn compute_ahs(
    graph_metrics: &GraphMetrics,
    cycle_metrics: &CycleMetrics,
    module_metrics: &[ModuleMetrics],
    weights: &AhsWeights,
) -> f64 {
    let total_weight = weights.avg_distance
        + weights.cycle_ratio
        + weights.tangling
        + weights.avg_lcom4
        + weights.normalized_entropy;

    if total_weight <= 0.0 || module_metrics.is_empty() {
        return 0.0;
    }

    let avg_d = {
        let vals: Vec<f64> = module_metrics.iter().filter_map(|m| m.distance).collect();
        if vals.is_empty() { 0.0 } else { vals.iter().sum::<f64>() / vals.len() as f64 }
    };

    let cycle_r = cycle_metrics.participation_ratio;
    let tang = graph_metrics.tangling.unwrap_or(0.0);

    let avg_lcom4_norm = {
        let raw: Vec<f64> = module_metrics
            .iter()
            .filter(|m| m.lcom4 > 0)
            .map(|m| (m.lcom4 as f64 - 1.0).max(0.0))
            .collect();
        let max_val = raw.iter().copied().fold(0.0_f64, f64::max);
        if max_val > 0.0 {
            let sum: f64 = raw.iter().map(|v| v / max_val).sum();
            sum / raw.len() as f64
        } else {
            0.0
        }
    };

    let norm_ent = graph_metrics.normalized_entropy.unwrap_or(0.0).clamp(0.0, 1.0);

    let weighted_sum = weights.avg_distance * avg_d
        + weights.cycle_ratio * cycle_r
        + weights.tangling * tang
        + weights.avg_lcom4 * avg_lcom4_norm
        + weights.normalized_entropy * norm_ent;

    (weighted_sum / total_weight).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn healthy_metrics() -> (GraphMetrics, CycleMetrics, Vec<ModuleMetrics>) {
        let gm = GraphMetrics {
            spanning_tree_count: 1.0, entropy: 0.0, node_count: 3, edge_count: 2,
            normalized_entropy: Some(0.1), component_count: 1, density: Some(0.33),
            max_fan_in: None, max_fan_out: None, max_depth: 2, max_width: 1,
            tangling: Some(0.1),
        };
        let cm = CycleMetrics { cycle_count: 0, largest_cycle_size: 0, participation_ratio: 0.0 };
        let mm = vec![
            ModuleMetrics {
                label: "a".to_owned(), ca: 1, ce: 0, instability: Some(0.0),
                abstractness: Some(0.5), distance: Some(0.1), fan_in: 1, fan_out: 0,
                in_cycle: false, lcom4: 1, is_god_module: false, is_bottleneck: false,
            },
            ModuleMetrics {
                label: "b".to_owned(), ca: 0, ce: 1, instability: Some(1.0),
                abstractness: Some(0.0), distance: Some(0.0), fan_in: 0, fan_out: 1,
                in_cycle: false, lcom4: 1, is_god_module: false, is_bottleneck: false,
            },
        ];
        (gm, cm, mm)
    }

    #[test]
    fn ahs_healthy_codebase_low_score() {
        let (gm, cm, mm) = healthy_metrics();
        let score = compute_ahs(&gm, &cm, &mm, &AhsWeights::default());
        assert!(score < 0.3, "healthy codebase should have AHS < 0.3, got {score}");
    }

    #[test]
    fn ahs_unhealthy_codebase_high_score() {
        let gm = GraphMetrics {
            spanning_tree_count: 100.0, entropy: 4.6, node_count: 5, edge_count: 10,
            normalized_entropy: Some(0.9), component_count: 1, density: Some(0.8),
            max_fan_in: None, max_fan_out: None, max_depth: 4, max_width: 3,
            tangling: Some(0.9),
        };
        let cm = CycleMetrics { cycle_count: 2, largest_cycle_size: 4, participation_ratio: 0.8 };
        let mm = vec![
            ModuleMetrics {
                label: "x".to_owned(), ca: 0, ce: 4, instability: Some(1.0),
                abstractness: Some(0.0), distance: Some(0.8), fan_in: 0, fan_out: 4,
                in_cycle: true, lcom4: 5, is_god_module: true, is_bottleneck: false,
            },
            ModuleMetrics {
                label: "y".to_owned(), ca: 4, ce: 0, instability: Some(0.0),
                abstractness: Some(0.0), distance: Some(0.9), fan_in: 4, fan_out: 0,
                in_cycle: true, lcom4: 3, is_god_module: false, is_bottleneck: true,
            },
        ];
        let score = compute_ahs(&gm, &cm, &mm, &AhsWeights::default());
        assert!(score > 0.6, "unhealthy codebase should have AHS > 0.6, got {score}");
    }

    #[test]
    fn ahs_zero_on_empty_modules() {
        let gm = GraphMetrics {
            spanning_tree_count: 0.0, entropy: 0.0, node_count: 0, edge_count: 0,
            normalized_entropy: None, component_count: 0, density: None,
            max_fan_in: None, max_fan_out: None, max_depth: 0, max_width: 0,
            tangling: None,
        };
        let cm = CycleMetrics { cycle_count: 0, largest_cycle_size: 0, participation_ratio: 0.0 };
        let score = compute_ahs(&gm, &cm, &[], &AhsWeights::default());
        assert!((score - 0.0).abs() < 1e-9);
    }

    #[test]
    fn ahs_respects_custom_weights() {
        let (gm, cm, mm) = healthy_metrics();
        let weights = AhsWeights {
            avg_distance: 0.0, cycle_ratio: 0.0, tangling: 1.0,
            avg_lcom4: 0.0, normalized_entropy: 0.0,
        };
        let score = compute_ahs(&gm, &cm, &mm, &weights);
        assert!((score - 0.1).abs() < 1e-9, "expected ~0.1, got {score}");
    }
}
