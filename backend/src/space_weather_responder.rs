use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::net::UdpSocket;
use std::sync::Arc;
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::config::{AppConfig, SolarStormConfig};
use crate::models::{SolarStormEvent, TelemetryData};

pub struct SpaceWeatherResponder {
    config: SolarStormConfig,
    current_storm: Arc<RwLock<Option<SolarStormEvent>>>,
    storm_history: Arc<RwLock<Vec<SolarStormEvent>>>,
    uncertainty_scale: Arc<RwLock<f64>>,
    drag_multiplier: Arc<RwLock<f64>>,
    attitude_safe_mode: Arc<RwLock<bool>>,
    affected_satellites: Arc<RwLock<Vec<u16>>>,
    last_forecast_time: Arc<RwLock<Option<DateTime<Utc>>>>,
    pre_alert_active: Arc<RwLock<bool>>,
}

impl SpaceWeatherResponder {
    pub fn new(config: &AppConfig) -> Self {
        Self {
            config: config.solar_storm.clone(),
            current_storm: Arc::new(RwLock::new(None)),
            storm_history: Arc::new(RwLock::new(Vec::new())),
            uncertainty_scale: Arc::new(RwLock::new(1.0)),
            drag_multiplier: Arc::new(RwLock::new(1.0)),
            attitude_safe_mode: Arc::new(RwLock::new(false)),
            affected_satellites: Arc::new(RwLock::new(Vec::new())),
            last_forecast_time: Arc::new(RwLock::new(None)),
            pre_alert_active: Arc::new(RwLock::new(false)),
        }
    }

    pub fn get_current_storm(&self) -> Arc<RwLock<Option<SolarStormEvent>>> {
        self.current_storm.clone()
    }

    pub fn get_storm_history(&self) -> Arc<RwLock<Vec<SolarStormEvent>>> {
        self.storm_history.clone()
    }

    pub fn get_uncertainty_scale(&self) -> Arc<RwLock<f64>> {
        self.uncertainty_scale.clone()
    }

    pub fn get_drag_multiplier(&self) -> Arc<RwLock<f64>> {
        self.drag_multiplier.clone()
    }

    pub fn get_attitude_safe_mode(&self) -> Arc<RwLock<bool>> {
        self.attitude_safe_mode.clone()
    }

    pub fn get_affected_satellites(&self) -> Arc<RwLock<Vec<u16>>> {
        self.affected_satellites.clone()
    }

    pub fn get_last_forecast_time(&self) -> Arc<RwLock<Option<DateTime<Utc>>>> {
        self.last_forecast_time.clone()
    }

    pub fn get_pre_alert_active(&self) -> Arc<RwLock<bool>> {
        self.pre_alert_active.clone()
    }

    pub async fn receive_forecast(&self) -> anyhow::Result<()> {
        let socket = UdpSocket::bind(format!("0.0.0.0:{}", self.config.forecast_udp_port))?;
        let mut buf = [0u8; 4096];

        tracing::info!(
            "Solar storm forecast receiver listening on UDP port {}",
            self.config.forecast_udp_port
        );

        loop {
            let (len, _addr) = socket.recv_from(&mut buf)?;
            let data = &buf[..len];

            match serde_json::from_slice::<SolarStormForecast>(data) {
                Ok(forecast) => {
                    self.process_forecast(forecast).await;
                }
                Err(e) => {
                    tracing::debug!("Failed to parse solar storm forecast: {}", e);
                }
            }
        }
    }

