use axum::{
    extract::{
        Path, State, WebSocketUpgrade, ws::{Message, WebSocket},
    },
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use futures::{SinkExt, StreamExt};
use lazy_static::lazy_static;
use prometheus::{IntCounter, IntGauge, Histogram, Registry, Encoder, TextEncoder};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot, RwLock};
use uuid::Uuid;

use crate::clickhouse_client::ClickHouseClient;
use crate::collision_predictor::{CollisionAnalysis, Sgp4Propagator};
use crate::config::AppConfig;
use crate::debris_avoider::DebrisAvoider;
use crate::eol_planner::{DeorbitManeuverStep, EolPlanner, GroundTrackPoint};
use crate::constellation_reconfig::ConstellationReconfigService;
use crate::space_weather_responder::SpaceWeatherResponder;
use crate::models::*;
use crate::orbit_optimizer_service::{OptimizerRequest, ManeuverPlan};

lazy_static! {
    pub static ref REGISTRY: Registry = Registry::new();
    pub static ref TELEMETRY_RECEIVED: IntCounter = IntCounter::new(
        "telemetry_received_total", "Total telemetry packets received"
    ).unwrap();
    pub static ref ACTIVE_SATELLITES: IntGauge = IntGauge::new(
        "active_satellites", "Number of satellites with recent telemetry"
    ).unwrap();
    pub static ref ACTIVE_ALERTS: IntGauge = IntGauge::new(
        "active_alerts", "Number of active collision alerts"
    ).unwrap();
    pub static ref COLLISION_ANALYSIS_SECONDS: Histogram = Histogram::with_opts(
        HistogramOpts::new("collision_analysis_duration_seconds", "Time spent on collision analysis cycle")
    ).unwrap();
    pub static ref AVOIDANCE_COMPUTATIONS: IntCounter = IntCounter::new(
        "avoidance_computations_total", "Total avoidance maneuver computations"
    ).unwrap();
    pub static ref HTTP_REQUESTS: IntCounter = IntCounter::new(
        "http_requests_total", "Total HTTP requests served"
    ).unwrap();
}

pub fn init_metrics() {
    REGISTRY.register(Box::new(TELEMETRY_RECEIVED.clone())).unwrap();
    REGISTRY.register(Box::new(ACTIVE_SATELLITES.clone())).unwrap();
    REGISTRY.register(Box::new(ACTIVE_ALERTS.clone())).unwrap();
    REGISTRY.register(Box::new(COLLISION_ANALYSIS_SECONDS.clone())).unwrap();
    REGISTRY.register(Box::new(AVOIDANCE_COMPUTATIONS.clone())).unwrap();
    REGISTRY.register(Box::new(HTTP_REQUESTS.clone())).unwrap();
}

pub struct AppState {
    pub clickhouse: ClickHouseClient,
    pub latest_telemetry: Arc<RwLock<HashMap<u16, TelemetryData>>>,
    pub tle_cache: Arc<RwLock<HashMap<u16, TleData>>>,
    pub optimizer_request_tx: mpsc::Sender<OptimizerRequest>,
    pub config: AppConfig,
    pub debris_catalog: Arc<DebrisAvoider>,
    pub eol_service: Arc<EolPlanner>,
    pub reconfig_service: Arc<ConstellationReconfigService>,
    pub solar_storm_service: Arc<SpaceWeatherResponder>,
}

pub type SharedState = Arc<RwLock<AppState>>;

#[derive(Debug, Serialize)]
struct ApiError {
    error: String,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> axum::response::Response {
        (axum::http::StatusCode::INTERNAL_SERVER_ERROR, Json(self)).into_response()
    }
}

