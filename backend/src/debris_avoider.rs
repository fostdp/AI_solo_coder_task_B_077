use std::collections::HashMap;
use std::net::UdpSocket;
use std::sync::Arc;
use tokio::sync::{RwLock, mpsc, oneshot};
use rayon::prelude::*;

use crate::clickhouse_client::ClickHouseClient;
use crate::collision_predictor::{CollisionAnalysis, CollisionProbabilityCalculator, Sgp4Propagator, NumericalPropagator, Sgp4State};
use crate::config::{AppConfig, DebrisConfig};
use crate::models::{DebrisData, TleData, CollisionAlert, OrbitManeuver, TelemetryData};
use crate::orbit_optimizer_service::OptimizerRequest;

use chrono::Utc;
use uuid::Uuid;

const RE_EARTH: f64 = 6378.137;
const MU_EARTH: f64 = 398600.4418;

pub struct DebrisAvoider {
    debris_cache: Arc<RwLock<HashMap<u32, DebrisData>>>,
    config: DebrisConfig,
    propagator: Sgp4Propagator,
    numerical_propagator: NumericalPropagator,
    calculator: CollisionProbabilityCalculator,
}

impl DebrisAvoider {
    pub fn new(config: &AppConfig) -> Self {
        let propagator = Sgp4Propagator::new(&config.sgp4);
        let numerical_propagator = NumericalPropagator::new(&config.sgp4, &config.numerical_propagator);
        let calculator = CollisionProbabilityCalculator::new(
            &config.sgp4,
            &config.collision,
            &config.numerical_propagator,
        );
        Self {
            debris_cache: Arc::new(RwLock::new(HashMap::new())),
            config: config.debris.clone(),
            propagator,
            numerical_propagator,
            calculator,
        }
    }

    pub fn get_debris_cache(&self) -> Arc<RwLock<HashMap<u32, DebrisData>>> {
        self.debris_cache.clone()
    }

    pub async fn receive_debris(&self) -> anyhow::Result<()> {
        let socket = UdpSocket::bind(format!("0.0.0.0:{}", self.config.udp_port))?;
        socket.set_recv_buffer_size(8_388_608)?;
        let mut buf = [0u8; 8192];

        tracing::info!("Debris catalog receiver listening on UDP port {}", self.config.udp_port);

        loop {
            let (len, _addr) = socket.recv_from(&mut buf)?;
            let data = &buf[..len];
            match serde_json::from_slice::<DebrisData>(data) {
                Ok(debris) => {
                    let mut cache = self.debris_cache.write().await;
                    if cache.len() >= self.config.max_debris_objects {
                        if let Some(oldest_key) = cache.keys().next().copied() {
                            cache.remove(&oldest_key);
                        }
                    }
                    cache.insert(debris.debris_id, debris);
                }
                Err(e) => {
                    tracing::debug!("Failed to parse debris data: {}", e);
                }
            }
        }
    }

    pub fn compute_sma_from_mean_motion(mean_motion: f64) -> f64 {
        let n = mean_motion * 2.0 * std::f64::consts::PI / 86400.0;
        (MU_EARTH / (n * n)).cbrt()
    }

    pub async fn coarse_orbit_filter(
        &self,
        satellite_tles: &HashMap<u16, TleData>,
    ) -> Vec<DebrisData> {
        if satellite_tles.is_empty() {
            return Vec::new();
        }

        let sat_smas: Vec<f64> = satellite_tles
            .values()
            .map(|tle| Self::compute_sma_from_mean_motion(tle.mean_motion))
            .collect();

        let sat_incs: Vec<f64> = satellite_tles
            .values()
            .map(|tle| tle.inclination_tle)
            .collect();

        let altitude_filter = self.config.altitude_filter_km;
        let inclination_filter = self.config.inclination_filter_deg;

        let debris_cache = self.debris_cache.read().await;
        let all_debris: Vec<&DebrisData> = debris_cache.values().collect();
        drop(debris_cache);

        all_debris
            .par_iter()
            .filter(|debris| {
                let debris_sma = Self::compute_sma_from_mean_motion(debris.mean_motion);
                let debris_inc = debris.inclination_tle;

                let altitude_ok = sat_smas.iter().any(|&sat_sma| {
                    (debris_sma - sat_sma).abs() <= altitude_filter
                });

                if !altitude_ok {
                    return false;
                }

                sat_incs.iter().any(|&sat_inc| {
                    (debris_inc - sat_inc).abs() <= inclination_filter
                })
            })
            .cloned()
            .collect()
    }

