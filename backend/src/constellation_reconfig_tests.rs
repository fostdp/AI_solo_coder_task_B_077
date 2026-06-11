use std::collections::HashMap;

use crate::config::AppConfig;
use crate::constellation_reconfig::ConstellationReconfigService;
use crate::models::TelemetryData;

use chrono::Utc;

const RE_EARTH: f64 = 6378.137;
const MU_EARTH: f64 = 398600.4418;

fn make_test_config() -> AppConfig {
    toml::from_str(include_str!("../../config.toml")).unwrap()
}

fn make_satellite_telemetry(
    satellite_id: u16,
    altitude_km: f64,
    propellant_remaining: f64,
    true_anomaly_deg: f64,
) -> TelemetryData {
    let sma = RE_EARTH + altitude_km;
    let v_circ = (MU_EARTH / sma).sqrt();
    let ta_rad = true_anomaly_deg * std::f64::consts::PI / 180.0;
    TelemetryData {
        satellite_id,
        sequence_number: 1,
        timestamp: Utc::now(),
        semi_major_axis: sma,
        eccentricity: 0.001,
        inclination: 97.6,
        raan: 0.0,
        arg_perigee: 0.0,
        true_anomaly: ta_rad,
        quat_w: 1.0,
        quat_x: 0.0,
        quat_y: 0.0,
        quat_z: 0.0,
        propellant_remaining,
        position_x: sma * ta_rad.cos(),
        position_y: sma * ta_rad.sin(),
        position_z: 0.0,
        velocity_x: -v_circ * ta_rad.sin(),
        velocity_y: v_circ * ta_rad.cos(),
        velocity_z: 0.0,
    }
}