    pub(crate) async fn process_forecast(&self, forecast: SolarStormForecast) {
        let now = Utc::now();

        {
            let mut last_time = self.last_forecast_time.write().await;
            *last_time = Some(now);
        }

        let storm_class = self.classify_storm(forecast.kp_index);
        let full_drag = self.compute_drag_multiplier(forecast.kp_index);
        let full_uncertainty = self.compute_uncertainty_scale(forecast.kp_index);
        let should_safe_mode = forecast.kp_index >= self.config.attitude_safe_mode_kp;

        let time_until_arrival_hours =
            (forecast.arrival_time - now).num_seconds() as f64 / 3600.0;

        let (applied_drag, applied_uncertainty, applied_safe_mode, is_pre_alert) =
            if time_until_arrival_hours > 0.0
                && time_until_arrival_hours <= self.config.pre_alert_hours
            {
                let conservative_drag = 1.0 + (full_drag - 1.0) * 0.5;
                let conservative_uncertainty = 1.0 + (full_uncertainty - 1.0) * 0.5;
                (conservative_drag, conservative_uncertainty, false, true)
            } else if time_until_arrival_hours <= 0.0 {
                (full_drag, full_uncertainty, should_safe_mode, false)
            } else {
                (1.0, 1.0, false, false)
            };

        let event = SolarStormEvent {
            event_id: Uuid::new_v4(),
            timestamp: now,
            storm_class: storm_class.clone(),
            kp_index: forecast.kp_index,
            f107_flux: forecast.f107_flux,
            proton_flux: forecast.proton_flux,
            electron_flux: forecast.electron_flux,
            arrival_time: forecast.arrival_time,
            duration_hours: forecast.duration_hours,
            drag_multiplier: full_drag,
            uncertainty_scale: full_uncertainty,
            attitude_safe_mode: should_safe_mode,
            status: "active".to_string(),
        };

        if is_pre_alert {
            tracing::warn!(
                "Solar storm PRE-ALERT: class={}, Kp={:.1}, arriving in {:.1}h, conservative drag=x{:.1}, uncertainty=x{:.1}",
                storm_class,
                event.kp_index,
                time_until_arrival_hours,
                applied_drag,
                applied_uncertainty,
            );
        } else {
            tracing::warn!(
                "Solar storm alert: class={}, Kp={:.1}, F10.7={:.1}, drag=x{:.1}, uncertainty=x{:.1}, safe_mode={}",
                storm_class,
                event.kp_index,
                event.f107_flux,
                applied_drag,
                applied_uncertainty,
                applied_safe_mode
            );
        }

        {
            let mut scale = self.uncertainty_scale.write().await;
            *scale = applied_uncertainty;
        }
        {
            let mut drag = self.drag_multiplier.write().await;
            *drag = applied_drag;
        }
        {
            let mut safe = self.attitude_safe_mode.write().await;
            *safe = applied_safe_mode;
        }
        {
            let mut pre_alert = self.pre_alert_active.write().await;
            *pre_alert = is_pre_alert;
        }

        {
            let mut current = self.current_storm.write().await;
            *current = Some(event.clone());
        }

        {
            let mut history = self.storm_history.write().await;
            history.push(event);
            if history.len() > 100 {
                history.remove(0);
            }
        }
    }

    pub async fn update_affected_satellites(&self, telemetry_map: &HashMap<u16, TelemetryData>) {
        let storm = self.current_storm.read().await;
        if let Some(storm_event) = storm.as_ref() {
            if storm_event.status != "active" {
                return;
            }

            let kp = storm_event.kp_index;
            let mut affected = Vec::new();

            for (id, telemetry) in telemetry_map {
                let altitude = telemetry.semi_major_axis - 6378.137;

                let is_affected = if kp >= self.config.kp_threshold_severe {
                    true
                } else if kp >= self.config.kp_threshold_major {
                    altitude < 600.0
                } else if kp >= self.config.kp_threshold_minor {
                    altitude < 500.0
                } else {
                    false
                };

                if is_affected {
                    affected.push(*id);
                }
            }

            drop(storm);

            let mut current_affected = self.affected_satellites.write().await;
            *current_affected = affected;
        }
    }

    pub async fn check_storm_expiry(&self) {
        let mut current = self.current_storm.write().await;
        if let Some(storm) = current.as_mut() {
            let elapsed = (Utc::now() - storm.timestamp).num_hours() as f64;
            if elapsed >= storm.duration_hours {
                storm.status = "expired".to_string();

                {
                    let mut scale = self.uncertainty_scale.write().await;
                    *scale = 1.0;
                }
                {
                    let mut drag = self.drag_multiplier.write().await;
                    *drag = 1.0;
                }
                {
                    let mut safe = self.attitude_safe_mode.write().await;
                    *safe = false;
                }
                {
                    let mut pre_alert = self.pre_alert_active.write().await;
                    *pre_alert = false;
                }
                {
                    let mut affected = self.affected_satellites.write().await;
                    affected.clear();
                }

                tracing::info!("Solar storm event {} expired", storm.event_id);
            }
        }
    }

