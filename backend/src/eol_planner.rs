use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

use chrono::{Duration, Utc};
use uuid::Uuid;

use crate::clickhouse_client::ClickHouseClient;
use crate::collision_predictor::Sgp4Propagator;
use crate::config::{AppConfig, EolConfig, AtmosphereConfig, OptimizerConfig};
use crate::models::{EolReport, TelemetryData, TleData};

const RE_EARTH: f64 = 6378.137;
const MU_EARTH: f64 = 398600.4418;

#[derive(Debug, Clone, serde::Serialize)]
pub struct GroundTrackPoint {
    pub time_offset_days: f64,
    pub latitude: f64,
    pub longitude: f64,
    pub altitude_km: f64,
}

pub struct EolPlanner {
    config: EolConfig,
    atmosphere: AtmosphereConfig,
    optimizer: OptimizerConfig,
    propagator: Sgp4Propagator,
    solar_storm_service: Arc<crate::space_weather_responder::SpaceWeatherResponder>,
    density_correction_factor: Arc<RwLock<f64>>,
}

impl EolPlanner {
    pub fn new(config: &AppConfig, solar_storm_service: Arc<crate::space_weather_responder::SpaceWeatherResponder>) -> Self {
        let propagator = Sgp4Propagator::new(&config.sgp4);
        Self {
            config: config.eol.clone(),
            atmosphere: config.atmosphere.clone(),
            optimizer: config.optimizer.clone(),
            propagator,
            solar_storm_service,
            density_correction_factor: Arc::new(RwLock::new(1.0)),
        }
    }

    pub fn get_density_correction_factor(&self) -> Arc<RwLock<f64>> {
        Arc::clone(&self.density_correction_factor)
    }

    pub async fn update_density_correction(
        &self,
        telemetry_prev: &TelemetryData,
        telemetry_curr: &TelemetryData,
        time_interval_days: f64,
    ) {
        if time_interval_days <= 0.0 {
            return;
        }

        let observed_decay = (telemetry_prev.semi_major_axis - telemetry_curr.semi_major_axis)
            / time_interval_days;

        if observed_decay <= 0.0 {
            return;
        }

        let predicted_decay = self
            .compute_orbit_decay_rate(telemetry_curr.semi_major_axis, telemetry_curr.eccentricity, None, None)
            .abs();

        if predicted_decay <= 1e-12 {
            return;
        }

        let correction = observed_decay / predicted_decay;

        let mut factor = self.density_correction_factor.write().await;
        let new_factor = 0.7 * *factor + 0.3 * correction;
        *factor = new_factor.clamp(0.1, 10.0);
    }

    pub fn generate_report(&self, telemetry: &TelemetryData, tle: &TleData, drag_multiplier: Option<f64>, density_correction: Option<f64>) -> EolReport {
        let current_altitude = telemetry.semi_major_axis - RE_EARTH;
        let dc = density_correction.unwrap_or(1.0);
        let decay_rate = self.compute_orbit_decay_rate(telemetry.semi_major_axis, telemetry.eccentricity, drag_multiplier, density_correction);
        let days_to_reentry = self.predict_days_to_reentry(
            telemetry.semi_major_axis,
            telemetry.eccentricity,
            decay_rate,
            dc,
        );

        let predicted_reentry_date = Utc::now() + Duration::days(days_to_reentry as i64);

        let (landing_lat, landing_lon, uncertainty) =
            self.predict_landing_zone(tle, days_to_reentry);

        let deorbit_dv = self.compute_deorbit_dv(telemetry.semi_major_axis);
        let deorbit_fuel = self.compute_deorbit_fuel(deorbit_dv);
        let deorbit_feasible = telemetry.propellant_remaining >= deorbit_fuel;

        let disposal_status = if telemetry.propellant_remaining <= self.config.propellant_threshold_pct {
            if deorbit_feasible {
                "controlled_deorbit_required".to_string()
            } else {
                "uncontrolled_reentry_risk".to_string()
            }
        } else if days_to_reentry < 365.0 {
            "monitoring".to_string()
        } else {
            "nominal".to_string()
        };

        EolReport {
            report_id: Uuid::new_v4(),
            satellite_id: telemetry.satellite_id,
            timestamp: Utc::now(),
            propellant_remaining: telemetry.propellant_remaining,
            predicted_reentry_date,
            predicted_landing_latitude: landing_lat,
            predicted_landing_longitude: landing_lon,
            landing_uncertainty_km: uncertainty,
            deorbit_dv_required: deorbit_dv,
            deorbit_fuel_required: deorbit_fuel,
            deorbit_feasible,
            current_sma: telemetry.semi_major_axis,
            orbit_decay_rate_km_day: decay_rate,
            days_to_reentry,
            disposal_status,
        }
    }

