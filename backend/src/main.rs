use satellite_constellation_system::{
    alarm_commander::AlarmCommander,
    api::{AppState, SharedState, create_router, init_metrics, TELEMETRY_RECEIVED},
    clickhouse_client::ClickHouseClient,
    collision_predictor::{CollisionAnalysis, CollisionPredictor},
    config::AppConfig,
    constellation_receiver::ConstellationReceiver,
    constellation_reconfig::ConstellationReconfigService,
    debris_avoider::DebrisAvoider,
    eol_planner::EolPlanner,
    models::*,
    orbit_optimizer_service::{AlertManager, OrbitOptimizerService, OptimizerRequest},
    space_weather_responder::SpaceWeatherResponder,
};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{mpsc, RwLock};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();

    tracing::info!("Starting Satellite Constellation Orbit Control & Collision Warning System");

    init_metrics();

    let config = AppConfig::load()?;
    tracing::info!("Configuration loaded from config.toml");

    let clickhouse = ClickHouseClient::new(
        &config.network.clickhouse_url,
        &config.network.clickhouse_database,
    );
    tracing::info!(
        "ClickHouse client initialized: {}/{}",
        config.network.clickhouse_url,
        config.network.clickhouse_database
    );

    let latest_telemetry: Arc<RwLock<HashMap<u16, TelemetryData>>> =
        Arc::new(RwLock::new(HashMap::new()));
    let tle_cache: Arc<RwLock<HashMap<u16, TleData>>> =
        Arc::new(RwLock::new(HashMap::new()));

    let (raw_telemetry_tx, raw_telemetry_rx) = mpsc::channel::<TelemetryData>(10000);
    let (raw_tle_tx, raw_tle_rx) = mpsc::channel::<TleData>(1000);
    let (cp_telemetry_tx, cp_telemetry_rx) = mpsc::channel::<TelemetryData>(10000);
    let (cp_tle_tx, cp_tle_rx) = mpsc::channel::<TleData>(1000);
    let (analysis_tx, analysis_rx) = mpsc::channel::<CollisionAnalysis>(5000);
    let (optimizer_request_tx, optimizer_request_rx) = mpsc::channel::<OptimizerRequest>(100);

    let receiver = ConstellationReceiver::new(
        config.network.telemetry_udp_port,
        config.network.tle_udp_port,
        config.reorder_buffer.clone(),
    );
    let udp_task = tokio::spawn(async move {
        if let Err(e) = receiver.run(raw_telemetry_tx, raw_tle_tx).await {
            tracing::error!("Constellation receiver error: {}", e);
        }
    });

    let fanout_tel_state = latest_telemetry.clone();
    let fanout_tel_ch = clickhouse.clone();
    let fanout_tel_cp = cp_telemetry_tx;
    let telemetry_task = tokio::spawn(async move {
        while let Some(data) = raw_telemetry_rx.recv().await {
            TELEMETRY_RECEIVED.inc();
            {
                let mut map = fanout_tel_state.write().await;
                map.insert(data.satellite_id, data.clone());
            }
            if let Err(e) = fanout_tel_ch.insert_telemetry(&data).await {
                tracing::debug!("Failed to insert telemetry for sat {}: {}", data.satellite_id, e);
            }
            let _ = fanout_tel_cp.send(data).await;
        }
    });

    let fanout_tle_state = tle_cache.clone();
    let fanout_tle_cp = cp_tle_tx;
    let tle_task = tokio::spawn(async move {
        while let Some(tle) = raw_tle_rx.recv().await {
            {
                let mut map = fanout_tle_state.write().await;
                map.insert(tle.satellite_id, tle.clone());
            }
            let _ = fanout_tle_cp.send(tle).await;
        }
    });

    let solar_storm_service = Arc::new(SpaceWeatherResponder::new(&config));

    let collision_predictor = CollisionPredictor::new(&config, solar_storm_service.get_uncertainty_scale());
    let collision_task = tokio::spawn(async move {
        collision_predictor.run(cp_telemetry_rx, cp_tle_rx, analysis_tx).await;
    });

    let optimizer_service = OrbitOptimizerService::new(&config);
    let optimizer_task = tokio::spawn(async move {
        optimizer_service.run(optimizer_request_rx).await;
    });

    let alert_manager = AlertManager::new(config.ground_station.clone());
    let alarm_commander = AlarmCommander::new(
        alert_manager,
        clickhouse.clone(),
        optimizer_request_tx.clone(),
        latest_telemetry.clone(),
        tle_cache.clone(),
    );
    let alarm_task = tokio::spawn(async move {
        alarm_commander.run(analysis_rx).await;
    });

    let propellant_state = latest_telemetry.clone();
    let propellant_ch = clickhouse.clone();
    let propellant_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            interval.tick().await;
            let tel_map = propellant_state.read().await;
            for (id, telemetry) in tel_map.iter() {
                let consumption_rate = 0.003 / 30.0 * 3600.0;
                let est_lifetime = if consumption_rate > 0.0 {
                    telemetry.propellant_remaining / consumption_rate
                } else {
                    999999.0
                };
                let history = PropellantHistory {
                    satellite_id: *id,
                    timestamp: chrono::Utc::now(),
                    propellant_remaining: telemetry.propellant_remaining,
                    consumption_rate,
                    estimated_lifetime_hours: est_lifetime,
                };
                if let Err(e) = propellant_ch.insert_propellant_history(&history).await {
                    tracing::debug!("Failed to insert propellant history for sat {}: {}", id, e);
                }
            }
        }
    });

    let debris_catalog = Arc::new(DebrisAvoider::new(&config));
    let debris_catalog_clone = debris_catalog.clone();
    let debris_task = tokio::spawn(async move {
        if let Err(e) = debris_catalog_clone.receive_debris().await {
            tracing::error!("Debris catalog receiver error: {}", e);
        }
    });

    let debris_scan_catalog = debris_catalog.clone();
    let debris_scan_tles = tle_cache.clone();
    let debris_scan_telemetry = latest_telemetry.clone();
    let debris_scan_clickhouse = clickhouse.clone();
    let debris_scan_optimizer_tx = optimizer_request_tx.clone();
    let debris_scan_interval = config.collision.analysis_interval_seconds * 2;
    let debris_scan_task = tokio::spawn(async move {
        debris_scan_catalog.run_periodic_scan(
            debris_scan_interval,
            debris_scan_tles,
            debris_scan_telemetry,
            debris_scan_clickhouse,
            debris_scan_optimizer_tx,
        ).await;
    });

    let eol_service = Arc::new(EolPlanner::new(&config, solar_storm_service.clone()));

    let eol_reporting_service = eol_service.clone();
    let eol_reporting_telemetry = latest_telemetry.clone();
    let eol_reporting_tles = tle_cache.clone();
    let eol_reporting_clickhouse = clickhouse.clone();
    let eol_reporting_storm = solar_storm_service.clone();
    let eol_interval = config.eol.report_interval_hours;
    let eol_reporting_task = tokio::spawn(async move {
        eol_reporting_service.run_periodic_reporting(
            eol_interval,
            eol_reporting_telemetry,
            eol_reporting_tles,
            eol_reporting_clickhouse,
            eol_reporting_storm,
        ).await;
    });

    let reconfig_service = Arc::new(ConstellationReconfigService::new(&config));

    let auto_reconfig_service = reconfig_service.clone();
    let auto_reconfig_telemetry = latest_telemetry.clone();
    let auto_reconfig_clickhouse = clickhouse.clone();
    let auto_reconfig_storm = solar_storm_service.clone();
    let auto_reconfig_propellant_threshold = config.eol.propellant_threshold_pct;
    let auto_reconfig_coverage_threshold = config.reconfig.coverage_threshold_pct;
    let auto_reconfig_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(600));
        let mut last_failed_key = String::new();
        loop {
            interval.tick().await;
            let tel_map = auto_reconfig_telemetry.read().await;
            let mut depleted_ids: Vec<u16> = Vec::new();
            for (id, telemetry) in tel_map.iter() {
                if telemetry.propellant_remaining < auto_reconfig_propellant_threshold {
                    depleted_ids.push(*id);
                }
            }
            drop(tel_map);

            if depleted_ids.is_empty() {
                last_failed_key.clear();
                continue;
            }

            let current_key = depleted_ids.iter().map(|id| id.to_string()).collect::<Vec<_>>().join(",");
            if current_key == last_failed_key {
                continue;
            }
            last_failed_key = current_key.clone();

            let tel_map = auto_reconfig_telemetry.read().await;
            let drag_mult = *auto_reconfig_storm.get_drag_multiplier().read().await;
            let (plan, _adjustments) = if drag_mult > 1.0 {
                auto_reconfig_service.compute_reconfiguration_with_storm(&tel_map, &depleted_ids, drag_mult)
            } else {
                auto_reconfig_service.compute_reconfiguration(&tel_map, &depleted_ids)
            };
            drop(tel_map);

            if plan.coverage_after_pct >= auto_reconfig_coverage_threshold {
                continue;
            }

            if let Err(e) = auto_reconfig_clickhouse.insert_reconfig_plan(&plan).await {
                tracing::debug!("Failed to insert auto-reconfig plan: {}", e);
            } else {
                tracing::warn!(
                    "Auto-reconfiguration triggered: {} depleted satellites, coverage {:.1}% -> {:.1}%",
                    depleted_ids.len(), plan.coverage_before_pct, plan.coverage_after_pct
                );
            }
        }
    });

    let solar_storm_clone = solar_storm_service.clone();
    let solar_storm_task = tokio::spawn(async move {
        if let Err(e) = solar_storm_clone.receive_forecast().await {
            tracing::error!("Solar storm forecast receiver error: {}", e);
        }
    });

    let solar_storm_check = solar_storm_service.clone();
    let storm_tel_state = latest_telemetry.clone();
    let storm_check_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(
            config.solar_storm.check_interval_seconds,
        ));
        loop {
            interval.tick().await;
            solar_storm_check.check_storm_expiry().await;
            solar_storm_check.check_stale_forecast().await;
            solar_storm_check.check_pre_alert().await;
            let tel_map = storm_tel_state.read().await;
            solar_storm_check.update_affected_satellites(&tel_map).await;
        }
    });

    let state: SharedState = Arc::new(RwLock::new(AppState {
        clickhouse,
        latest_telemetry,
        tle_cache,
        optimizer_request_tx,
        config: config.clone(),
        debris_catalog,
        eol_service,
        reconfig_service,
        solar_storm_service,
    }));

    let app = create_router(state.clone())
        .layer(tower_http::compression::CompressionLayer::new())
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .layer(tower_http::cors::CorsLayer::permissive())
        .fallback(static_files_fallback);

    let listener = tokio::net::TcpListener::bind(format!(
        "0.0.0.0:{}",
        config.network.http_port
    ))
    .await?;
    tracing::info!("HTTP server listening on 0.0.0.0:{}", config.network.http_port);

    let server = axum::serve(listener, app).with_graceful_shutdown(shutdown_signal());

    if let Err(e) = server.await {
        tracing::error!("Server error: {}", e);
    }

    udp_task.abort();
    telemetry_task.abort();
    tle_task.abort();
    collision_task.abort();
    optimizer_task.abort();
    alarm_task.abort();
    propellant_task.abort();
    debris_task.abort();
    debris_scan_task.abort();
    eol_reporting_task.abort();
    solar_storm_task.abort();
    storm_check_task.abort();
    auto_reconfig_task.abort();

    tracing::info!("System shutdown complete");
    Ok(())
}

async fn static_files_fallback() -> impl axum::response::IntoResponse {
    (
        axum::http::StatusCode::OK,
        axum::http::HeaderMap::new(),
        include_str!("../../frontend/index.html"),
    )
}

async fn shutdown_signal() {
    tokio::signal::ctrl_c()
        .await
        .expect("Failed to install CTRL+C handler");
    tracing::info!("Shutdown signal received");
}