    pub(crate) fn classify_storm(&self, kp: f64) -> String {
        if kp >= self.config.kp_threshold_severe {
            "X".to_string()
        } else if kp >= self.config.kp_threshold_major {
            "M".to_string()
        } else if kp >= self.config.kp_threshold_minor {
            "C".to_string()
        } else {
            "A".to_string()
        }
    }

    pub(crate) fn compute_drag_multiplier(&self, kp: f64) -> f64 {
        if kp >= self.config.kp_threshold_severe {
            self.config.default_drag_multiplier * 2.0
        } else if kp >= self.config.kp_threshold_major {
            self.config.default_drag_multiplier
        } else if kp >= self.config.kp_threshold_minor {
            self.config.default_drag_multiplier * 0.5
        } else {
            1.0
        }
    }

    pub(crate) fn compute_uncertainty_scale(&self, kp: f64) -> f64 {
        if kp >= self.config.kp_threshold_severe {
            self.config.default_uncertainty_scale * 2.0
        } else if kp >= self.config.kp_threshold_major {
            self.config.default_uncertainty_scale
        } else if kp >= self.config.kp_threshold_minor {
            self.config.default_uncertainty_scale * 0.5
        } else {
            1.0
        }
    }

    pub async fn get_status(&self) -> crate::models::SolarStormStatusResponse {
        let current = self.current_storm.read().await;
        let active_storm = current.as_ref().map(|s| crate::models::SolarStormEventResponse {
            event_id: s.event_id,
            timestamp: s.timestamp,
            storm_class: s.storm_class.clone(),
            kp_index: s.kp_index,
            f107_flux: s.f107_flux,
            proton_flux: s.proton_flux,
            electron_flux: s.electron_flux,
            arrival_time: s.arrival_time,
            duration_hours: s.duration_hours,
            drag_multiplier: s.drag_multiplier,
            uncertainty_scale: s.uncertainty_scale,
            attitude_safe_mode: s.attitude_safe_mode,
            status: s.status.clone(),
        });

        drop(current);

        let history = self.storm_history.read().await;
        let forecast: Vec<crate::models::SolarStormEventResponse> = history
            .iter()
            .rev()
            .take(5)
            .map(|s| crate::models::SolarStormEventResponse {
                event_id: s.event_id,
                timestamp: s.timestamp,
                storm_class: s.storm_class.clone(),
                kp_index: s.kp_index,
                f107_flux: s.f107_flux,
                proton_flux: s.proton_flux,
                electron_flux: s.electron_flux,
                arrival_time: s.arrival_time,
                duration_hours: s.duration_hours,
                drag_multiplier: s.drag_multiplier,
                uncertainty_scale: s.uncertainty_scale,
                attitude_safe_mode: s.attitude_safe_mode,
                status: s.status.clone(),
            })
            .collect();

        drop(history);

        let affected = self.affected_satellites.read().await;
        let scale = self.uncertainty_scale.read().await;

        crate::models::SolarStormStatusResponse {
            active_storm,
            forecast,
            affected_satellites: affected.clone(),
            uncertainty_scale: *scale,
        }
    }

    pub async fn generate_attitude_commands(&self, telemetry_map: &HashMap<u16, TelemetryData>) -> Vec<AttitudeCommand> {
        let storm = self.current_storm.read().await;
        if storm.is_none() {
            return Vec::new();
        }
        let storm_ref = storm.as_ref().unwrap();
        if storm_ref.status != "active" {
            return Vec::new();
        }
        let kp = storm_ref.kp_index;
        drop(storm);

        let pre_alert = *self.pre_alert_active.read().await;
        let safe_mode = *self.attitude_safe_mode.read().await;

        if !pre_alert && !safe_mode {
            return Vec::new();
        }

        let affected = self.affected_satellites.read().await;
        let _ = telemetry_map;

        affected.iter().map(|&sat_id| {
            if pre_alert && !safe_mode {
                AttitudeCommand {
                    satellite_id: sat_id,
                    command: "prepare_safe_mode".to_string(),
                    reason: format!("solar_storm_pre_alert_kp_{}", kp),
                    safe_mode: false,
                    timestamp: Utc::now(),
                }
            } else {
                AttitudeCommand {
                    satellite_id: sat_id,
                    command: "enter_safe_mode".to_string(),
                    reason: format!("solar_storm_kp_{}", kp),
                    safe_mode: true,
                    timestamp: Utc::now(),
                }
            }
        }).collect()
    }

