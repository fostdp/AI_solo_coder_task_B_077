use crate::config::AppConfig;
use crate::eol_planner::{DeorbitManeuverStep, EolPlanner, GroundTrackPoint};
use crate::models::{TelemetryData, TleData};
use crate::space_weather_responder::SpaceWeatherResponder;

use chrono::Utc;
use std::sync::Arc;

const RE_EARTH: f64 = 6378.137;
const MU_EARTH: f64 = 398600.4418;

fn make_test_config() -> AppConfig {
    toml::from_str(include_str!("../../config.toml")).unwrap()
}

fn make_solar_storm_service() -> Arc<SpaceWeatherResponder> {
    Arc::new(SpaceWeatherResponder::new(&make_test_config()))
}

fn make_telemetry(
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

fn make_tle(satellite_id: u16, altitude_km: f64) -> TleData {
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
            satellite_id, 97.6, 0.0001, 0.0, 0.0, 0.0, mean_motion
        ),
        epoch_year: 2024.0,
        epoch_day: 1.0,
        mean_motion,
        eccentricity_tle: 0.0001,
        inclination_tle: 97.6,
        raan_tle: 0.0,
        arg_perigee_tle: 0.0,
        mean_anomaly_tle: 0.0,
        bstar: 0.00001,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_service() -> EolPlanner {
        let config = make_test_config();
        let storm = make_solar_storm_service();
        EolPlanner::new(&config, storm)
    }

    #[test]
    fn test_reentry_prediction_high_orbit() {
        let service = make_service();
        let sma = RE_EARTH + 550.0;
        let decay_rate = service.compute_orbit_decay_rate(sma, 0.001, None, None);

        let days = service.predict_days_to_reentry(sma, 0.001, decay_rate, 1.0);

        assert!(
            days > 0.0,
            "Days to reentry should be positive for LEO satellite, got {}",
            days
        );
        assert!(
            days < 99999.0,
            "Satellite at 550km should have finite reentry time, got {}",
            days
        );
    }

    #[test]
    fn test_reentry_prediction_low_orbit() {
        let service = make_service();
        let sma = RE_EARTH + 200.0;
        let decay_rate = service.compute_orbit_decay_rate(sma, 0.001, None, None);

        let days = service.predict_days_to_reentry(sma, 0.001, decay_rate, 1.0);

        assert!(
            days > 0.0,
            "Days to reentry should be positive for 200km orbit"
        );
        let high_orbit_days = {
            let sma_high = RE_EARTH + 550.0;
            let dr_high = service.compute_orbit_decay_rate(sma_high, 0.001, None, None);
            service.predict_days_to_reentry(sma_high, 0.001, dr_high, 1.0)
        };
        assert!(
            days < high_orbit_days,
            "Lower orbit should reenter faster: {} vs {}",
            days,
            high_orbit_days
        );
    }

    #[test]
    fn test_reentry_prediction_already_reentered() {
        let service = make_service();
        let reentry_sma = RE_EARTH + 80.0;
        let days = service.predict_days_to_reentry(reentry_sma, 0.001, -0.1, 1.0);

        assert_eq!(
            days, 0.0,
            "Satellite at reentry altitude should have 0 days to reentry"
        );
    }

    #[test]
    fn test_reentry_prediction_below_reentry() {
        let service = make_service();
        let below_sma = RE_EARTH + 50.0;
        let days = service.predict_days_to_reentry(below_sma, 0.001, -0.1, 1.0);

        assert_eq!(
            days, 0.0,
            "Satellite below reentry altitude should have 0 days"
        );
    }

    #[test]
    fn test_storm_drag_accelerates_decay() {
        let service = make_service();
        let sma = RE_EARTH + 550.0;

        let normal_decay = service.compute_orbit_decay_rate(sma, 0.001, None, None);
        let storm_decay = service.compute_orbit_decay_rate(sma, 0.001, Some(5.0), None);

        assert!(
            storm_decay.abs() > normal_decay.abs(),
            "Storm drag (5x) should increase decay rate: |storm|={} vs |normal|={}",
            storm_decay.abs(),
            normal_decay.abs()
        );

        let ratio = storm_decay.abs() / normal_decay.abs();
        assert!(
            (ratio - 5.0).abs() < 0.1,
            "Storm decay ratio should be ~5.0, got {}",
            ratio
        );
    }

    #[test]
    fn test_storm_drag_reduces_reentry_time() {
        let service = make_service();
        let sma = RE_EARTH + 550.0;

        let normal_decay = service.compute_orbit_decay_rate(sma, 0.001, None, None);
        let normal_days = service.predict_days_to_reentry(sma, 0.001, normal_decay, 1.0);

        let storm_decay = service.compute_orbit_decay_rate(sma, 0.001, Some(5.0), None);
        let storm_days = service.predict_days_to_reentry(sma, 0.001, storm_decay, 1.0);

        assert!(
            storm_days < normal_days,
            "Storm should reduce reentry time: storm={} vs normal={}",
            storm_days,
            normal_days
        );
    }

    #[test]
    fn test_landing_zone_coordinates() {
        let service = make_service();
        let tle = make_tle(1, 550.0);
        let days = 100.0;

        let (lat, lon, uncertainty) = service.predict_landing_zone(&tle, days);

        assert!(
            lat >= -90.0 && lat <= 90.0,
            "Latitude should be in [-90, 90], got {}",
            lat
        );
        assert!(
            lon >= -180.0 && lon <= 180.0,
            "Longitude should be in [-180, 180], got {}",
            lon
        );
        assert!(
            uncertainty > 0.0,
            "Uncertainty should be positive, got {}",
            uncertainty
        );
    }

    #[test]
    fn test_landing_uncertainty_grows_with_time() {
        let service = make_service();
        let tle = make_tle(1, 550.0);

        let (_, _, unc_short) = service.predict_landing_zone(&tle, 10.0);
        let (_, _, unc_long) = service.predict_landing_zone(&tle, 365.0);

        assert!(
            unc_long > unc_short,
            "Longer time to reentry should have larger uncertainty: {} vs {}",
            unc_long,
            unc_short
        );
    }

    #[test]
    fn test_landing_zone_far_future() {
        let service = make_service();
        let tle = make_tle(1, 550.0);

        let (lat, lon, unc) = service.predict_landing_zone(&tle, 99999.0);

        assert_eq!(lat, 0.0, "Far future should return 0 latitude");
        assert_eq!(lon, 0.0, "Far future should return 0 longitude");
        assert!(
            unc > 0.0,
            "Far future should still return positive uncertainty"
        );
    }

    #[test]
    fn test_deorbit_dv_positive_for_above_target() {
        let service = make_service();
        let sma = RE_EARTH + 550.0;
        let dv = service.compute_deorbit_dv(sma);

        assert!(
            dv > 0.0,
            "Deorbit dv should be positive for satellite above target altitude"
        );
    }

    #[test]
    fn test_deorbit_dv_zero_at_target() {
        let service = make_service();
        let target_alt = make_test_config().eol.deorbit_target_altitude_km;
        let sma = RE_EARTH + target_alt;
        let dv = service.compute_deorbit_dv(sma);

        assert_eq!(
            dv, 0.0,
            "Deorbit dv should be 0 at target altitude"
        );
    }

    #[test]
    fn test_deorbit_dv_zero_below_target() {
        let service = make_service();
        let sma = RE_EARTH + 100.0;
        let dv = service.compute_deorbit_dv(sma);

        assert_eq!(
            dv, 0.0,
            "Deorbit dv should be 0 below target altitude"
        );
    }

    #[test]
    fn test_deorbit_fuel_positive() {
        let service = make_service();
        let sma = RE_EARTH + 550.0;
        let dv = service.compute_deorbit_dv(sma);
        let fuel = service.compute_deorbit_fuel(dv);

        assert!(
            fuel > 0.0,
            "Deorbit fuel should be positive, got {}",
            fuel
        );
    }

    #[test]
    fn test_deorbit_fuel_zero_for_zero_dv() {
        let service = make_service();
        let fuel = service.compute_deorbit_fuel(0.0);

        assert_eq!(fuel, 0.0, "Zero dv should require zero fuel");
    }

    #[test]
    fn test_deorbit_fuel_reasonable() {
        let service = make_service();
        let sma = RE_EARTH + 550.0;
        let dv = service.compute_deorbit_dv(sma);
        let fuel = service.compute_deorbit_fuel(dv);

        assert!(
            fuel < 100.0,
            "Deorbit fuel for 550km should be reasonable (<100 kg), got {}",
            fuel
        );
    }

    #[test]
    fn test_generate_report_disposal_status_controlled() {
        let service = make_service();
        let telemetry = make_telemetry(1, 550.0, 5.0, 0.0);
        let tle = make_tle(1, 550.0);

        let report = service.generate_report(&telemetry, &tle, None, None);

        assert_eq!(report.satellite_id, 1);
        assert!(
            report.propellant_remaining <= make_test_config().eol.propellant_threshold_pct,
            "Report should reflect low propellant"
        );
        assert!(
            report.deorbit_feasible || report.disposal_status == "uncontrolled_reentry_risk",
            "If not feasible, should be uncontrolled"
        );
        if report.deorbit_feasible {
            assert_eq!(
                report.disposal_status, "controlled_deorbit_required",
                "Low propellant with feasible deorbit should require controlled deorbit"
            );
        }
    }

    #[test]
    fn test_generate_report_disposal_status_nominal() {
        let service = make_service();
        let telemetry = make_telemetry(1, 550.0, 80.0, 0.0);
        let tle = make_tle(1, 550.0);

        let report = service.generate_report(&telemetry, &tle, None, None);

        assert!(
            report.disposal_status == "nominal" || report.disposal_status == "monitoring",
            "High propellant should be nominal or monitoring, got {}",
            report.disposal_status
        );
    }

    #[test]
    fn test_generate_report_with_storm_drag() {
        let service = make_service();
        let telemetry = make_telemetry(1, 550.0, 10.0, 0.0);
        let tle = make_tle(1, 550.0);

        let normal_report = service.generate_report(&telemetry, &tle, None, None);
        let storm_report = service.generate_report(&telemetry, &tle, Some(5.0), None);

        assert!(
            storm_report.orbit_decay_rate_km_day.abs() > normal_report.orbit_decay_rate_km_day.abs(),
            "Storm report should have higher decay rate"
        );
    }

    #[test]
    fn test_deorbit_maneuver_sequence_steps() {
        let service = make_service();
        let telemetry = make_telemetry(1, 550.0, 10.0, 0.0);
        let tle = make_tle(1, 550.0);
        let report = service.generate_report(&telemetry, &tle, None, None);

        let steps = service.generate_deorbit_maneuver_sequence(&telemetry, &report);

        assert!(
            !steps.is_empty(),
            "Maneuver sequence should not be empty for satellite above target"
        );

        assert_eq!(steps[0].step_number, 1, "First step should be numbered 1");

        for i in 1..steps.len() {
            assert_eq!(
                steps[i].step_number as usize,
                i + 1,
                "Step numbering should be sequential"
            );
        }

        let total_fuel: f64 = steps.iter().map(|s| s.fuel_cost_kg).sum();
        assert!(
            total_fuel >= 0.0,
            "Total fuel should be non-negative"
        );
    }

    #[test]
    fn test_deorbit_maneuver_sequence_at_target() {
        let service = make_service();
        let target_alt = make_test_config().eol.deorbit_target_altitude_km;
        let telemetry = make_telemetry(1, target_alt, 10.0, 0.0);
        let tle = make_tle(1, target_alt);
        let report = service.generate_report(&telemetry, &tle, None, None);

        let steps = service.generate_deorbit_maneuver_sequence(&telemetry, &report);

        assert_eq!(
            steps.len(),
            1,
            "At target altitude should have single step"
        );
        assert_eq!(steps[0].delta_v_m_s, 0.0, "No dv needed at target");
    }

    #[test]
    fn test_deorbit_maneuver_total_fuel_within_propellant() {
        let service = make_service();
        let telemetry = make_telemetry(1, 550.0, 30.0, 0.0);
        let tle = make_tle(1, 550.0);
        let report = service.generate_report(&telemetry, &tle, None, None);

        let steps = service.generate_deorbit_maneuver_sequence(&telemetry, &report);
        let total_fuel: f64 = steps.iter().map(|s| s.fuel_cost_kg).sum();

        if report.deorbit_feasible {
            assert!(
                total_fuel <= telemetry.propellant_remaining,
                "Total deorbit fuel {} should be within remaining propellant {}",
                total_fuel,
                telemetry.propellant_remaining
            );
        }
    }

    #[test]
    fn test_ground_track_basic() {
        let service = make_service();
        let tle = make_tle(1, 550.0);

        let points = service.predict_ground_track(&tle, 10.0, 20);

        assert_eq!(points.len(), 20, "Should return exactly 20 points");

        for pt in &points {
            assert!(
                pt.latitude >= -90.0 && pt.latitude <= 90.0,
                "Latitude {} out of range",
                pt.latitude
            );
            assert!(
                pt.longitude >= -180.0 && pt.longitude <= 180.0,
                "Longitude {} out of range",
                pt.longitude
            );
            assert!(
                pt.altitude_km > 0.0,
                "Altitude should be positive, got {}",
                pt.altitude_km
            );
            assert!(
                pt.time_offset_days > 0.0,
                "Time offset should be positive"
            );
        }
    }

    #[test]
    fn test_ground_track_zero_points() {
        let service = make_service();
        let tle = make_tle(1, 550.0);

        let points = service.predict_ground_track(&tle, 10.0, 0);

        assert!(points.is_empty(), "Zero num_points should return empty");
    }

    #[test]
    fn test_ground_track_zero_days() {
        let service = make_service();
        let tle = make_tle(1, 550.0);

        let points = service.predict_ground_track(&tle, 0.0, 20);

        assert!(
            points.is_empty(),
            "Zero days_to_reentry should return empty"
        );
    }

    #[test]
    fn test_ground_track_time_progression() {
        let service = make_service();
        let tle = make_tle(1, 550.0);

        let points = service.predict_ground_track(&tle, 10.0, 10);

        for i in 1..points.len() {
            assert!(
                points[i].time_offset_days > points[i - 1].time_offset_days,
                "Time should be monotonically increasing"
            );
        }
    }

    #[test]
    fn test_atmospheric_density_decreases_with_altitude() {
        let service = make_service();

        let rho_low = service.atmospheric_density(200.0);
        let rho_high = service.atmospheric_density(600.0);

        assert!(
            rho_high < rho_low,
            "Density at 600km ({}) should be less than at 200km ({})",
            rho_high,
            rho_low
        );
    }

    #[test]
    fn test_atmospheric_density_negative_altitude() {
        let service = make_service();

        let rho = service.atmospheric_density(-10.0);

        assert!(
            rho > 0.0,
            "Negative altitude should still return positive density"
        );
        assert_eq!(
            rho,
            make_test_config().atmosphere.rho0,
            "Negative altitude should return reference density"
        );
    }

    #[test]
    fn test_density_correction_factor_initial() {
        let service = make_service();
        let factor = service.get_density_correction_factor();
        let val = *factor.blocking_read();
        assert!(
            (val - 1.0).abs() < 1e-10,
            "Initial density correction factor should be 1.0, got {}",
            val
        );
    }

    #[test]
    fn test_density_correction_increases_decay_rate() {
        let service = make_service();
        let sma = RE_EARTH + 400.0;

        let normal_decay = service.compute_orbit_decay_rate(sma, 0.001, None, None);
        let corrected_decay = service.compute_orbit_decay_rate(sma, 0.001, None, Some(3.0));

        let ratio = corrected_decay.abs() / normal_decay.abs();
        assert!(
            (ratio - 3.0).abs() < 0.1,
            "3x density correction should produce ~3x decay rate, got ratio {}",
            ratio
        );
    }

    #[test]
    fn test_density_correction_reduces_reentry_time() {
        let service = make_service();
        let sma = RE_EARTH + 400.0;

        let normal_decay = service.compute_orbit_decay_rate(sma, 0.001, None, None);
        let normal_days = service.predict_days_to_reentry(sma, 0.001, normal_decay, 1.0);

        let corrected_decay = service.compute_orbit_decay_rate(sma, 0.001, None, Some(3.0));
        let corrected_days = service.predict_days_to_reentry(sma, 0.001, corrected_decay, 3.0);

        assert!(
            corrected_days < normal_days,
            "Higher density correction should reduce reentry time: corrected={} vs normal={}",
            corrected_days,
            normal_days
        );
    }

    #[test]
    fn test_generate_report_with_density_correction() {
        let service = make_service();
        let telemetry = make_telemetry(1, 400.0, 5.0, 0.0);
        let tle = make_tle(1, 400.0);

        let normal_report = service.generate_report(&telemetry, &tle, None, None);
        let corrected_report = service.generate_report(&telemetry, &tle, None, Some(2.0));

        assert!(
            corrected_report.orbit_decay_rate_km_day.abs() > normal_report.orbit_decay_rate_km_day.abs(),
            "2x density correction should increase decay rate"
        );
        assert!(
            corrected_report.days_to_reentry < normal_report.days_to_reentry,
            "2x density correction should reduce days to reentry"
        );
    }

    #[tokio::test]
    async fn test_update_density_correction() {
        let service = make_service();

        let prev = make_telemetry(1, 400.0, 5.0, 0.0);
        let curr_sma = prev.semi_major_axis - 0.5;
        let mut curr = prev.clone();
        curr.semi_major_axis = curr_sma;

        service.update_density_correction(&prev, &curr, 1.0).await;

        let factor = service.get_density_correction_factor();
        let val = *factor.read().await;
        assert!(
            val > 1.0,
            "Density correction factor should increase when observed decay exceeds predicted, got {}",
            val
        );
    }

    #[tokio::test]
    async fn test_update_density_correction_no_decay() {
        let service = make_service();

        let prev = make_telemetry(1, 400.0, 5.0, 0.0);
        let curr = prev.clone();

        service.update_density_correction(&prev, &curr, 1.0).await;

        let factor = service.get_density_correction_factor();
        let val = *factor.read().await;
        assert!(
            (val - 1.0).abs() < 1e-10,
            "No observed decay should leave correction factor at 1.0, got {}",
            val
        );
    }

    #[tokio::test]
    async fn test_update_density_correction_clamped() {
        let service = make_service();

        let factor = service.get_density_correction_factor();
        {
            let mut f = factor.write().await;
            *f = 9.5;
        }

        let prev = make_telemetry(1, 400.0, 5.0, 0.0);
        let mut curr = prev.clone();
        curr.semi_major_axis = prev.semi_major_axis - 50.0;

        service.update_density_correction(&prev, &curr, 0.001).await;

        let val = *factor.read().await;
        assert!(
            val <= 10.0,
            "Density correction factor should be clamped to 10.0, got {}",
            val
        );
    }

    #[tokio::test]
    async fn test_update_density_correction_zero_interval() {
        let service = make_service();

        let prev = make_telemetry(1, 400.0, 5.0, 0.0);
        let mut curr = prev.clone();
        curr.semi_major_axis = prev.semi_major_axis - 1.0;

        service.update_density_correction(&prev, &curr, 0.0).await;

        let factor = service.get_density_correction_factor();
        let val = *factor.read().await;
        assert!(
            (val - 1.0).abs() < 1e-10,
            "Zero time interval should leave correction factor at 1.0, got {}",
            val
        );
    }
}
