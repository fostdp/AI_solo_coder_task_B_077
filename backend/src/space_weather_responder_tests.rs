use std::collections::HashMap;
use std::sync::Arc;

use crate::config::AppConfig;
use crate::models::{SolarStormEvent, TelemetryData};
use crate::space_weather_responder::{AttitudeCommand, SolarStormForecast, SpaceWeatherResponder};

use chrono::Utc;
use tokio::sync::RwLock;

const RE_EARTH: f64 = 6378.137;
const MU_EARTH: f64 = 398600.4418;

fn make_test_config() -> AppConfig {
    toml::from_str(include_str!("../../config.toml")).unwrap()
}

fn make_service() -> SpaceWeatherResponder {
    SpaceWeatherResponder::new(&make_test_config())
}

fn make_telemetry(satellite_id: u16, altitude_km: f64) -> TelemetryData {
    let sma = RE_EARTH + altitude_km;
    let v_circ = (MU_EARTH / sma).sqrt();
    TelemetryData {
        satellite_id,
        sequence_number: 1,
        timestamp: Utc::now(),
        semi_major_axis: sma,
        eccentricity: 0.001,
        inclination: 97.6,
        raan: 0.0,
        arg_perigee: 0.0,
        true_anomaly: 0.0,
        quat_w: 1.0,
        quat_x: 0.0,
        quat_y: 0.0,
        quat_z: 0.0,
        propellant_remaining: 50.0,
        position_x: sma,
        position_y: 0.0,
        position_z: 0.0,
        velocity_x: 0.0,
        velocity_y: v_circ,
        velocity_z: 0.0,
    }
}

fn make_forecast(kp: f64, duration_hours: f64) -> SolarStormForecast {
    SolarStormForecast {
        kp_index: kp,
        f107_flux: 150.0,
        proton_flux: 10.0,
        electron_flux: 1000.0,
        arrival_time: Utc::now(),
        duration_hours,
    }
}