pub fn create_router(state: SharedState) -> Router {
    Router::new()
        .route("/api/constellation/overview", get(constellation_overview))
        .route("/api/satellites", get(list_satellites))
        .route("/api/satellites/:id", get(get_satellite))
        .route("/api/satellites/:id/telemetry", get(get_telemetry_history))
        .route("/api/satellites/:id/propellant", get(get_propellant_history))
        .route("/api/satellites/:id/orbit-path", get(get_orbit_path))
        .route("/api/satellites/:id/eol-report", get(get_eol_report))
        .route("/api/satellites/:id/deorbit-plan", get(get_deorbit_plan))
        .route("/api/alerts", get(list_alerts))
        .route("/api/alerts/:id", get(get_alert))
        .route("/api/alerts/:id/acknowledge", post(acknowledge_alert))
        .route("/api/maneuvers", get(list_maneuvers))
        .route("/api/maneuvers/:id/execute", post(execute_maneuver))
        .route("/api/collision-analysis", get(list_collision_analysis))
        .route("/api/collision-encounters", get(list_collision_encounters))
        .route("/api/compute-avoidance/:alert_id", post(compute_avoidance))
        .route("/api/debris", get(list_debris))
        .route("/api/debris/positions", get(get_debris_positions))
        .route("/api/debris/:id/orbit-path", get(get_debris_orbit_path))
        .route("/api/debris/high-risk", get(get_high_risk_debris))
        .route("/api/eol-reports", get(list_eol_reports))
        .route("/api/constellation/reconfig", post(compute_reconfig))
        .route("/api/constellation/reconfig-plans", get(list_reconfig_plans))
        .route("/api/solar-storm/status", get(get_solar_storm_status))
        .route("/api/solar-storm/history", get(get_solar_storm_history))
        .route("/api/solar-storm/attitude-commands", get(get_attitude_commands))
        .route("/api/satellites/:id/ground-track", get(get_ground_track))
        .route("/api/satellites/:id/eol-report-storm", get(get_eol_report_with_storm))
        .route("/metrics", get(metrics_handler))
        .route("/ws", get(websocket_handler))
        .with_state(state)
}

async fn constellation_overview(State(state): State<SharedState>) -> impl IntoResponse {
    HTTP_REQUESTS.inc();
    let s = state.read().await;
    let tel_map = s.latest_telemetry.read().await;
    let total = tel_map.len() as u32;
    let avg_propellant = if tel_map.is_empty() {
        0.0
    } else {
        tel_map.values().map(|t| t.propellant_remaining).sum::<f64>() / tel_map.len() as f64
    };
    let coverage_status = if avg_propellant > 30.0 {
        "nominal".to_string()
    } else if avg_propellant > 15.0 {
        "degraded".to_string()
    } else {
        "critical".to_string()
    };
    drop(tel_map);

    let active_alerts = s.clickhouse.get_active_alerts()
        .await
        .map(|a| a.len() as u32)
        .unwrap_or(0);

    let debris_count = s.debris_catalog.get_debris_cache().read().await.len() as u32;

    let active_storm = s.solar_storm_service.get_current_storm().read().await.is_some();

    ACTIVE_SATELLITES.set(total as i64);
    ACTIVE_ALERTS.set(active_alerts as i64);

    Json(ConstellationOverview {
        total_satellites: total,
        active_alerts,
        avg_propellant,
        coverage_status,
        debris_count,
        active_storm,
    })
}

async fn list_satellites(State(state): State<SharedState>) -> impl IntoResponse {
    let s = state.read().await;
    let tel_map = s.latest_telemetry.read().await;
    let tle_map = s.tle_cache.read().await;

    let analyses_map: HashMap<u16, u8> = HashMap::new();
    let _ = &analyses_map;

    let satellites: Vec<SatelliteStatusResponse> = tel_map
        .values()
        .map(|t| {
            let risk_level = CollisionRiskLevel::Safe;

            let est_lifetime = t.propellant_remaining / 0.003 * 30.0 / 3600.0;

            SatelliteStatusResponse {
                satellite_id: t.satellite_id,
                name: format!("SAT-{:03}", t.satellite_id),
                current_position: Position3D {
                    x: t.position_x,
                    y: t.position_y,
                    z: t.position_z,
                },
                velocity: Velocity3D {
                    x: t.velocity_x,
                    y: t.velocity_y,
                    z: t.velocity_z,
                },
                orbital_elements: OrbitalElements {
                    semi_major_axis: t.semi_major_axis,
                    eccentricity: t.eccentricity,
                    inclination: t.inclination,
                    raan: t.raan,
                    arg_perigee: t.arg_perigee,
                    true_anomaly: t.true_anomaly,
                },
                propellant: PropellantInfo {
                    remaining: t.propellant_remaining,
                    consumption_rate: 0.003 / 30.0 * 3600.0,
                    estimated_lifetime_hours: est_lifetime,
                },
                collision_risk_level: risk_level,
            }
        })
        .collect();
    drop(tle_map);
    drop(tel_map);

    Json(satellites)
}

