use std::collections::HashMap;

use crate::config::AppConfig;
use crate::debris_avoider::DebrisAvoider;
use crate::models::DebrisData;
use crate::models::TleData;

use chrono::Utc;

const MU_EARTH: f64 = 398600.4418;
const RE_EARTH: f64 = 6378.137;

fn make_test_config() -> AppConfig {
    toml::from_str(include_str!("../../config.toml")).unwrap()
}

fn make_leo_debris(
    debris_id: u32,
    altitude_km: f64,
    inclination_deg: f64,
    raan_deg: f64,
    arg_perigee_deg: f64,
    mean_anomaly_deg: f64,
) -> DebrisData {
    let sma = RE_EARTH + altitude_km;
    let mean_motion = (MU_EARTH / sma.powi(3)).sqrt() * 86400.0 / (2.0 * std::f64::consts::PI);
    DebrisData {
        debris_id,
        timestamp: Utc::now(),
        norad_id: format!("{:05}", debris_id),
        line1: format!(
            "1 {:05}U 24001A   24001.00000000  .00000000  00000-0  10000-4 0  9990",
            debris_id
        ),
        line2: format!(
            "2 {:05} {:08.4} {:08.7} {:08.4} {:08.4} {:08.4} {:011.8}",
            debris_id, inclination_deg, 0.0001, raan_deg, arg_perigee_deg, mean_anomaly_deg, mean_motion
        ),
        epoch_year: 2024.0,
        epoch_day: 1.0,
        mean_motion,
        eccentricity_tle: 0.0001,
        inclination_tle: inclination_deg,
        raan_tle: raan_deg,
        arg_perigee_tle: arg_perigee_deg,
        mean_anomaly_tle: mean_anomaly_deg,
        bstar: 0.00001,
        radar_cross_section: 0.1,
        object_type: "DEBRIS".to_string(),
    }
}