fn make_forecast_with_arrival(kp: f64, duration_hours: f64, arrival_time: chrono::DateTime<Utc>) -> SolarStormForecast {
    SolarStormForecast {
        kp_index: kp,
        f107_flux: 150.0,
        proton_flux: 10.0,
        electron_flux: 1000.0,
        arrival_time,
        duration_hours,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classify_storm_quiet() {
        let service = make_service();
        let class = service.classify_storm(2.0);
        assert_eq!(class, "A", "Kp=2 should be class A (quiet)");
    }

    #[test]
    fn test_classify_storm_minor() {
        let service = make_service();
        let class = service.classify_storm(5.5);
        assert_eq!(class, "C", "Kp=5.5 should be class C (minor)");
    }

    #[test]
    fn test_classify_storm_major() {
        let service = make_service();
        let class = service.classify_storm(7.5);
        assert_eq!(class, "M", "Kp=7.5 should be class M (major)");
    }

    #[test]
    fn test_classify_storm_severe() {
        let service = make_service();
        let class = service.classify_storm(9.0);
        assert_eq!(class, "X", "Kp=9 should be class X (severe)");
    }

    #[test]
    fn test_classify_storm_boundary_minor() {
        let service = make_service();
        let config = make_test_config();
        let class = service.classify_storm(config.solar_storm.kp_threshold_minor);
        assert_eq!(class, "C", "Kp at minor threshold should be class C");
    }

    #[test]
    fn test_classify_storm_boundary_major() {
        let service = make_service();
        let config = make_test_config();
        let class = service.classify_storm(config.solar_storm.kp_threshold_major);
        assert_eq!(class, "M", "Kp at major threshold should be class M");
    }

    #[test]
    fn test_classify_storm_boundary_severe() {
        let service = make_service();
        let config = make_test_config();
        let class = service.classify_storm(config.solar_storm.kp_threshold_severe);
        assert_eq!(class, "X", "Kp at severe threshold should be class X");
    }

    #[test]
    fn test_drag_multiplier_quiet() {
        let service = make_service();
        let mult = service.compute_drag_multiplier(2.0);
        assert_eq!(mult, 1.0, "Quiet conditions should have drag multiplier 1.0");
    }

    #[test]
    fn test_drag_multiplier_minor() {
        let service = make_service();
        let config = make_test_config();
        let mult = service.compute_drag_multiplier(5.5);
        let expected = config.solar_storm.default_drag_multiplier * 0.5;
        assert!(
            (mult - expected).abs() < 0.01,
            "Minor storm drag should be 0.5 * default, got {} expected {}",
            mult, expected
        );
    }

    #[test]
    fn test_drag_multiplier_major() {
        let service = make_service();
        let config = make_test_config();
        let mult = service.compute_drag_multiplier(7.5);
        let expected = config.solar_storm.default_drag_multiplier;
        assert!(
            (mult - expected).abs() < 0.01,
            "Major storm drag should be default, got {} expected {}",
            mult, expected
        );
    }

    #[test]
    fn test_drag_multiplier_severe() {
        let service = make_service();
        let config = make_test_config();
        let mult = service.compute_drag_multiplier(9.5);
        let expected = config.solar_storm.default_drag_multiplier * 2.0;
        assert!(
            (mult - expected).abs() < 0.01,
            "Severe storm drag should be 2 * default, got {} expected {}",
            mult, expected
        );
    }

    #[test]
    fn test_drag_multiplier_monotonic() {
        let service = make_service();
        let drag_quiet = service.compute_drag_multiplier(2.0);
        let drag_minor = service.compute_drag_multiplier(5.5);
        let drag_major = service.compute_drag_multiplier(7.5);
        let drag_severe = service.compute_drag_multiplier(9.5);

        assert!(
            drag_quiet <= drag_minor && drag_minor <= drag_major && drag_major <= drag_severe,
            "Drag multiplier should increase with Kp: {} <= {} <= {} <= {}",
            drag_quiet, drag_minor, drag_major, drag_severe
        );
    }

    #[test]
    fn test_uncertainty_scale_quiet() {
        let service = make_service();
        let scale = service.compute_uncertainty_scale(2.0);
        assert_eq!(scale, 1.0, "Quiet conditions should have uncertainty scale 1.0");
    }

    #[test]
    fn test_uncertainty_scale_minor() {
        let service = make_service();
        let config = make_test_config();
        let scale = service.compute_uncertainty_scale(5.5);
        let expected = config.solar_storm.default_uncertainty_scale * 0.5;
        assert!(
            (scale - expected).abs() < 0.01,
            "Minor storm uncertainty should be 0.5 * default, got {} expected {}",
            scale, expected
        );
    }

    #[test]
    fn test_uncertainty_scale_major() {
        let service = make_service();
        let config = make_test_config();
        let scale = service.compute_uncertainty_scale(7.5);
        let expected = config.solar_storm.default_uncertainty_scale;
        assert!(
            (scale - expected).abs() < 0.01,
            "Major storm uncertainty should be default, got {} expected {}",
            scale, expected
        );
    }

    #[test]
    fn test_uncertainty_scale_severe() {
        let service = make_service();
        let config = make_test_config();
        let scale = service.compute_uncertainty_scale(9.5);
        let expected = config.solar_storm.default_uncertainty_scale * 2.0;
        assert!(
            (scale - expected).abs() < 0.01,
            "Severe storm uncertainty should be 2 * default, got {} expected {}",
            scale, expected
        );
    }

    #[test]
    fn test_uncertainty_scale_monotonic() {
        let service = make_service();
        let s_quiet = service.compute_uncertainty_scale(2.0);
        let s_minor = service.compute_uncertainty_scale(5.5);
        let s_major = service.compute_uncertainty_scale(7.5);
        let s_severe = service.compute_uncertainty_scale(9.5);

        assert!(
            s_quiet <= s_minor && s_minor <= s_major && s_major <= s_severe,
            "Uncertainty scale should increase with Kp: {} <= {} <= {} <= {}",
            s_quiet, s_minor, s_major, s_severe
        );
    }

    #[tokio::test]
    async fn test_process_forecast_updates_shared_state() {
        let service = Arc::new(make_service());
        let forecast = make_forecast(8.0, 24.0);

        service.process_forecast(forecast).await;

        let scale = *service.get_uncertainty_scale().read().await;
        assert!(
            scale > 1.0,
            "Uncertainty scale should be > 1.0 after major storm, got {}",
            scale
        );

        let drag = *service.get_drag_multiplier().read().await;
        assert!(
            drag > 1.0,
            "Drag multiplier should be > 1.0 after major storm, got {}",
            drag
        );

        let safe_mode = *service.get_attitude_safe_mode().read().await;
        assert!(
            safe_mode,
            "Safe mode should be enabled for Kp=8.0 (>= attitude_safe_mode_kp=7.0)"
        );
    }

    #[tokio::test]
    async fn test_process_forecast_minor_no_safe_mode() {
        let service = Arc::new(make_service());
        let forecast = make_forecast(5.5, 12.0);

        service.process_forecast(forecast).await;

        let safe_mode = *service.get_attitude_safe_mode().read().await;
        assert!(
            !safe_mode,
            "Safe mode should NOT be enabled for Kp=5.5 (< attitude_safe_mode_kp=7.0)"
        );
    }

    #[tokio::test]
    async fn test_get_uncertainty_adjusted_sigma() {
        let service = Arc::new(make_service());

        let (s1, s2, s3) = service.get_uncertainty_adjusted_sigma().await;
        assert!(
            (s1 - 100.0).abs() < 0.01 && (s2 - 10.0).abs() < 0.01 && (s3 - 10.0).abs() < 0.01,
            "Default sigma should be (100, 10, 10), got ({}, {}, {})",
            s1, s2, s3
        );

        let forecast = make_forecast(8.0, 24.0);
        service.process_forecast(forecast).await;

        let (s1, s2, s3) = service.get_uncertainty_adjusted_sigma().await;
        assert!(
            s1 > 100.0 && s2 > 10.0 && s3 > 10.0,
            "Storm-adjusted sigma should be larger: ({}, {}, {})",
            s1, s2, s3
        );
    }

    #[tokio::test]
    async fn test_attitude_commands_no_storm() {
        let service = Arc::new(make_service());
        let mut telemetry_map = HashMap::new();
        telemetry_map.insert(1, make_telemetry(1, 550.0));

        let commands = service.generate_attitude_commands(&telemetry_map).await;

        assert!(
            commands.is_empty(),
            "No storm should produce no attitude commands"
        );
    }

    #[tokio::test]
    async fn test_attitude_commands_during_safe_mode() {
        let service = Arc::new(make_service());

        let forecast = make_forecast(8.0, 24.0);
        service.process_forecast(forecast).await;

        let mut telemetry_map = HashMap::new();
        telemetry_map.insert(1, make_telemetry(1, 550.0));
        telemetry_map.insert(2, make_telemetry(2, 550.0));

        service.update_affected_satellites(&telemetry_map).await;

        let commands = service.generate_attitude_commands(&telemetry_map).await;

        assert!(
            !commands.is_empty(),
            "Should produce attitude commands during safe mode storm"
        );

        for cmd in &commands {
            assert_eq!(cmd.command, "enter_safe_mode");
            assert!(cmd.safe_mode);
            assert!(
                cmd.reason.contains("solar_storm_kp"),
                "Reason should mention solar storm Kp, got: {}",
                cmd.reason
            );
        }
    }

    #[tokio::test]
    async fn test_attitude_commands_minor_storm_no_safe_mode() {
        let service = Arc::new(make_service());

        let forecast = make_forecast(5.5, 12.0);
        service.process_forecast(forecast).await;

        let mut telemetry_map = HashMap::new();
        telemetry_map.insert(1, make_telemetry(1, 550.0));

        let commands = service.generate_attitude_commands(&telemetry_map).await;

        assert!(
            commands.is_empty(),
            "Minor storm (Kp=5.5) should not produce safe mode commands"
        );
    }

    #[tokio::test]
    async fn test_affected_satellites_severe_all_affected() {
        let service = Arc::new(make_service());

        let forecast = make_forecast(9.5, 24.0);
        service.process_forecast(forecast).await;

        let mut telemetry_map = HashMap::new();
        telemetry_map.insert(1, make_telemetry(1, 550.0));
        telemetry_map.insert(2, make_telemetry(2, 400.0));
        telemetry_map.insert(3, make_telemetry(3, 800.0));

        service.update_affected_satellites(&telemetry_map).await;

        let affected = service.get_affected_satellites().read().await;
        assert_eq!(
            affected.len(),
            3,
            "Severe storm (Kp=9.5) should affect ALL satellites"
        );
    }

    #[tokio::test]
    async fn test_affected_satellites_major_low_altitude() {
        let service = Arc::new(make_service());

        let forecast = make_forecast(7.5, 24.0);
        service.process_forecast(forecast).await;

        let mut telemetry_map = HashMap::new();
        telemetry_map.insert(1, make_telemetry(1, 550.0));
        telemetry_map.insert(2, make_telemetry(2, 400.0));
        telemetry_map.insert(3, make_telemetry(3, 650.0));

        service.update_affected_satellites(&telemetry_map).await;

        let affected = service.get_affected_satellites().read().await;
        assert!(
            affected.contains(&1),
            "550km satellite should be affected by major storm (< 600km threshold)"
        );
        assert!(
            affected.contains(&2),
            "400km satellite should be affected by major storm"
        );
        assert!(
            !affected.contains(&3),
            "650km satellite should NOT be affected by major storm (>= 600km threshold)"
        );
    }

    #[tokio::test]
    async fn test_affected_satellites_minor_very_low() {
        let service = Arc::new(make_service());

        let forecast = make_forecast(5.5, 12.0);
        service.process_forecast(forecast).await;

        let mut telemetry_map = HashMap::new();
        telemetry_map.insert(1, make_telemetry(1, 450.0));
        telemetry_map.insert(2, make_telemetry(2, 550.0));

        service.update_affected_satellites(&telemetry_map).await;

        let affected = service.get_affected_satellites().read().await;
        assert!(
            affected.contains(&1),
            "450km satellite should be affected by minor storm (< 500km threshold)"
        );
        assert!(
            !affected.contains(&2),
            "550km satellite should NOT be affected by minor storm (>= 500km threshold)"
        );
    }

    #[tokio::test]
    async fn test_storm_expiry_resets_state() {
        let service = Arc::new(make_service());

        let past_timestamp = Utc::now() - chrono::Duration::hours(48);
        let event = SolarStormEvent {
            event_id: uuid::Uuid::new_v4(),
            timestamp: past_timestamp,
            storm_class: "M".to_string(),
            kp_index: 8.0,
            f107_flux: 200.0,
            proton_flux: 50.0,
            electron_flux: 5000.0,
            arrival_time: past_timestamp,
            duration_hours: 1.0,
            drag_multiplier: 5.0,
            uncertainty_scale: 3.0,
            attitude_safe_mode: true,
            status: "active".to_string(),
        };

        {
            let mut current = service.get_current_storm().write().await;
            *current = Some(event);
        }
        {
            let mut scale = service.get_uncertainty_scale().write().await;
            *scale = 3.0;
        }
        {
            let mut drag = service.get_drag_multiplier().write().await;
            *drag = 5.0;
        }
        {
            let mut safe = service.get_attitude_safe_mode().write().await;
            *safe = true;
        }
        {
            let mut affected = service.get_affected_satellites().write().await;
            affected.push(1);
        }

        service.check_storm_expiry().await;

        let scale = *service.get_uncertainty_scale().read().await;
        assert_eq!(scale, 1.0, "Expired storm should reset uncertainty to 1.0");

        let drag = *service.get_drag_multiplier().read().await;
        assert_eq!(drag, 1.0, "Expired storm should reset drag to 1.0");

        let safe = *service.get_attitude_safe_mode().read().await;
        assert!(!safe, "Expired storm should disable safe mode");

        let affected = service.get_affected_satellites().read().await;
        assert!(affected.is_empty(), "Expired storm should clear affected satellites");

        let current = service.get_current_storm().read().await;
        assert_eq!(
            current.as_ref().unwrap().status,
            "expired",
            "Storm status should be expired"
        );
    }

    #[tokio::test]
    async fn test_get_status_no_storm() {
        let service = make_service();

        let status = service.get_status().await;

        assert!(
            status.active_storm.is_none(),
            "No storm should have None active_storm"
        );
        assert_eq!(status.uncertainty_scale, 1.0);
        assert!(status.affected_satellites.is_empty());
    }

    #[tokio::test]
    async fn test_get_status_with_storm() {
        let service = Arc::new(make_service());
        let forecast = make_forecast(8.0, 24.0);
        service.process_forecast(forecast).await;

        let status = service.get_status().await;

        assert!(status.active_storm.is_some(), "Should have active storm");
        let storm = status.active_storm.unwrap();
        assert_eq!(storm.storm_class, "M");
        assert!((storm.kp_index - 8.0).abs() < 0.01);
        assert!(storm.uncertainty_scale > 1.0);
        assert!(storm.drag_multiplier > 1.0);
    }

    #[tokio::test]
    async fn test_storm_history() {
        let service = Arc::new(make_service());

        let f1 = make_forecast(5.5, 12.0);
        let f2 = make_forecast(8.0, 24.0);
        service.process_forecast(f1).await;
        service.process_forecast(f2).await;

        let history = service.get_storm_history().read().await;
        assert_eq!(history.len(), 2, "Should have 2 storm events in history");
        assert_eq!(history[0].storm_class, "C");
        assert_eq!(history[1].storm_class, "M");
    }

    #[tokio::test]
    async fn test_attitude_command_fields() {
        let service = Arc::new(make_service());

        let forecast = make_forecast(8.0, 24.0);
        service.process_forecast(forecast).await;

        let mut telemetry_map = HashMap::new();
        telemetry_map.insert(1, make_telemetry(1, 550.0));

        service.update_affected_satellites(&telemetry_map).await;

        let commands = service.generate_attitude_commands(&telemetry_map).await;

        if let Some(cmd) = commands.first() {
            assert_eq!(cmd.satellite_id, 1);
            assert_eq!(cmd.command, "enter_safe_mode");
            assert!(cmd.safe_mode);
            assert!(cmd.reason.contains("8"));
        }
    }

    #[tokio::test]
    async fn test_shared_uncertainty_scale_arc() {
        let service = Arc::new(make_service());

        let shared_scale = service.get_uncertainty_scale();

        assert_eq!(
            *shared_scale.read().await,
            1.0,
            "Initial shared scale should be 1.0"
        );

        let forecast = make_forecast(8.0, 24.0);
        service.process_forecast(forecast).await;

        let scale_value = *shared_scale.read().await;
        assert!(
            scale_value > 1.0,
            "Shared scale should be updated after storm: {}",
            scale_value
        );
    }

    #[tokio::test]
    async fn test_pre_alert_triggering() {
        let service = Arc::new(make_service());
        let config = make_test_config();

        let arrival = Utc::now() + chrono::Duration::hours(4);
        let forecast = make_forecast_with_arrival(8.0, 24.0, arrival);

        service.process_forecast(forecast).await;

        let pre_alert = *service.get_pre_alert_active().read().await;
        assert!(pre_alert, "Pre-alert should be active when storm arrives within pre_alert_hours");

        let scale = *service.get_uncertainty_scale().read().await;
        let full_uncertainty = service.compute_uncertainty_scale(8.0);
        let expected_uncertainty = 1.0 + (full_uncertainty - 1.0) * 0.5;
        assert!(
            (scale - expected_uncertainty).abs() < 0.01,
            "Pre-alert uncertainty should be 50% of full storm, got {} expected {}",
            scale, expected_uncertainty
        );

        let drag = *service.get_drag_multiplier().read().await;
        let full_drag = service.compute_drag_multiplier(8.0);
        let expected_drag = 1.0 + (full_drag - 1.0) * 0.5;
        assert!(
            (drag - expected_drag).abs() < 0.01,
            "Pre-alert drag should be 50% of full storm, got {} expected {}",
            drag, expected_drag
        );

        let safe_mode = *service.get_attitude_safe_mode().read().await;
        assert!(!safe_mode, "Safe mode should NOT be active during pre-alert");

        let last_time = service.get_last_forecast_time().read().await;
        assert!(last_time.is_some(), "Last forecast time should be set after processing forecast");
    }

    #[tokio::test]
    async fn test_pre_alert_far_away_storm() {
        let service = Arc::new(make_service());

        let arrival = Utc::now() + chrono::Duration::hours(12);
        let forecast = make_forecast_with_arrival(8.0, 24.0, arrival);

        service.process_forecast(forecast).await;

        let pre_alert = *service.get_pre_alert_active().read().await;
        assert!(!pre_alert, "Pre-alert should NOT be active when storm is beyond pre_alert_hours");

        let scale = *service.get_uncertainty_scale().read().await;
        assert_eq!(scale, 1.0, "Uncertainty scale should remain 1.0 for far-away storm, got {}", scale);

        let drag = *service.get_drag_multiplier().read().await;
        assert_eq!(drag, 1.0, "Drag multiplier should remain 1.0 for far-away storm, got {}", drag);
    }

    #[tokio::test]
    async fn test_stale_forecast_conservative_mode() {
        let service = Arc::new(make_service());
        let config = make_test_config();

        let forecast = make_forecast(8.0, 24.0);
        service.process_forecast(forecast).await;

        {
            let mut last_time = service.get_last_forecast_time().write().await;
            *last_time = Some(Utc::now() - chrono::Duration::seconds(1900));
        }

        service.check_stale_forecast().await;

        let scale = *service.get_uncertainty_scale().read().await;
        assert!(
            (scale - config.solar_storm.conservative_uncertainty_scale).abs() < 0.01,
            "Stale forecast should set conservative uncertainty, got {} expected {}",
            scale, config.solar_storm.conservative_uncertainty_scale
        );

        let drag = *service.get_drag_multiplier().read().await;
        assert!(
            (drag - config.solar_storm.conservative_drag_multiplier).abs() < 0.01,
            "Stale forecast should set conservative drag, got {} expected {}",
            drag, config.solar_storm.conservative_drag_multiplier
        );

        let safe_mode = *service.get_attitude_safe_mode().read().await;
        assert!(!safe_mode, "Stale forecast should NOT enable safe mode");

        let pre_alert = *service.get_pre_alert_active().read().await;
        assert!(!pre_alert, "Stale forecast should clear pre-alert");
    }

    #[tokio::test]
    async fn test_stale_forecast_no_forecast_received() {
        let service = Arc::new(make_service());
        let config = make_test_config();

        service.check_stale_forecast().await;

        let scale = *service.get_uncertainty_scale().read().await;
        assert!(
            (scale - config.solar_storm.conservative_uncertainty_scale).abs() < 0.01,
            "No forecast received should trigger conservative mode, got {} expected {}",
            scale, config.solar_storm.conservative_uncertainty_scale
        );

        let drag = *service.get_drag_multiplier().read().await;
        assert!(
            (drag - config.solar_storm.conservative_drag_multiplier).abs() < 0.01,
            "No forecast received should trigger conservative drag, got {} expected {}",
            drag, config.solar_storm.conservative_drag_multiplier
        );
    }

    #[tokio::test]
    async fn test_prepare_safe_mode_commands() {
        let service = Arc::new(make_service());

        let arrival = Utc::now() + chrono::Duration::hours(3);
        let forecast = make_forecast_with_arrival(8.0, 24.0, arrival);
        service.process_forecast(forecast).await;

        let mut telemetry_map = HashMap::new();
        telemetry_map.insert(1, make_telemetry(1, 550.0));
        telemetry_map.insert(2, make_telemetry(2, 400.0));

        service.update_affected_satellites(&telemetry_map).await;

        let commands = service.generate_attitude_commands(&telemetry_map).await;

        assert!(!commands.is_empty(), "Pre-alert should produce attitude commands");

        for cmd in &commands {
            assert_eq!(
                cmd.command, "prepare_safe_mode",
                "Pre-alert should produce prepare_safe_mode commands, got: {}",
                cmd.command
            );
            assert!(!cmd.safe_mode, "prepare_safe_mode command should have safe_mode=false");
            assert!(
                cmd.reason.contains("solar_storm_pre_alert_kp"),
                "Reason should mention pre-alert, got: {}",
                cmd.reason
            );
        }
    }

    #[tokio::test]
    async fn test_pre_alert_to_full_alert_transition() {
        let service = Arc::new(make_service());

        let past_arrival = Utc::now() - chrono::Duration::hours(1);
        let event = SolarStormEvent {
            event_id: uuid::Uuid::new_v4(),
            timestamp: Utc::now() - chrono::Duration::hours(2),
            storm_class: "M".to_string(),
            kp_index: 8.0,
            f107_flux: 200.0,
            proton_flux: 50.0,
            electron_flux: 5000.0,
            arrival_time: past_arrival,
            duration_hours: 24.0,
            drag_multiplier: 5.0,
            uncertainty_scale: 3.0,
            attitude_safe_mode: true,
            status: "active".to_string(),
        };

        {
            let mut current = service.get_current_storm().write().await;
            *current = Some(event);
        }
        {
            let mut pre_alert = service.get_pre_alert_active().write().await;
            *pre_alert = true;
        }
        {
            let mut safe = service.get_attitude_safe_mode().write().await;
            *safe = false;
        }
        {
            let mut scale = service.get_uncertainty_scale().write().await;
            *scale = 1.0 + (3.0 - 1.0) * 0.5;
        }
        {
            let mut drag = service.get_drag_multiplier().write().await;
            *drag = 1.0 + (5.0 - 1.0) * 0.5;
        }

        service.check_pre_alert().await;

        let pre_alert = *service.get_pre_alert_active().read().await;
        assert!(!pre_alert, "Pre-alert should be cleared after storm arrival");

        let safe_mode = *service.get_attitude_safe_mode().read().await;
        assert!(safe_mode, "Full safe mode should be enabled after storm arrival (Kp=8.0 >= 7.0)");

        let scale = *service.get_uncertainty_scale().read().await;
        let full_uncertainty = service.compute_uncertainty_scale(8.0);
        assert!(
            (scale - full_uncertainty).abs() < 0.01,
            "Uncertainty should be full storm value, got {} expected {}",
            scale, full_uncertainty
        );

        let drag = *service.get_drag_multiplier().read().await;
        let full_drag = service.compute_drag_multiplier(8.0);
        assert!(
            (drag - full_drag).abs() < 0.01,
            "Drag should be full storm value, got {} expected {}",
            drag, full_drag
        );
    }

    #[tokio::test]
    async fn test_check_pre_alert_activates_for_approaching_storm() {
        let service = Arc::new(make_service());

        let arrival = Utc::now() + chrono::Duration::hours(12);
        let event = SolarStormEvent {
            event_id: uuid::Uuid::new_v4(),
            timestamp: Utc::now(),
            storm_class: "M".to_string(),
            kp_index: 8.0,
            f107_flux: 200.0,
            proton_flux: 50.0,
            electron_flux: 5000.0,
            arrival_time: arrival,
            duration_hours: 24.0,
            drag_multiplier: 5.0,
            uncertainty_scale: 3.0,
            attitude_safe_mode: true,
            status: "active".to_string(),
        };

        {
            let mut current = service.get_current_storm().write().await;
            *current = Some(event);
        }
        {
            let mut last_time = service.get_last_forecast_time().write().await;
            *last_time = Some(Utc::now());
        }

        service.check_pre_alert().await;

        let pre_alert = *service.get_pre_alert_active().read().await;
        assert!(!pre_alert, "Pre-alert should NOT activate for storm 12h away (beyond pre_alert_hours=6)");

        {
            let mut current = service.get_current_storm().write().await;
            if let Some(storm) = current.as_mut() {
                storm.arrival_time = Utc::now() + chrono::Duration::hours(3);
            }
        }

        service.check_pre_alert().await;

        let pre_alert = *service.get_pre_alert_active().read().await;
        assert!(pre_alert, "Pre-alert should activate when storm is within pre_alert_hours");
    }

    #[tokio::test]
    async fn test_storm_expiry_clears_pre_alert() {
        let service = Arc::new(make_service());

        let past_timestamp = Utc::now() - chrono::Duration::hours(48);
        let event = SolarStormEvent {
            event_id: uuid::Uuid::new_v4(),
            timestamp: past_timestamp,
            storm_class: "M".to_string(),
            kp_index: 8.0,
            f107_flux: 200.0,
            proton_flux: 50.0,
            electron_flux: 5000.0,
            arrival_time: past_timestamp,
            duration_hours: 1.0,
            drag_multiplier: 5.0,
            uncertainty_scale: 3.0,
            attitude_safe_mode: true,
            status: "active".to_string(),
        };

        {
            let mut current = service.get_current_storm().write().await;
            *current = Some(event);
        }
        {
            let mut pre_alert = service.get_pre_alert_active().write().await;
            *pre_alert = true;
        }

        service.check_storm_expiry().await;

        let pre_alert = *service.get_pre_alert_active().read().await;
        assert!(!pre_alert, "Expired storm should clear pre-alert");
    }
}