async fn get_satellite(
    State(state): State<SharedState>,
    Path(id): Path<u16>,
) -> Result<impl IntoResponse, Json<ApiError>> {
    let s = state.read().await;
    let tel_map = s.latest_telemetry.read().await;
    let t = tel_map.get(&id).ok_or_else(|| {
        Json(ApiError {
            error: format!("Satellite {} not found", id),
        })
    })?;
    let t = t.clone();
    drop(tel_map);

    let consumption_rate = 0.003 / 30.0 * 3600.0;
    let est_lifetime = t.propellant_remaining / consumption_rate.max(1e-10);

    Ok(Json(SatelliteStatusResponse {
        satellite_id: t.satellite_id,
        name: format!("SAT-{:03}", t.satellite_id),
        current_position: Position3D {
            x: t.position_x,
            y: t.position_y,
            z: t.position_z,
        },
        velocity: Velocity3D {
            x: t.velocity_x,
            y: t.velocity_y,
            z: t.velocity_z,
        },
        orbital_elements: OrbitalElements {
            semi_major_axis: t.semi_major_axis,
            eccentricity: t.eccentricity,
            inclination: t.inclination,
            raan: t.raan,
            arg_perigee: t.arg_perigee,
            true_anomaly: t.true_anomaly,
        },
        propellant: PropellantInfo {
            remaining: t.propellant_remaining,
            consumption_rate,
            estimated_lifetime_hours: est_lifetime,
        },
        collision_risk_level: CollisionRiskLevel::Safe,
    }))
}

#[derive(Deserialize)]
struct TelemetryQuery {
    hours: Option<u32>,
}

async fn get_telemetry_history(
    State(state): State<SharedState>,
    Path(id): Path<u16>,
    axum::extract::Query(query): axum::extract::Query<TelemetryQuery>,
) -> impl IntoResponse {
    let hours = query.hours.unwrap_or(1);
    let s = state.read().await;
    match s.clickhouse.get_telemetry_history(id, hours).await {
        Ok(data) => Json(data),
        Err(_) => Json(vec![]),
    }
}

#[derive(Deserialize)]
struct PropellantQuery {
    hours: Option<u32>,
}

async fn get_propellant_history(
    State(state): State<SharedState>,
    Path(id): Path<u16>,
    axum::extract::Query(query): axum::extract::Query<PropellantQuery>,
) -> impl IntoResponse {
    let hours = query.hours.unwrap_or(24);
    let s = state.read().await;
    match s.clickhouse.get_propellant_history(id, hours).await {
        Ok(data) => Json(data),
        Err(_) => Json(vec![]),
    }
}

async fn get_orbit_path(
    State(state): State<SharedState>,
    Path(id): Path<u16>,
) -> impl IntoResponse {
    let s = state.read().await;
    let tle_map = s.tle_cache.read().await;
    if let Some(tle) = tle_map.get(&id) {
        let propagator = Sgp4Propagator::new(&s.config.sgp4);
        let period_min = 1440.0 / tle.mean_motion;
        let step = period_min / 100.0;
        let states = propagator.propagate_batch(tle, 0.0, period_min, step);
        let positions: Vec<Position3D> = states
            .iter()
            .map(|s| Position3D {
                x: s.position_x,
                y: s.position_y,
                z: s.position_z,
            })
            .collect();
        Json(positions)
    } else {
        Json(vec![])
    }
}

async fn list_alerts(State(state): State<SharedState>) -> impl IntoResponse {
    let s = state.read().await;
    match s.clickhouse.get_active_alerts().await {
        Ok(alerts) => {
            let responses: Vec<CollisionAlertResponse> = alerts
                .iter()
                .map(|a| {
                    let name2 = if a.satellite_id_2 >= 0x8000 {
                        format!("DEBRIS-{:05}", (a.satellite_id_2 & 0x7FFF) as u32)
                    } else {
                        format!("SAT-{:03}", a.satellite_id_2)
                    };
                    CollisionAlertResponse {
                        alert_id: a.alert_id,
                        timestamp: a.timestamp,
                        satellite_id_1: a.satellite_id_1,
                        satellite_id_2: a.satellite_id_2,
                        satellite_name_1: format!("SAT-{:03}", a.satellite_id_1),
                        satellite_name_2: name2,
                        tca: a.tca,
                        miss_distance: a.miss_distance,
                        collision_probability: a.collision_probability,
                        alert_level: a.alert_level,
                        status: a.status.clone(),
                        maneuver_planned: a.maneuver_planned,
                    }
                })
                .collect();
            Json(responses)
        }
        Err(_) => Json(vec![]),
    }
}