    pub fn debris_to_tle(&self, debris: &DebrisData) -> TleData {
        Self::debris_to_tle_static(debris)
    }

    pub fn debris_to_tle_static(debris: &DebrisData) -> TleData {
        TleData {
            satellite_id: (debris.debris_id as u16) | 0x8000,
            timestamp: debris.timestamp,
            norad_id: debris.norad_id.clone(),
            line1: debris.line1.clone(),
            line2: debris.line2.clone(),
            epoch_year: debris.epoch_year,
            epoch_day: debris.epoch_day,
            mean_motion: debris.mean_motion,
            eccentricity_tle: debris.eccentricity_tle,
            inclination_tle: debris.inclination_tle,
            raan_tle: debris.raan_tle,
            arg_perigee_tle: debris.arg_perigee_tle,
            mean_anomaly_tle: debris.mean_anomaly_tle,
            bstar: debris.bstar,
        }
    }

    pub fn analyze_debris_satellite_pair(
        &self,
        debris_tle: &TleData,
        satellite_tle: &TleData,
        horizon_hours: f64,
    ) -> CollisionAnalysis {
        self.calculator.analyze_pair_dual(
            &self.propagator,
            &self.numerical_propagator,
            debris_tle,
            satellite_tle,
            horizon_hours,
        )
    }

    pub async fn find_high_risk_debris(
        &self,
        satellite_tles: &HashMap<u16, TleData>,
        horizon_hours: f64,
        probability_threshold: f64,
    ) -> Vec<DebrisCollisionRisk> {
        let filtered_debris = self.coarse_orbit_filter(satellite_tles).await;

        tracing::info!(
            "Coarse orbit filter: {} debris passed altitude+inclination gates",
            filtered_debris.len()
        );

        if filtered_debris.is_empty() {
            return Vec::new();
        }

        let sat_tles: Vec<(u16, TleData)> = satellite_tles.iter()
            .map(|(id, tle)| (*id, tle.clone()))
            .collect();

        let sgp4_config = self.propagator.get_config().clone();
        let (num_sgp4_config, num_config) = self.numerical_propagator.get_config();
        let num_config = num_config.clone();
        let num_sgp4 = num_sgp4_config.clone();
        let (calc_sgp4_config, collision_config, calc_num_config) = self.calculator.get_config();
        let collision_config = collision_config.clone();
        let calc_num_config = calc_num_config.clone();
        let calc_sgp4 = calc_sgp4_config.clone();
        let horizon = horizon_hours;
        let threshold = probability_threshold;

        let debris_tles: Vec<(DebrisData, TleData)> = filtered_debris
            .into_iter()
            .map(|d| {
                let tle = self.debris_to_tle(&d);
                (d, tle)
            })
            .collect();

        let results: Vec<Vec<DebrisCollisionRisk>> = debris_tles
            .par_iter()
            .map(|(debris, debris_tle)| {
                let propagator = Sgp4Propagator::new(&sgp4_config);
                let numerical_propagator = NumericalPropagator::new(&num_sgp4, &num_config);
                let calculator = CollisionProbabilityCalculator::new(&calc_sgp4, &collision_config, &calc_num_config);

                let mut local_risks = Vec::new();

                for (sat_id, sat_tle) in &sat_tles {
                    let analysis = calculator.analyze_pair_dual(
                        &propagator,
                        &numerical_propagator,
                        debris_tle,
                        sat_tle,
                        horizon,
                    );

                    if analysis.collision_probability > threshold {
                        local_risks.push(DebrisCollisionRisk {
                            debris_id: debris.debris_id,
                            norad_id: debris.norad_id.clone(),
                            satellite_id: *sat_id,
                            collision_probability: analysis.collision_probability,
                            miss_distance: analysis.tca_result.miss_distance,
                            tca_minutes: analysis.tca_result.tca_minutes,
                            alert_level: analysis.alert_level,
                        });
                    }
                }

                local_risks
            })
            .collect();

        let mut risks: Vec<DebrisCollisionRisk> = results.into_iter().flatten().collect();

        risks.sort_by(|a, b| {
            b.collision_probability
                .partial_cmp(&a.collision_probability)
                .unwrap()
        });

        risks
    }