    pub async fn get_uncertainty_adjusted_sigma(&self) -> (f64, f64, f64) {
        let scale = *self.uncertainty_scale.read().await;
        (100.0 * scale, 10.0 * scale, 10.0 * scale)
    }

    pub async fn check_stale_forecast(&self) {
        let stale = {
            let last_time = self.last_forecast_time.read().await;
            match *last_time {
                None => true,
                Some(t) => {
                    let elapsed = (Utc::now() - t).num_seconds() as u64;
                    elapsed > self.config.stale_threshold_seconds
                }
            }
        };

        if stale {
            let mut scale = self.uncertainty_scale.write().await;
            *scale = self.config.conservative_uncertainty_scale;
            drop(scale);

            let mut drag = self.drag_multiplier.write().await;
            *drag = self.config.conservative_drag_multiplier;
            drop(drag);

            let mut safe = self.attitude_safe_mode.write().await;
            *safe = false;
            drop(safe);

            let mut pre_alert = self.pre_alert_active.write().await;
            *pre_alert = false;

            tracing::warn!(
                "Solar storm forecast stale (no update for >{}s), entering conservative mode: uncertainty=x{:.1}, drag=x{:.1}",
                self.config.stale_threshold_seconds,
                self.config.conservative_uncertainty_scale,
                self.config.conservative_drag_multiplier,
            );
        }
    }

    pub async fn check_pre_alert(&self) {
        let storm_info = {
            let current = self.current_storm.read().await;
            match current.as_ref() {
                Some(storm) if storm.status == "active" => {
                    Some((storm.arrival_time, storm.kp_index))
                }
                _ => None,
            }
        };

        if let Some((arrival_time, kp_index)) = storm_info {
            let now = Utc::now();
            let time_until_arrival_hours =
                (arrival_time - now).num_seconds() as f64 / 3600.0;

            let is_pre_alert = *self.pre_alert_active.read().await;
            let is_safe_mode = *self.attitude_safe_mode.read().await;

            if time_until_arrival_hours <= 0.0 && is_pre_alert {
                {
                    let mut pre_alert = self.pre_alert_active.write().await;
                    *pre_alert = false;
                }
                let full_drag = self.compute_drag_multiplier(kp_index);
                let full_uncertainty = self.compute_uncertainty_scale(kp_index);
                let should_safe_mode = kp_index >= self.config.attitude_safe_mode_kp;
                {
                    let mut drag = self.drag_multiplier.write().await;
                    *drag = full_drag;
                }
                {
                    let mut scale = self.uncertainty_scale.write().await;
                    *scale = full_uncertainty;
                }
                {
                    let mut safe = self.attitude_safe_mode.write().await;
                    *safe = should_safe_mode;
                }
                tracing::warn!(
                    "Solar storm arrived, transitioning from pre-alert to full alert (Kp={:.1})",
                    kp_index
                );
            } else if time_until_arrival_hours > 0.0
                && time_until_arrival_hours <= self.config.pre_alert_hours
                && !is_pre_alert
                && !is_safe_mode
            {
                {
                    let mut pre_alert = self.pre_alert_active.write().await;
                    *pre_alert = true;
                }
                let full_drag = self.compute_drag_multiplier(kp_index);
                let full_uncertainty = self.compute_uncertainty_scale(kp_index);
                let conservative_drag = 1.0 + (full_drag - 1.0) * 0.5;
                let conservative_uncertainty = 1.0 + (full_uncertainty - 1.0) * 0.5;
                {
                    let mut drag = self.drag_multiplier.write().await;
                    *drag = conservative_drag;
                }
                {
                    let mut scale = self.uncertainty_scale.write().await;
                    *scale = conservative_uncertainty;
                }
                tracing::warn!(
                    "Solar storm pre-alert activated: storm arriving in {:.1} hours (Kp={:.1})",
                    time_until_arrival_hours,
                    kp_index
                );
            }
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct AttitudeCommand {
    pub satellite_id: u16,
    pub command: String,
    pub reason: String,
    pub safe_mode: bool,
    pub timestamp: chrono::DateTime<Utc>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct SolarStormForecast {
    pub kp_index: f64,
    pub f107_flux: f64,
    pub proton_flux: f64,
    pub electron_flux: f64,
    pub arrival_time: chrono::DateTime<Utc>,
    pub duration_hours: f64,
}