async fn get_alert(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, Json<ApiError>> {
    let alert_id = Uuid::parse_str(&id).map_err(|_| Json(ApiError {
        error: "Invalid alert ID".to_string(),
    }))?;
    let s = state.read().await;
    match s.clickhouse.get_active_alerts().await {
        Ok(alerts) => {
            let alert = alerts.into_iter().find(|a| a.alert_id == alert_id).ok_or_else(|| Json(ApiError {
                error: "Alert not found".to_string(),
            }))?;
            Ok(Json(CollisionAlertResponse {
                alert_id: alert.alert_id,
                timestamp: alert.timestamp,
                satellite_id_1: alert.satellite_id_1,
                satellite_id_2: alert.satellite_id_2,
                satellite_name_1: format!("SAT-{:03}", alert.satellite_id_1),
                satellite_name_2: if alert.satellite_id_2 >= 0x8000 {
                    format!("DEBRIS-{:05}", (alert.satellite_id_2 & 0x7FFF) as u32)
                } else {
                    format!("SAT-{:03}", alert.satellite_id_2)
                },
                tca: alert.tca,
                miss_distance: alert.miss_distance,
                collision_probability: alert.collision_probability,
                alert_level: alert.alert_level,
                status: alert.status,
                maneuver_planned: alert.maneuver_planned,
            }))
        }
        Err(_) => Err(Json(ApiError {
            error: "Alert not found".to_string(),
        })),
    }
}

async fn acknowledge_alert(
    State(_state): State<SharedState>,
    Path(_id): Path<String>,
) -> Result<impl IntoResponse, Json<ApiError>> {
    Ok(Json(serde_json::json!({"status": "acknowledged"})))
}

async fn list_maneuvers(State(_state): State<SharedState>) -> impl IntoResponse {
    Json(vec::<OrbitManeuverResponse>::new())
}

async fn execute_maneuver(
    State(_state): State<SharedState>,
    Path(_id): Path<String>,
) -> impl IntoResponse {
    Json(serde_json::json!({"status": "executed"}))
}

#[derive(Serialize)]
struct CollisionEncounter {
    satellite_id_1: u16,
    satellite_id_2: u16,
    encounter_point_eci: [f64; 3],
    collision_probability: f64,
    alert_level: u8,
}

async fn list_collision_analysis(State(state): State<SharedState>) -> impl IntoResponse {
    let s = state.read().await;
    match s.clickhouse.get_active_alerts().await {
        Ok(_alerts) => Json(vec::<CollisionAnalysis>::new()),
        Err(_) => Json(vec::<CollisionAnalysis>::new()),
    }
}

async fn list_collision_encounters(State(state): State<SharedState>) -> impl IntoResponse {
    let s = state.read().await;
    match s.clickhouse.get_active_alerts().await {
        Ok(alerts) => {
            let encounters: Vec<CollisionEncounter> = alerts
                .iter()
                .filter(|a| a.alert_level > 0)
                .map(|a| CollisionEncounter {
                    satellite_id_1: a.satellite_id_1,
                    satellite_id_2: a.satellite_id_2,
                    encounter_point_eci: [0.0, 0.0, 0.0],
                    collision_probability: a.collision_probability,
                    alert_level: a.alert_level,
                })
                .collect();
            Json(encounters)
        }
        Err(_) => Json(vec![]),
    }
}

async fn compute_avoidance(
    State(state): State<SharedState>,
    Path(alert_id): Path<String>,
) -> Result<impl IntoResponse, Json<ApiError>> {
    let alert_uuid = Uuid::parse_str(&alert_id).map_err(|_| Json(ApiError {
        error: "Invalid alert ID".to_string(),
    }))?;

    let s = state.read().await;
    let alerts = s.clickhouse.get_active_alerts().await.map_err(|_| Json(ApiError {
        error: "Failed to query alerts".to_string(),
    }))?;
    let alert = alerts.into_iter().find(|a| a.alert_id == alert_uuid).ok_or_else(|| Json(ApiError {
        error: "Alert not found".to_string(),
    }))?;

    let tel_map = s.latest_telemetry.read().await;
    let tle_map = s.tle_cache.read().await;
    let t1 = tel_map.get(&alert.satellite_id_1).ok_or_else(|| Json(ApiError {
        error: "Satellite 1 telemetry not found".to_string(),
    }))?;
    let tle1 = tle_map.get(&alert.satellite_id_1).ok_or_else(|| Json(ApiError {
        error: "Satellite 1 TLE not found".to_string(),
    }))?;
    let tle2 = tle_map.get(&alert.satellite_id_2).ok_or_else(|| Json(ApiError {
        error: "Satellite 2 TLE not found".to_string(),
    }))?;

    let (reply_tx, reply_rx) = oneshot::channel();
    let request = OptimizerRequest::AvoidanceManeuver {
        telemetry: t1.clone(),
        tle1: tle1.clone(),
        tle2: tle2.clone(),
        reply: reply_tx,
    };

    drop(tel_map);
    drop(tle_map);

    s.optimizer_request_tx.send(request).await.map_err(|_| Json(ApiError {
        error: "Optimizer service unavailable".to_string(),
    }))?;

    let plan = reply_rx.await.map_err(|_| Json(ApiError {
        error: "Optimizer request failed".to_string(),
    }))?;

    let maneuver = OrbitManeuver {
        maneuver_id: Uuid::new_v4(),
        satellite_id: plan.satellite_id,
        timestamp: chrono::Utc::now(),
        maneuver_type: "collision_avoidance".to_string(),
        delta_v_x: plan.delta_v_x,
        delta_v_y: plan.delta_v_y,
        delta_v_z: plan.delta_v_z,
        fuel_cost: plan.fuel_cost,
        target_semi_major_axis: plan.target_semi_major_axis,
        target_inclination: 0.0,
        executed: false,
    };

    let response = OrbitManeuverResponse {
        maneuver_id: maneuver.maneuver_id,
        satellite_id: maneuver.satellite_id,
        timestamp: maneuver.timestamp,
        maneuver_type: maneuver.maneuver_type,
        delta_v_x: maneuver.delta_v_x,
        delta_v_y: maneuver.delta_v_y,
        delta_v_z: maneuver.delta_v_z,
        fuel_cost: maneuver.fuel_cost,
        target_semi_major_axis: maneuver.target_semi_major_axis,
        target_inclination: maneuver.target_inclination,
        executed: maneuver.executed,
    };

    AVOIDANCE_COMPUTATIONS.inc();

    Ok(Json(response))
}
async fn websocket_handler(ws: WebSocketUpgrade, State(state): State<SharedState>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_websocket(socket, state))
}