    pub fn predict_days_to_reentry(
        &self,
        initial_sma: f64,
        eccentricity: f64,
        initial_decay_rate: f64,
        density_correction: f64,
    ) -> f64 {
        let reentry_alt = self.config.reentry_altitude_km;
        let reentry_sma = RE_EARTH + reentry_alt;

        if initial_sma <= reentry_sma {
            return 0.0;
        }

        if initial_decay_rate.abs() < 1e-10 {
            return 99999.0;
        }

        let mut sma = initial_sma;
        let mut total_days = 0.0;
        let step = self.config.decay_model_step_days;
        let max_days = 36500.0;

        while sma > reentry_sma && total_days < max_days {
            let alt = sma - RE_EARTH;
            let rho = self.atmospheric_density(alt) * density_correction;
            let v_approx = (MU_EARTH / sma).sqrt();
            let period_s = 2.0 * std::f64::consts::PI * (sma.powi(3) / MU_EARTH).sqrt();
            let n_orbits = 86400.0 / period_s;
            let beta = (1.0 - eccentricity * eccentricity).sqrt();
            let a_drag = 0.5 * rho * v_approx * v_approx * self.atmosphere.cd * self.atmosphere.area_mass_ratio;
            let daily_decay = 2.0 * sma * sma * a_drag / (MU_EARTH * beta) * n_orbits;

            sma -= daily_decay * step;
            total_days += step;

            if daily_decay.abs() < 1e-12 && sma > reentry_sma {
                let remaining_alt = sma - reentry_sma;
                let avg_decay = (initial_decay_rate.abs() + daily_decay.abs()) / 2.0;
                if avg_decay < 1e-12 {
                    return 99999.0;
                }
                total_days += remaining_alt / avg_decay;
                break;
            }
        }

        total_days.min(max_days)
    }

    pub(crate) fn compute_orbit_decay_rate(&self, sma: f64, eccentricity: f64, drag_multiplier: Option<f64>, density_correction: Option<f64>) -> f64 {
        let alt = sma - RE_EARTH;
        let dc = density_correction.unwrap_or(1.0);
        let rho = self.atmospheric_density(alt) * dc;
        let v_approx = (MU_EARTH / sma).sqrt();
        let period_s = 2.0 * std::f64::consts::PI * (sma.powi(3) / MU_EARTH).sqrt();
        let n_orbits = 86400.0 / period_s;
        let beta = (1.0 - eccentricity * eccentricity).sqrt();
        let a_drag = 0.5 * rho * v_approx * v_approx * self.atmosphere.cd * self.atmosphere.area_mass_ratio;
        let mut rate = -2.0 * sma * sma * a_drag / (MU_EARTH * beta) * n_orbits;
        if let Some(m) = drag_multiplier {
            rate *= m;
        }
        rate
    }

    pub(crate) fn atmospheric_density(&self, altitude_km: f64) -> f64 {
        if altitude_km < 0.0 {
            return self.atmosphere.rho0;
        }
        self.atmosphere.rho0
            * (-(altitude_km - self.atmosphere.h_ref) / self.atmosphere.scale_height).exp()
    }

    pub(crate) fn compute_deorbit_dv(&self, sma: f64) -> f64 {
        let target_alt = self.config.deorbit_target_altitude_km;
        let target_sma = RE_EARTH + target_alt;
        let da = target_sma - sma;

        if da >= 0.0 {
            return 0.0;
        }

        let v_circ = (MU_EARTH / sma).sqrt();
        2.0 * v_circ * (1.0 - (2.0 * target_sma / (sma + target_sma)).sqrt()).abs() * 1000.0
    }

    pub(crate) fn compute_deorbit_fuel(&self, deorbit_dv: f64) -> f64 {
        if deorbit_dv <= 0.0 {
            return 0.0;
        }
        let dv_km_s = deorbit_dv / 1000.0;
        self.optimizer.dry_mass_kg
            * (1.0 - (1.0 - dv_km_s / (self.optimizer.isp_seconds * self.optimizer.g0_km_s2)).exp())
    }

    pub(crate) fn predict_landing_zone(
        &self,
        tle: &TleData,
        days_to_reentry: f64,
    ) -> (f64, f64, f64) {
        if days_to_reentry > 36500.0 {
            return (0.0, 0.0, self.config.landing_uncertainty_base_km);
        }

        let minutes_to_reentry = days_to_reentry * 1440.0;
        let state = self.propagator.propagate(tle, minutes_to_reentry);

        let r = (state.position_x * state.position_x
            + state.position_y * state.position_y
            + state.position_z * state.position_z)
        .sqrt();

        let lat = (state.position_z / r).asin().to_degrees();
        let lon = state.position_y.atan2(state.position_x).to_degrees();

        let uncertainty = self.config.landing_uncertainty_base_km
            * (1.0 + days_to_reentry / 365.0);

        (lat, lon, uncertainty)
    }