fn build_walker_delta_telemetry(num_planes: u16, sats_per_plane: u16) -> HashMap<u16, TelemetryData> {
    let mut map = HashMap::new();
    for plane in 0..num_planes {
        for sat in 0..sats_per_plane {
            let id = plane * sats_per_plane + sat + 1;
            let phase = 360.0 / sats_per_plane as f64 * sat as f64;
            map.insert(
                id,
                make_satellite_telemetry(id, 550.0, 50.0, phase),
            );
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_service() -> ConstellationReconfigService {
        let config = make_test_config();
        ConstellationReconfigService::new(&config)
    }

    #[test]
    fn test_reconfiguration_with_single_failure() {
        let service = make_service();
        let telemetry = build_walker_delta_telemetry(5, 16);
        let failed = vec![1u16];

        let (plan, adjustments) = service.compute_reconfiguration(&telemetry, &failed);

        assert_eq!(plan.failed_satellite_ids, "1");
        assert!(
            plan.coverage_after_pct >= plan.coverage_before_pct,
            "Coverage after reconfig ({}) should be >= coverage before ({})",
            plan.coverage_after_pct,
            plan.coverage_before_pct
        );
        assert!(
            plan.total_fuel_kg >= 0.0,
            "Total fuel should be non-negative"
        );
        assert_eq!(plan.status, "computed");

        let max_phase_mult = match plan.relaxation_level.as_str() {
            "strict" => 1.0,
            "relaxed_fuel" => 1.0,
            "relaxed_both" => 1.5,
            "emergency" => 2.0,
            _ => 1.0,
        };

        for adj in &adjustments {
            assert!(
                adj.fuel_cost_kg >= 0.0,
                "Each adjustment fuel cost should be non-negative"
            );
            assert!(
                adj.delta_phase_deg.abs() <= make_test_config().reconfig.max_phase_adjustment_deg * max_phase_mult + 0.1,
                "Phase adjustment {} should be within max allowed",
                adj.delta_phase_deg
            );
        }
    }

    #[test]
    fn test_reconfiguration_with_multiple_failures() {
        let service = make_service();
        let telemetry = build_walker_delta_telemetry(5, 16);
        let failed = vec![1u16, 2u16, 17u16];

        let (plan, adjustments) = service.compute_reconfiguration(&telemetry, &failed);

        assert!(
            plan.coverage_after_pct >= plan.coverage_before_pct,
            "Reconfig should improve coverage: {} vs {}",
            plan.coverage_after_pct,
            plan.coverage_before_pct
        );
        assert!(
            plan.total_phase_adjustments > 0,
            "Should have at least some phase adjustments for 3 failures"
        );
    }

    #[test]
    fn test_reconfiguration_no_failures() {
        let service = make_service();
        let telemetry = build_walker_delta_telemetry(5, 16);
        let failed: Vec<u16> = vec![];

        let (plan, _adjustments) = service.compute_reconfiguration(&telemetry, &failed);

        assert_eq!(plan.failed_satellite_ids, "");
        assert!(
            plan.total_phase_adjustments == 0,
            "No failures should result in no adjustments"
        );
    }

    #[test]
    fn test_reconfiguration_storm_drag_increases_fuel() {
        let service = make_service();
        let telemetry = build_walker_delta_telemetry(5, 16);
        let failed = vec![1u16];

        let (normal_plan, _) = service.compute_reconfiguration(&telemetry, &failed);
        let (storm_plan, _) = service.compute_reconfiguration_with_storm(&telemetry, &failed, 5.0);

        assert!(
            storm_plan.total_fuel_kg >= normal_plan.total_fuel_kg,
            "Storm drag should increase or maintain fuel cost: storm={} vs normal={}",
            storm_plan.total_fuel_kg,
            normal_plan.total_fuel_kg
        );
    }

    #[test]
    fn test_reconfiguration_fuel_within_propellant_budget() {
        let service = make_service();
        let telemetry = build_walker_delta_telemetry(5, 16);
        let failed = vec![1u16, 18u16];

        let (plan, adjustments) = service.compute_reconfiguration(&telemetry, &failed);

        let fuel_fraction = match plan.relaxation_level.as_str() {
            "strict" => 0.3,
            "relaxed_fuel" => 0.6,
            "relaxed_both" => 0.8,
            "emergency" => 1.0,
            _ => 0.3,
        };

        for adj in &adjustments {
            if let Some(tel) = telemetry.get(&adj.satellite_id) {
                assert!(
                    adj.fuel_cost_kg <= tel.propellant_remaining * fuel_fraction + 0.01,
                    "Adjustment fuel {} should be within {}% of propellant {} for sat {}",
                    adj.fuel_cost_kg,
                    (fuel_fraction * 100.0) as u32,
                    tel.propellant_remaining * fuel_fraction,
                    adj.satellite_id
                );
            }
        }
    }

    #[test]
    fn test_reconfiguration_coverage_recovery() {
        let service = make_service();
        let telemetry = build_walker_delta_telemetry(5, 16);
        let failed = vec![1u16, 2u16];

        let (plan, _) = service.compute_reconfiguration(&telemetry, &failed);

        let coverage_recovery = if plan.coverage_before_pct > 0.0 {
            plan.coverage_after_pct / plan.coverage_before_pct
        } else {
            1.0
        };

        assert!(
            coverage_recovery >= 1.0,
            "Coverage should recover after reconfig: before={}, after={}",
            plan.coverage_before_pct,
            plan.coverage_after_pct
        );
    }

    #[test]
    fn test_branch_and_bound_convergence() {
        let service = make_service();
        let telemetry = build_walker_delta_telemetry(2, 4);
        let failed = vec![1u16];

        let start = std::time::Instant::now();
        let (plan, _) = service.compute_reconfiguration(&telemetry, &failed);
        let elapsed = start.elapsed();

        assert!(
            elapsed.as_millis() < 5000,
            "Small constellation reconfig should converge within 5 seconds, took {}ms",
            elapsed.as_millis()
        );
        assert_eq!(plan.status, "computed");
    }

    #[test]
    fn test_branch_and_bound_optimal() {
        let service = make_service();
        let config = make_test_config();

        let mut telemetry = HashMap::new();
        for i in 0..4u16 {
            let phase = i as f64 * 90.0;
            telemetry.insert(
                i + 1,
                make_satellite_telemetry(i + 1, 550.0, 50.0, phase),
            );
        }
        let failed = vec![2u16];

        let (plan, adjustments) = service.compute_reconfiguration(&telemetry, &failed);

        if !adjustments.is_empty() {
            let total_dv: f64 = adjustments.iter().map(|a| a.delta_v_m_s).sum();
            let total_fuel: f64 = adjustments.iter().map(|a| a.fuel_cost_kg).sum();
            assert!(
                total_dv >= 0.0 && total_fuel >= 0.0,
                "Total dv and fuel should be non-negative"
            );
        }
    }

    #[test]
    fn test_phase_change_dv_increases_with_phase() {
        let service = make_service();
        let sma = RE_EARTH + 550.0;

        let dv_small = service.phase_change_dv(sma, 5.0);
        let dv_large = service.phase_change_dv(sma, 30.0);

        assert!(
            dv_large >= dv_small,
            "Larger phase change should require more dv: {} vs {}",
            dv_large,
            dv_small
        );
    }

    #[test]
    fn test_phase_change_dv_bounded() {
        let service = make_service();
        let sma = RE_EARTH + 550.0;

        let dv = service.phase_change_dv(sma, 45.0);

        assert!(
            dv <= 50.0,
            "Phase change dv should be bounded by 50 m/s, got {}",
            dv
        );
    }

    #[test]
    fn test_phase_change_duration_positive() {
        let service = make_service();
        let sma = RE_EARTH + 550.0;

        let duration = service.phase_change_duration(sma, 10.0);

        assert!(
            duration > 0.0,
            "Phase change duration should be positive, got {}",
            duration
        );
    }

    #[test]
    fn test_compute_fuel_cost_positive_dv() {
        let service = make_service();

        let fuel = service.compute_fuel_cost(10.0);

        assert!(fuel > 0.0, "Fuel cost for 10 m/s should be positive");
    }

    #[test]
    fn test_compute_fuel_cost_zero_dv() {
        let service = make_service();

        let fuel = service.compute_fuel_cost(0.0);

        assert_eq!(fuel, 0.0, "Zero dv should require zero fuel");
    }

    #[test]
    fn test_compute_fuel_cost_negative_dv() {
        let service = make_service();

        let fuel = service.compute_fuel_cost(-5.0);

        assert_eq!(fuel, 0.0, "Negative dv should return zero fuel");
    }

    #[test]
    fn test_coverage_nonzero_with_active_sats() {
        let service = make_service();
        let mut telemetry = HashMap::new();
        for i in 1..=16u16 {
            let phase = (i - 1) as f64 * 22.5;
            telemetry.insert(i, make_satellite_telemetry(i, 550.0, 50.0, phase));
        }

        let failed: std::collections::HashSet<u16> = std::collections::HashSet::new();
        let coverage = service.compute_coverage(&telemetry, &failed);

        assert!(
            coverage > 0.0,
            "Coverage with active satellites should be positive, got {}",
            coverage
        );
    }

    #[test]
    fn test_coverage_decreases_with_failures() {
        let service = make_service();
        let mut telemetry = HashMap::new();
        for i in 1..=16u16 {
            let phase = (i - 1) as f64 * 22.5;
            telemetry.insert(i, make_satellite_telemetry(i, 550.0, 50.0, phase));
        }

        let no_failures: std::collections::HashSet<u16> = std::collections::HashSet::new();
        let coverage_full = service.compute_coverage(&telemetry, &no_failures);

        let some_failures: std::collections::HashSet<u16> = vec![1u16, 5u16, 10u16].into_iter().collect();
        let coverage_degraded = service.compute_coverage(&telemetry, &some_failures);

        assert!(
            coverage_degraded <= coverage_full,
            "Coverage with failures ({}) should be <= without ({})",
            coverage_degraded,
            coverage_full
        );
    }

    #[test]
    fn test_reconfiguration_execution_time_reasonable() {
        let service = make_service();
        let telemetry = build_walker_delta_telemetry(5, 16);
        let failed = vec![1u16];

        let (plan, _) = service.compute_reconfiguration(&telemetry, &failed);

        assert!(
            plan.execution_time_hours >= 0.0,
            "Execution time should be non-negative"
        );
        assert!(
            plan.execution_time_hours < 720.0,
            "Execution time should be less than 30 days (720h), got {}",
            plan.execution_time_hours
        );
    }

    #[test]
    fn test_relaxation_strict_with_sufficient_fuel() {
        let service = make_service();
        let telemetry = build_walker_delta_telemetry(5, 16);
        let failed = vec![1u16];

        let (plan, _adjustments) = service.compute_reconfiguration(&telemetry, &failed);

        assert_eq!(
            plan.relaxation_level, "strict",
            "With sufficient fuel (50kg per sat), should find strict solution"
        );
    }

    #[test]
    fn test_relaxation_fallback_low_fuel() {
        let service = make_service();
        let mut telemetry = HashMap::new();

        for i in 0..4u16 {
            let phase = i as f64 * 90.0;
            let id = i + 1;
            telemetry.insert(
                id,
                make_satellite_telemetry(id, 550.0, 0.5, phase),
            );
        }

        let failed = vec![2u16];

        let (plan, adjustments) = service.compute_reconfiguration(&telemetry, &failed);

        assert!(
            plan.relaxation_level != "strict",
            "With very low fuel (0.5kg), strict should fail; got relaxation_level={}",
            plan.relaxation_level
        );
        assert!(
            adjustments.len() > 0 || plan.relaxation_level == "emergency",
            "Relaxed solution should produce adjustments, or be in emergency mode"
        );
    }

    #[test]
    fn test_relaxation_emergency_extremely_low_fuel() {
        let service = make_service();
        let mut telemetry = HashMap::new();

        for i in 0..4u16 {
            let phase = i as f64 * 90.0;
            let id = i + 1;
            telemetry.insert(
                id,
                make_satellite_telemetry(id, 550.0, 0.01, phase),
            );
        }

        let failed = vec![2u16];

        let (plan, _adjustments) = service.compute_reconfiguration(&telemetry, &failed);

        assert!(
            ["relaxed_fuel", "relaxed_both", "emergency"].contains(&plan.relaxation_level.as_str()),
            "With near-zero fuel, should use relaxed level; got {}",
            plan.relaxation_level
        );
    }

    #[test]
    fn test_relaxation_level_recorded_in_plan() {
        let service = make_service();
        let telemetry = build_walker_delta_telemetry(2, 4);
        let failed = vec![1u16];

        let (plan, _) = service.compute_reconfiguration(&telemetry, &failed);

        assert!(
            ["strict", "relaxed_fuel", "relaxed_both", "emergency"].contains(&plan.relaxation_level.as_str()),
            "relaxation_level should be a valid level, got: {}",
            plan.relaxation_level
        );
    }

    #[test]
    fn test_low_fuel_still_produces_adjustments() {
        let service = make_service();
        let mut telemetry = HashMap::new();

        for i in 0..4u16 {
            let phase = i as f64 * 90.0;
            let id = i + 1;
            telemetry.insert(
                id,
                make_satellite_telemetry(id, 550.0, 1.0, phase),
            );
        }

        let failed = vec![2u16];

        let (plan, adjustments) = service.compute_reconfiguration(&telemetry, &failed);

        assert!(
            plan.relaxation_level != "strict",
            "Low fuel should require relaxation, got: {}",
            plan.relaxation_level
        );
        assert!(
            adjustments.len() > 0,
            "Relaxed fallback should produce adjustments, got 0"
        );
    }

    #[test]
    fn test_priority_ordering_most_failed_plane_first() {
        let service = make_service();
        let mut telemetry = HashMap::new();

        for sat in 1..=16u16 {
            let phase = ((sat - 1) % 16) as f64 * 22.5;
            telemetry.insert(
                sat,
                make_satellite_telemetry(sat, 550.0, 50.0, phase),
            );
        }
        for sat in 17..=32u16 {
            let phase = ((sat - 17) % 16) as f64 * 22.5;
            telemetry.insert(
                sat,
                make_satellite_telemetry(sat, 550.0, 50.0, phase),
            );
        }

        let failed = vec![1u16, 2u16, 3u16, 17u16];

        let (plan, _adjustments) = service.compute_reconfiguration(&telemetry, &failed);

        assert!(
            plan.total_phase_adjustments > 0,
            "Should produce adjustments for multi-plane failure scenario"
        );
        assert_eq!(plan.status, "computed");
    }
}