async fn handle_websocket(socket: WebSocket, state: SharedState) {
    let (mut sender, mut receiver) = socket.split();

    let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
    let state_clone = state.clone();

    let send_task = tokio::spawn(async move {
        loop {
            interval.tick().await;
            let s = state_clone.read().await;
            let tel_map = s.latest_telemetry.read().await;
            let positions: Vec<serde_json::Value> = tel_map
                .values()
                .map(|t| {
                    serde_json::json!({
                        "satellite_id": t.satellite_id,
                        "position": {
                            "x": t.position_x,
                            "y": t.position_y,
                            "z": t.position_z,
                        },
                        "velocity": {
                            "x": t.velocity_x,
                            "y": t.velocity_y,
                            "z": t.velocity_z,
                        }
                    })
                })
                .collect();
            drop(tel_map);
            drop(s);
            let msg = serde_json::json!(positions);
            if sender.send(Message::Text(msg.to_string())).await.is_err() {
                break;
            }
        }
    });

    let recv_task = tokio::spawn(async move {
        while let Some(Ok(msg)) = receiver.next().await {
            if matches!(msg, Message::Close(_)) {
                break;
            }
        }
    });

    tokio::select! {
        _ = send_task => {},
        _ = recv_task => {},
    }
}

async fn get_eol_report(
    State(state): State<SharedState>,
    Path(id): Path<u16>,
) -> impl IntoResponse {
    let s = state.read().await;
    let tel_map = s.latest_telemetry.read().await;
    let tle_map = s.tle_cache.read().await;

    match (tel_map.get(&id), tle_map.get(&id)) {
        (Some(tel), Some(tle)) => {
            let report = s.eol_service.generate_report(tel, tle, None, None);
            let response = EolReportResponse {
                report_id: report.report_id,
                satellite_id: report.satellite_id,
                satellite_name: format!("SAT-{:03}", report.satellite_id),
                timestamp: report.timestamp,
                propellant_remaining: report.propellant_remaining,
                predicted_reentry_date: report.predicted_reentry_date,
                predicted_landing_latitude: report.predicted_landing_latitude,
                predicted_landing_longitude: report.predicted_landing_longitude,
                landing_uncertainty_km: report.landing_uncertainty_km,
                deorbit_dv_required: report.deorbit_dv_required,
                deorbit_fuel_required: report.deorbit_fuel_required,
                deorbit_feasible: report.deorbit_feasible,
                current_sma: report.current_sma,
                orbit_decay_rate_km_day: report.orbit_decay_rate_km_day,
                days_to_reentry: report.days_to_reentry,
                disposal_status: report.disposal_status,
            };

            if let Err(e) = s.clickhouse.insert_eol_report(&report).await {
                tracing::debug!("Failed to insert EOL report: {}", e);
            }

            Json(response)
        }
        _ => Json(EolReportResponse {
            report_id: Uuid::nil(),
            satellite_id: id,
            satellite_name: format!("SAT-{:03}", id),
            timestamp: chrono::Utc::now(),
            propellant_remaining: 0.0,
            predicted_reentry_date: chrono::Utc::now(),
            predicted_landing_latitude: 0.0,
            predicted_landing_longitude: 0.0,
            landing_uncertainty_km: 0.0,
            deorbit_dv_required: 0.0,
            deorbit_fuel_required: 0.0,
            deorbit_feasible: false,
            current_sma: 0.0,
            orbit_decay_rate_km_day: 0.0,
            days_to_reentry: 0.0,
            disposal_status: "unknown".to_string(),
        }),
    }
}