    pub async fn get_debris_positions(&self) -> Vec<DebrisPosition> {
        let cache = self.debris_cache.read().await;
        let all_debris: Vec<DebrisData> = cache.values().cloned().collect();
        drop(cache);

        let sgp4_config = self.propagator.get_config().clone();

        all_debris
            .par_iter()
            .map(|debris| {
                let propagator = Sgp4Propagator::new(&sgp4_config);
                let tle = Self::debris_to_tle_static(debris);
                let state = propagator.propagate(&tle, 0.0);
                DebrisPosition {
                    debris_id: debris.debris_id,
                    norad_id: debris.norad_id.clone(),
                    position_x: state.position_x,
                    position_y: state.position_y,
                    position_z: state.position_z,
                    object_type: debris.object_type.clone(),
                }
            })
            .collect()
    }

    pub async fn get_debris_orbit_path(&self, debris_id: u32) -> Vec<crate::models::Position3D> {
        let cache = self.debris_cache.read().await;
        if let Some(debris) = cache.get(&debris_id) {
            let tle = self.debris_to_tle(debris);
            let period_min = 1440.0 / tle.mean_motion;
            let step = period_min / 60.0;
            let states = self.propagator.propagate_batch(&tle, 0.0, period_min, step);
            return states
                .iter()
                .map(|s| crate::models::Position3D {
                    x: s.position_x,
                    y: s.position_y,
                    z: s.position_z,
                })
                .collect();
        }
        Vec::new()
    }