fn make_satellite_tle(
    satellite_id: u16,
    altitude_km: f64,
    inclination_deg: f64,
    raan_deg: f64,
    arg_perigee_deg: f64,
    mean_anomaly_deg: f64,
) -> TleData {
    let sma = RE_EARTH + altitude_km;
    let mean_motion = (MU_EARTH / sma.powi(3)).sqrt() * 86400.0 / (2.0 * std::f64::consts::PI);
    TleData {
        satellite_id,
        timestamp: Utc::now(),
        norad_id: format!("{:05}", satellite_id),
        line1: format!(
            "1 {:05}U 24001A   24001.00000000  .00000000  00000-0  10000-4 0  9990",
            satellite_id
        ),
        line2: format!(
            "2 {:05} {:08.4} {:08.7} {:08.4} {:08.4} {:08.4} {:011.8}",
            satellite_id, inclination_deg, 0.0001, raan_deg, arg_perigee_deg, mean_anomaly_deg, mean_motion
        ),
        epoch_year: 2024.0,
        epoch_day: 1.0,
        mean_motion,
        eccentricity_tle: 0.0001,
        inclination_tle: inclination_deg,
        raan_tle: raan_deg,
        arg_perigee_tle: arg_perigee_deg,
        mean_anomaly_tle: mean_anomaly_deg,
        bstar: 0.00001,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_debris_to_tle_id_mapping() {
        let config = make_test_config();
        let catalog = DebrisAvoider::new(&config);

        let debris = make_leo_debris(42, 550.0, 97.6, 0.0, 0.0, 0.0);
        let tle = catalog.debris_to_tle(&debris);

        let expected_sat_id = (42u16) | 0x8000;
        assert_eq!(
            tle.satellite_id, expected_sat_id,
            "satellite_id should be debris_id | 0x8000"
        );

        assert_eq!(tle.norad_id, debris.norad_id);
        assert_eq!(tle.epoch_year, debris.epoch_year);
        assert_eq!(tle.epoch_day, debris.epoch_day);
        assert_eq!(tle.mean_motion, debris.mean_motion);
        assert_eq!(tle.eccentricity_tle, debris.eccentricity_tle);
        assert_eq!(tle.inclination_tle, debris.inclination_tle);
        assert_eq!(tle.raan_tle, debris.raan_tle);
        assert_eq!(tle.arg_perigee_tle, debris.arg_perigee_tle);
        assert_eq!(tle.mean_anomaly_tle, debris.mean_anomaly_tle);
        assert_eq!(tle.bstar, debris.bstar);
        assert_eq!(tle.line1, debris.line1);
        assert_eq!(tle.line2, debris.line2);
    }

    #[test]
    fn test_debris_to_tle_id_mapping_high_debris_id() {
        let config = make_test_config();
        let catalog = DebrisAvoider::new(&config);

        let debris = make_leo_debris(255, 550.0, 97.6, 30.0, 45.0, 90.0);
        let tle = catalog.debris_to_tle(&debris);

        assert_eq!(tle.satellite_id, (255u16) | 0x8000);
    }

    #[tokio::test]
    async fn test_high_risk_debris_screening() {
        let config = make_test_config();
        let catalog = DebrisAvoider::new(&config);

        let close_debris = make_leo_debris(100, 550.0, 97.6, 0.0, 0.0, 0.0);
        let far_debris = make_leo_debris(200, 800.0, 45.0, 180.0, 90.0, 180.0);

        {
            let mut cache = catalog.get_debris_cache().write().await;
            cache.insert(close_debris.debris_id, close_debris.clone());
            cache.insert(far_debris.debris_id, far_debris.clone());
        }

        let satellite_tle = make_satellite_tle(1, 550.0, 97.6, 0.0, 0.0, 0.0);
        let mut satellite_tles = HashMap::new();
        satellite_tles.insert(satellite_tle.satellite_id, satellite_tle);

        let threshold = config.debris.collision_probability_threshold;
        let risks = catalog
            .find_high_risk_debris(&satellite_tles, 72.0, threshold)
            .await;

        let close_found = risks.iter().any(|r| r.debris_id == 100);
        assert!(
            close_found,
            "Co-orbital debris (same orbit as satellite) should exceed collision probability threshold"
        );

        let far_found = risks.iter().any(|r| r.debris_id == 200);
        assert!(
            !far_found,
            "Far-orbit debris (different altitude/inclination) should not exceed threshold"
        );

        for risk in &risks {
            assert!(
                risk.collision_probability > threshold,
                "All returned risks should have collision_probability > threshold, got {}",
                risk.collision_probability
            );
        }
    }

    #[tokio::test]
    async fn test_debris_screening_empty_cache() {
        let config = make_test_config();
        let catalog = DebrisAvoider::new(&config);

        let satellite_tle = make_satellite_tle(1, 550.0, 97.6, 0.0, 0.0, 0.0);
        let mut satellite_tles = HashMap::new();
        satellite_tles.insert(satellite_tle.satellite_id, satellite_tle);

        let risks = catalog
            .find_high_risk_debris(&satellite_tles, 72.0, 1e-4)
            .await;

        assert!(
            risks.is_empty(),
            "Empty debris cache should return no collision risks"
        );
    }

    #[tokio::test]
    async fn test_debris_screening_no_tles() {
        let config = make_test_config();
        let catalog = DebrisAvoider::new(&config);

        let debris = make_leo_debris(100, 550.0, 97.6, 0.0, 0.0, 0.0);
        {
            let mut cache = catalog.get_debris_cache().write().await;
            cache.insert(debris.debris_id, debris);
        }

        let satellite_tles: HashMap<u16, TleData> = HashMap::new();
        let risks = catalog
            .find_high_risk_debris(&satellite_tles, 72.0, 1e-4)
            .await;

        assert!(
            risks.is_empty(),
            "No satellite TLEs should result in no collision risks"
        );
    }

    #[test]
    fn test_debris_avoidance_maneuver_fuel_within_budget() {
        let config = make_test_config();
        let isp = config.optimizer.isp_seconds;
        let g0 = config.optimizer.g0_km_s2;
        let dry_mass = config.optimizer.dry_mass_kg;
        let ve = isp * g0;

        let typical_avoidance_dv_m_s = 5.0;
        let dv_km_s = typical_avoidance_dv_m_s / 1000.0;

        let fuel_cost = dry_mass * ((dv_km_s / ve).exp() - 1.0);

        assert!(
            fuel_cost > 0.0,
            "Fuel cost should be positive for positive delta-v, got {}",
            fuel_cost
        );

        let typical_propellant_remaining = 50.0;
        assert!(
            fuel_cost <= typical_propellant_remaining,
            "Avoidance fuel cost {} kg should be within typical propellant budget {} kg",
            fuel_cost,
            typical_propellant_remaining
        );

        let max_dv_km_s = typical_avoidance_dv_m_s / 1000.0;
        let max_fuel = dry_mass * ((max_dv_km_s / ve).exp() - 1.0);
        assert!(
            max_fuel > 0.0 && max_fuel <= typical_propellant_remaining,
            "Even at max avoidance dv, fuel {} should be within budget {}",
            max_fuel,
            typical_propellant_remaining
        );

        let large_dv_m_s = 50.0;
        let large_dv_km_s = large_dv_m_s / 1000.0;
        let large_fuel = dry_mass * ((large_dv_km_s / ve).exp() - 1.0);
        assert!(
            large_fuel > 0.0,
            "Fuel cost for 50 m/s avoidance should be positive, got {}",
            large_fuel
        );
        assert!(
            large_fuel <= 100.0,
            "Fuel cost for 50 m/s avoidance {} should be reasonable (<100 kg)",
            large_fuel
        );
    }

    #[tokio::test]
    async fn test_debris_collision_alert_level_assignment() {
        let config = make_test_config();
        let catalog = DebrisAvoider::new(&config);

        let close_debris = make_leo_debris(100, 550.0, 97.6, 0.0, 0.0, 0.0);
        let debris_tle = catalog.debris_to_tle(&close_debris);
        let satellite_tle = make_satellite_tle(1, 550.0, 97.6, 0.0, 0.0, 0.0);

        let analysis = catalog.analyze_debris_satellite_pair(&debris_tle, &satellite_tle, 72.0);

        assert!(
            analysis.collision_probability > config.collision.alert_level2_probability,
            "Co-orbital collision probability {} should exceed level-2 threshold {}",
            analysis.collision_probability,
            config.collision.alert_level2_probability
        );
        assert_eq!(
            analysis.alert_level, 2,
            "Co-orbital debris should produce alert_level=2 (danger)"
        );

        let far_debris = make_leo_debris(200, 800.0, 45.0, 180.0, 90.0, 180.0);
        let far_debris_tle = catalog.debris_to_tle(&far_debris);
        let analysis_far = catalog.analyze_debris_satellite_pair(&far_debris_tle, &satellite_tle, 72.0);

        assert!(
            analysis_far.collision_probability <= config.collision.alert_level1_probability,
            "Far-orbit collision probability {} should be below level-1 threshold {}",
            analysis_far.collision_probability,
            config.collision.alert_level1_probability
        );
        assert_eq!(
            analysis_far.alert_level, 0,
            "Far-orbit debris should produce alert_level=0 (safe)"
        );
    }

    #[tokio::test]
    async fn test_debris_orbit_path_generation() {
        let config = make_test_config();
        let catalog = DebrisAvoider::new(&config);

        let debris = make_leo_debris(100, 550.0, 97.6, 0.0, 0.0, 0.0);
        {
            let mut cache = catalog.get_debris_cache().write().await;
            cache.insert(debris.debris_id, debris);
        }

        let path = catalog.get_debris_orbit_path(100).await;

        assert!(
            !path.is_empty(),
            "Orbit path should not be empty for a known debris object"
        );

        assert!(
            path.len() > 10,
            "Orbit path should contain a reasonable number of points, got {}",
            path.len()
        );

        assert!(
            path.len() <= 100,
            "Orbit path should not have an excessive number of points, got {}",
            path.len()
        );

        for pos in &path {
            let r = (pos.x * pos.x + pos.y * pos.y + pos.z * pos.z).sqrt();
            let expected_sma = RE_EARTH + 550.0;
            assert!(
                (r - expected_sma).abs() < 100.0,
                "Position radius {} km should be near LEO semi-major axis {} km (within 100 km tolerance)",
                r,
                expected_sma
            );
        }
    }

    #[tokio::test]
    async fn test_debris_positions_generation() {
        let config = make_test_config();
        let catalog = DebrisAvoider::new(&config);

        let debris1 = make_leo_debris(100, 550.0, 97.6, 0.0, 0.0, 0.0);
        let debris2 = make_leo_debris(200, 600.0, 97.6, 45.0, 0.0, 90.0);

        {
            let mut cache = catalog.get_debris_cache().write().await;
            cache.insert(debris1.debris_id, debris1.clone());
            cache.insert(debris2.debris_id, debris2.clone());
        }

        let positions = catalog.get_debris_positions().await;

        assert_eq!(
            positions.len(),
            2,
            "Should return positions for exactly 2 debris objects"
        );

        let pos_100 = positions.iter().find(|p| p.debris_id == 100);
        assert!(pos_100.is_some(), "Should contain position for debris_id=100");
        let pos_100 = pos_100.unwrap();
        assert_eq!(pos_100.norad_id, "00100");
        assert_eq!(pos_100.object_type, "DEBRIS");

        let r1 = (pos_100.position_x.powi(2)
            + pos_100.position_y.powi(2)
            + pos_100.position_z.powi(2))
        .sqrt();
        let expected_r1 = RE_EARTH + 550.0;
        assert!(
            (r1 - expected_r1).abs() < 100.0,
            "Debris 100 position radius {} should be near {} km",
            r1,
            expected_r1
        );

        let pos_200 = positions.iter().find(|p| p.debris_id == 200);
        assert!(pos_200.is_some(), "Should contain position for debris_id=200");
        let pos_200 = pos_200.unwrap();
        assert_eq!(pos_200.norad_id, "00200");
        assert_eq!(pos_200.object_type, "DEBRIS");

        let r2 = (pos_200.position_x.powi(2)
            + pos_200.position_y.powi(2)
            + pos_200.position_z.powi(2))
        .sqrt();
        let expected_r2 = RE_EARTH + 600.0;
        assert!(
            (r2 - expected_r2).abs() < 100.0,
            "Debris 200 position radius {} should be near {} km",
            r2,
            expected_r2
        );
    }

    #[tokio::test]
    async fn test_debris_orbit_path_missing_debris() {
        let config = make_test_config();
        let catalog = DebrisAvoider::new(&config);

        let path = catalog.get_debris_orbit_path(99999).await;

        assert!(
            path.is_empty(),
            "Orbit path should be empty for a non-existent debris ID"
        );
    }
}