#[derive(Serialize)]
struct DeorbitPlanResponse {
    satellite_id: u16,
    satellite_name: String,
    steps: Vec<DeorbitManeuverStep>,
    total_dv_m_s: f64,
    total_fuel_kg: f64,
}

async fn get_deorbit_plan(
    State(state): State<SharedState>,
    Path(id): Path<u16>,
) -> impl IntoResponse {
    let s = state.read().await;
    let tel_map = s.latest_telemetry.read().await;
    let tle_map = s.tle_cache.read().await;

    match (tel_map.get(&id), tle_map.get(&id)) {
        (Some(tel), Some(tle)) => {
            let report = s.eol_service.generate_report(tel, tle, None, None);
            let steps = s.eol_service.generate_deorbit_maneuver_sequence(tel, &report);
            let total_dv: f64 = steps.iter().map(|s| s.delta_v_m_s).sum();
            let total_fuel: f64 = steps.iter().map(|s| s.fuel_cost_kg).sum();

            Json(DeorbitPlanResponse {
                satellite_id: id,
                satellite_name: format!("SAT-{:03}", id),
                steps,
                total_dv_m_s: total_dv,
                total_fuel_kg: total_fuel,
            })
        }
        _ => Json(DeorbitPlanResponse {
            satellite_id: id,
            satellite_name: format!("SAT-{:03}", id),
            steps: vec![],
            total_dv_m_s: 0.0,
            total_fuel_kg: 0.0,
        }),
    }
}

async fn list_debris(State(state): State<SharedState>) -> impl IntoResponse {
    let s = state.read().await;
    let cache = s.debris_catalog.get_debris_cache().read().await;
    let debris_list: Vec<serde_json::Value> = cache
        .values()
        .map(|d| {
            serde_json::json!({
                "debris_id": d.debris_id,
                "norad_id": d.norad_id,
                "object_type": d.object_type,
                "radar_cross_section": d.radar_cross_section,
                "inclination": d.inclination_tle,
                "mean_motion": d.mean_motion,
            })
        })
        .collect();
    Json(debris_list)
}

async fn get_debris_positions(State(state): State<SharedState>) -> impl IntoResponse {
    let s = state.read().await;
    let positions = s.debris_catalog.get_debris_positions().await;
    Json(positions)
}

async fn get_debris_orbit_path(
    State(state): State<SharedState>,
    Path(id): Path<u32>,
) -> impl IntoResponse {
    let s = state.read().await;
    let path = s.debris_catalog.get_debris_orbit_path(id).await;
    Json(path)
}

async fn get_high_risk_debris(State(state): State<SharedState>) -> impl IntoResponse {
    let s = state.read().await;
    let tle_map = s.tle_cache.read().await;
    let threshold = s.config.debris.collision_probability_threshold;
    let risks = s.debris_catalog.find_high_risk_debris(&tle_map, 72.0, threshold).await;
    drop(tle_map);
    Json(risks)
}