    pub async fn run_periodic_scan(
        &self,
        scan_interval_secs: u64,
        satellite_tles: Arc<RwLock<HashMap<u16, TleData>>>,
        satellite_telemetry: Arc<RwLock<HashMap<u16, TelemetryData>>>,
        clickhouse: ClickHouseClient,
        optimizer_tx: mpsc::Sender<OptimizerRequest>,
    ) {
        loop {
            tokio::time::sleep(tokio::time::Duration::from_secs(scan_interval_secs)).await;

            tracing::info!("Starting periodic debris-satellite collision scan");

            let tles = satellite_tles.read().await.clone();
            let risks = self.find_high_risk_debris(&tles, 72.0, self.config.collision_probability_threshold).await;

            tracing::info!("Periodic scan found {} high-risk debris events", risks.len());

            for risk in risks {
                if risk.alert_level >= 2 && self.config.auto_avoidance_enabled {
                    let telemetry_map = satellite_telemetry.read().await;
                    let telemetry = match telemetry_map.get(&risk.satellite_id) {
                        Some(t) => t.clone(),
                        None => {
                            tracing::warn!("No telemetry found for satellite {}", risk.satellite_id);
                            continue;
                        }
                    };
                    drop(telemetry_map);

                    let sat_tle = match tles.get(&risk.satellite_id) {
                        Some(t) => t.clone(),
                        None => {
                            tracing::warn!("No TLE found for satellite {}", risk.satellite_id);
                            continue;
                        }
                    };

                    let debris_cache = self.debris_cache.read().await;
                    let debris = match debris_cache.get(&risk.debris_id) {
                        Some(d) => d.clone(),
                        None => {
                            tracing::warn!("No debris data found for debris {}", risk.debris_id);
                            continue;
                        }
                    };
                    drop(debris_cache);

                    let debris_tle = self.debris_to_tle(&debris);

                    let modified_tle = TleData {
                        satellite_id: sat_tle.satellite_id,
                        timestamp: telemetry.timestamp,
                        norad_id: sat_tle.norad_id.clone(),
                        line1: sat_tle.line1.clone(),
                        line2: sat_tle.line2.clone(),
                        epoch_year: sat_tle.epoch_year,
                        epoch_day: sat_tle.epoch_day,
                        mean_motion: (MU_EARTH / telemetry.semi_major_axis.powi(3)).sqrt() * 86400.0 / (2.0 * std::f64::consts::PI),
                        eccentricity_tle: telemetry.eccentricity,
                        inclination_tle: telemetry.inclination,
                        raan_tle: telemetry.raan,
                        arg_perigee_tle: telemetry.arg_perigee,
                        mean_anomaly_tle: telemetry.true_anomaly,
                        bstar: sat_tle.bstar,
                    };

                    let (reply_tx, reply_rx) = oneshot::channel();
                    let request = OptimizerRequest::AvoidanceManeuver {
                        telemetry: telemetry.clone(),
                        tle1: modified_tle,
                        tle2: debris_tle,
                        reply: reply_tx,
                    };

                    if let Err(e) = optimizer_tx.send(request).await {
                        tracing::error!("Failed to send avoidance maneuver request: {}", e);
                        continue;
                    }

                    let plan = match reply_rx.await {
                        Ok(p) => p,
                        Err(e) => {
                            tracing::error!("Failed to receive avoidance maneuver plan: {}", e);
                            continue;
                        }
                    };

                    tracing::info!(
                        "Avoidance maneuver computed for satellite {} vs debris {}: dv=({:.3}, {:.3}, {:.3}) m/s, fuel={:.3} kg",
                        risk.satellite_id, risk.debris_id, plan.delta_v_x, plan.delta_v_y, plan.delta_v_z, plan.fuel_cost
                    );

                    let tca = Utc::now() + chrono::Duration::minutes(risk.tca_minutes as i64);

                    let alert = CollisionAlert {
                        alert_id: Uuid::new_v4(),
                        timestamp: Utc::now(),
                        satellite_id_1: risk.satellite_id,
                        satellite_id_2: (risk.debris_id as u16) | 0x8000,
                        tca,
                        miss_distance: risk.miss_distance,
                        collision_probability: risk.collision_probability,
                        alert_level: risk.alert_level,
                        status: "active".to_string(),
                        maneuver_planned: true,
                    };

                    if let Err(e) = clickhouse.insert_collision_alert(&alert).await {
                        tracing::error!("Failed to insert collision alert: {}", e);
                    } else {
                        tracing::info!(
                            "Collision alert inserted: sat1={}, sat2={}, level={}",
                            alert.satellite_id_1, alert.satellite_id_2, alert.alert_level
                        );
                    }

                    let maneuver = OrbitManeuver {
                        maneuver_id: Uuid::new_v4(),
                        satellite_id: risk.satellite_id,
                        timestamp: Utc::now(),
                        maneuver_type: "collision_avoidance".to_string(),
                        delta_v_x: plan.delta_v_x,
                        delta_v_y: plan.delta_v_y,
                        delta_v_z: plan.delta_v_z,
                        fuel_cost: plan.fuel_cost,
                        target_semi_major_axis: plan.target_semi_major_axis,
                        target_inclination: telemetry.inclination,
                        executed: false,
                    };

                    if let Err(e) = clickhouse.insert_orbit_maneuver(&maneuver).await {
                        tracing::error!("Failed to insert orbit maneuver: {}", e);
                    } else {
                        tracing::info!(
                            "Orbit maneuver inserted: sat={}, type={}",
                            maneuver.satellite_id, maneuver.maneuver_type
                        );
                    }
                } else if risk.alert_level == 1 {
                    let tca = Utc::now() + chrono::Duration::minutes(risk.tca_minutes as i64);

                    let alert = CollisionAlert {
                        alert_id: Uuid::new_v4(),
                        timestamp: Utc::now(),
                        satellite_id_1: risk.satellite_id,
                        satellite_id_2: (risk.debris_id as u16) | 0x8000,
                        tca,
                        miss_distance: risk.miss_distance,
                        collision_probability: risk.collision_probability,
                        alert_level: risk.alert_level,
                        status: "active".to_string(),
                        maneuver_planned: false,
                    };

                    if let Err(e) = clickhouse.insert_collision_alert(&alert).await {
                        tracing::error!("Failed to insert collision alert: {}", e);
                    } else {
                        tracing::info!(
                            "Collision alert inserted (warning): sat1={}, sat2={}, level={}",
                            alert.satellite_id_1, alert.satellite_id_2, alert.alert_level
                        );
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebrisCollisionRisk {
    pub debris_id: u32,
    pub norad_id: String,
    pub satellite_id: u16,
    pub collision_probability: f64,
    pub miss_distance: f64,
    pub tca_minutes: f64,
    pub alert_level: u8,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebrisPosition {
    pub debris_id: u32,
    pub norad_id: String,
    pub position_x: f64,
    pub position_y: f64,
    pub position_z: f64,
    pub object_type: String,
}