    pub fn generate_deorbit_maneuver_sequence(
        &self,
        telemetry: &TelemetryData,
        report: &EolReport,
    ) -> Vec<DeorbitManeuverStep> {
        let mut steps = Vec::new();
        let target_alt = self.config.deorbit_target_altitude_km;
        let current_alt = telemetry.semi_major_axis - RE_EARTH;

        if current_alt <= target_alt {
            steps.push(DeorbitManeuverStep {
                step_number: 1,
                description: "Already at or below target altitude".to_string(),
                delta_v_m_s: 0.0,
                fuel_cost_kg: 0.0,
                target_sma: telemetry.semi_major_axis,
                wait_days: 0.0,
            });
            return steps;
        }

        let burn_fraction = 0.6;
        let first_dv = report.deorbit_dv_required * burn_fraction;
        let first_fuel = self.compute_deorbit_fuel(first_dv);
        let intermediate_sma = RE_EARTH + target_alt + (current_alt - target_alt) * 0.3;

        steps.push(DeorbitManeuverStep {
            step_number: 1,
            description: "Initial deorbit burn to lower perigee".to_string(),
            delta_v_m_s: first_dv,
            fuel_cost_kg: first_fuel,
            target_sma: intermediate_sma,
            wait_days: 0.0,
        });

        let coast_days = if report.orbit_decay_rate_km_day.abs() > 1e-6 {
            let alt_drop = (intermediate_sma - RE_EARTH) - (target_alt + 20.0);
            if alt_drop > 0.0 {
                alt_drop / report.orbit_decay_rate_km_day.abs()
            } else {
                5.0
            }
        } else {
            30.0
        };

        steps.push(DeorbitManeuverStep {
            step_number: 2,
            description: format!("Coast phase - natural decay for {:.0} days", coast_days),
            delta_v_m_s: 0.0,
            fuel_cost_kg: 0.0,
            target_sma: RE_EARTH + target_alt + 20.0,
            wait_days: coast_days,
        });

        let second_dv = report.deorbit_dv_required * (1.0 - burn_fraction);
        let second_fuel = self.compute_deorbit_fuel(second_dv);

        steps.push(DeorbitManeuverStep {
            step_number: 3,
            description: "Final deorbit burn to target altitude".to_string(),
            delta_v_m_s: second_dv,
            fuel_cost_kg: second_fuel,
            target_sma: RE_EARTH + target_alt,
            wait_days: 0.0,
        });

        steps.push(DeorbitManeuverStep {
            step_number: 4,
            description: "Atmospheric reentry and disposal".to_string(),
            delta_v_m_s: 0.0,
            fuel_cost_kg: 0.0,
            target_sma: RE_EARTH + self.config.reentry_altitude_km,
            wait_days: if report.orbit_decay_rate_km_day.abs() > 1e-6 {
                (target_alt - self.config.reentry_altitude_km) / report.orbit_decay_rate_km_day.abs()
            } else {
                30.0
            },
        });

        steps
    }

    pub fn predict_ground_track(&self, tle: &TleData, days_to_reentry: f64, num_points: usize) -> Vec<GroundTrackPoint> {
        if num_points == 0 || days_to_reentry <= 0.0 {
            return Vec::new();
        }

        let minutes_to_reentry = days_to_reentry * 1440.0;
        let step_min = minutes_to_reentry / num_points as f64;
        let mut points = Vec::with_capacity(num_points);

        for i in 0..num_points {
            let t_min = step_min * (i as f64 + 1.0);
            let state = self.propagator.propagate(tle, t_min);

            let r = (state.position_x * state.position_x
                + state.position_y * state.position_y
                + state.position_z * state.position_z)
            .sqrt();

            let lat = (state.position_z / r).asin().to_degrees();
            let lon = state.position_y.atan2(state.position_x).to_degrees();
            let alt = r - RE_EARTH;

            points.push(GroundTrackPoint {
                time_offset_days: t_min / 1440.0,
                latitude: lat,
                longitude: lon,
                altitude_km: alt,
            });
        }

        points
    }

    pub async fn run_periodic_reporting(
        &self,
        interval_hours: u64,
        telemetry_map: Arc<RwLock<HashMap<u16, TelemetryData>>>,
        tle_cache: Arc<RwLock<HashMap<u16, TleData>>>,
        clickhouse: ClickHouseClient,
        solar_storm: Arc<crate::space_weather_responder::SpaceWeatherResponder>,
    ) {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(interval_hours * 3600)).await;

            let tel = telemetry_map.read().await;
            let tle = tle_cache.read().await;
            let drag_mult = *solar_storm.get_drag_multiplier().read().await;
            let density_corr = *self.density_correction_factor.read().await;

            let mut report_count = 0usize;
            for (id, telemetry) in tel.iter() {
                if telemetry.propellant_remaining > self.config.propellant_threshold_pct {
                    continue;
                }

                if let Some(tle_data) = tle.get(id) {
                    let report = self.generate_report(telemetry, tle_data, Some(drag_mult), Some(density_corr));
                    if let Err(e) = clickhouse.insert_eol_report(&report).await {
                        tracing::debug!("Failed to insert EOL report for sat {}: {}", id, e);
                    }
                    report_count += 1;
                }
            }

            tracing::info!("Periodic EOL reporting: generated {} reports", report_count);
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DeorbitManeuverStep {
    pub step_number: u32,
    pub description: String,
    pub delta_v_m_s: f64,
    pub fuel_cost_kg: f64,
    pub target_sma: f64,
    pub wait_days: f64,
}