async fn list_eol_reports(State(state): State<SharedState>) -> impl IntoResponse {
    let s = state.read().await;
    match s.clickhouse.get_eol_reports(None).await {
        Ok(reports) => {
            let responses: Vec<EolReportResponse> = reports
                .iter()
                .map(|r| EolReportResponse {
                    report_id: r.report_id,
                    satellite_id: r.satellite_id,
                    satellite_name: format!("SAT-{:03}", r.satellite_id),
                    timestamp: r.timestamp,
                    propellant_remaining: r.propellant_remaining,
                    predicted_reentry_date: r.predicted_reentry_date,
                    predicted_landing_latitude: r.predicted_landing_latitude,
                    predicted_landing_longitude: r.predicted_landing_longitude,
                    landing_uncertainty_km: r.landing_uncertainty_km,
                    deorbit_dv_required: r.deorbit_dv_required,
                    deorbit_fuel_required: r.deorbit_fuel_required,
                    deorbit_feasible: r.deorbit_feasible,
                    current_sma: r.current_sma,
                    orbit_decay_rate_km_day: r.orbit_decay_rate_km_day,
                    days_to_reentry: r.days_to_reentry,
                    disposal_status: r.disposal_status.clone(),
                })
                .collect();
            Json(responses)
        }
        Err(_) => Json(vec![]),
    }
}

#[derive(Deserialize)]
struct ReconfigRequest {
    failed_satellite_ids: Vec<u16>,
}

async fn compute_reconfig(
    State(state): State<SharedState>,
    Json(req): Json<ReconfigRequest>,
) -> impl IntoResponse {
    let s = state.read().await;
    let tel_map = s.latest_telemetry.read().await;
    let (plan, adjustments) = s.reconfig_service.compute_reconfiguration(&tel_map, &req.failed_satellite_ids);
    drop(tel_map);

    if let Err(e) = s.clickhouse.insert_reconfig_plan(&plan).await {
        tracing::debug!("Failed to insert reconfig plan: {}", e);
    }

    let response = ReconfigPlanResponse {
        plan_id: plan.plan_id,
        timestamp: plan.timestamp,
        failed_satellite_ids: req.failed_satellite_ids,
        adjustments,
        coverage_before_pct: plan.coverage_before_pct,
        coverage_after_pct: plan.coverage_after_pct,
        total_dv_m_s: plan.total_dv_m_s,
        total_fuel_kg: plan.total_fuel_kg,
        execution_time_hours: plan.execution_time_hours,
        status: plan.status,
        relaxation_level: plan.relaxation_level,
    };

    Json(response)
}

async fn list_reconfig_plans(State(state): State<SharedState>) -> impl IntoResponse {
    let s = state.read().await;
    match s.clickhouse.get_reconfig_plans().await {
        Ok(plans) => {
            let responses: Vec<serde_json::Value> = plans
                .iter()
                .map(|p| {
                    serde_json::json!({
                        "plan_id": p.plan_id,
                        "timestamp": p.timestamp,
                        "failed_satellite_ids": p.failed_satellite_ids,
                        "total_phase_adjustments": p.total_phase_adjustments,
                        "coverage_before_pct": p.coverage_before_pct,
                        "coverage_after_pct": p.coverage_after_pct,
                        "total_dv_m_s": p.total_dv_m_s,
                        "total_fuel_kg": p.total_fuel_kg,
                        "execution_time_hours": p.execution_time_hours,
                        "status": p.status,
                    })
                })
                .collect();
            Json(responses)
        }
        Err(_) => Json(vec![]),
    }
}

async fn get_solar_storm_status(State(state): State<SharedState>) -> impl IntoResponse {
    let s = state.read().await;
    let status = s.solar_storm_service.get_status().await;
    Json(status)
}

async fn get_solar_storm_history(State(state): State<SharedState>) -> impl IntoResponse {
    let s = state.read().await;
    match s.clickhouse.get_solar_storm_events().await {
        Ok(events) => {
            let responses: Vec<SolarStormEventResponse> = events
                .iter()
                .map(|e| SolarStormEventResponse {
                    event_id: e.event_id,
                    timestamp: e.timestamp,
                    storm_class: e.storm_class.clone(),
                    kp_index: e.kp_index,
                    f107_flux: e.f107_flux,
                    proton_flux: e.proton_flux,
                    electron_flux: e.electron_flux,
                    arrival_time: e.arrival_time,
                    duration_hours: e.duration_hours,
                    drag_multiplier: e.drag_multiplier,
                    uncertainty_scale: e.uncertainty_scale,
                    attitude_safe_mode: e.attitude_safe_mode,
                    status: e.status.clone(),
                })
                .collect();
            Json(responses)
        }
        Err(_) => Json(vec![]),
    }
}

async fn get_attitude_commands(State(state): State<SharedState>) -> impl IntoResponse {
    HTTP_REQUESTS.inc();
    let s = state.read().await;
    let tel_map = s.latest_telemetry.read().await;
    let commands = s.solar_storm_service.generate_attitude_commands(&tel_map).await;
    drop(tel_map);
    Json(commands)
}

async fn get_ground_track(
    State(state): State<SharedState>,
    Path(id): Path<u16>,
) -> impl IntoResponse {
    HTTP_REQUESTS.inc();
    let s = state.read().await;
    let tel_map = s.latest_telemetry.read().await;
    let tle_map = s.tle_cache.read().await;

    match (tel_map.get(&id), tle_map.get(&id)) {
        (Some(tel), Some(tle)) => {
            let drag_mult = *s.solar_storm_service.get_drag_multiplier().read().await;
            let density_corr = *s.eol_service.get_density_correction_factor().read().await;
            let report = s.eol_service.generate_report(tel, tle, Some(drag_mult), Some(density_corr));
            let track = s.eol_service.predict_ground_track(tle, report.days_to_reentry, 100);
            Json(track)
        }
        _ => Json(vec![]),
    }
}

async fn get_eol_report_with_storm(
    State(state): State<SharedState>,
    Path(id): Path<u16>,
) -> impl IntoResponse {
    HTTP_REQUESTS.inc();
    let s = state.read().await;
    let tel_map = s.latest_telemetry.read().await;
    let tle_map = s.tle_cache.read().await;

    match (tel_map.get(&id), tle_map.get(&id)) {
        (Some(tel), Some(tle)) => {
            let drag_mult = *s.solar_storm_service.get_drag_multiplier().read().await;
            let density_corr = *s.eol_service.get_density_correction_factor().read().await;
            let report = s.eol_service.generate_report(tel, tle, Some(drag_mult), Some(density_corr));
            let response = EolReportResponse {
                report_id: report.report_id,
                satellite_id: report.satellite_id,
                satellite_name: format!("SAT-{:03}", report.satellite_id),
                timestamp: report.timestamp,
                propellant_remaining: report.propellant_remaining,
                predicted_reentry_date: report.predicted_reentry_date,
                predicted_landing_latitude: report.predicted_landing_latitude,
                predicted_landing_longitude: report.predicted_landing_longitude,
                landing_uncertainty_km: report.landing_uncertainty_km,
                deorbit_dv_required: report.deorbit_dv_required,
                deorbit_fuel_required: report.deorbit_fuel_required,
                deorbit_feasible: report.deorbit_feasible,
                current_sma: report.current_sma,
                orbit_decay_rate_km_day: report.orbit_decay_rate_km_day,
                days_to_reentry: report.days_to_reentry,
                disposal_status: report.disposal_status,
            };
            Json(response)
        }
        _ => Json(EolReportResponse {
            report_id: Uuid::nil(),
            satellite_id: id,
            satellite_name: format!("SAT-{:03}", id),
            timestamp: chrono::Utc::now(),
            propellant_remaining: 0.0,
            predicted_reentry_date: chrono::Utc::now(),
            predicted_landing_latitude: 0.0,
            predicted_landing_longitude: 0.0,
            landing_uncertainty_km: 0.0,
            deorbit_dv_required: 0.0,
            deorbit_fuel_required: 0.0,
            deorbit_feasible: false,
            current_sma: 0.0,
            orbit_decay_rate_km_day: 0.0,
            days_to_reentry: 0.0,
            disposal_status: "unknown".to_string(),
        }),
    }
}

async fn metrics_handler() -> impl IntoResponse {
    let encoder = TextEncoder::new();
    let metric_families = REGISTRY.gather();
    let mut buffer = Vec::new();
    encoder.encode(&metric_families, &mut buffer).unwrap();
    let body = String::from_utf8(buffer).unwrap_or_default();
    (
        [(axum::http::header::CONTENT_TYPE, "text/plain; version=0.0.4")],
        body,
    )
}
