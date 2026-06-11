use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct AppConfig {
    pub sgp4: Sgp4Config,
    pub numerical_propagator: NumericalPropagatorConfig,
    pub collision: CollisionConfig,
    pub optimizer: OptimizerConfig,
    pub atmosphere: AtmosphereConfig,
    pub ground_station: GroundStationConfig,
    pub network: NetworkConfig,
    pub reorder_buffer: ReorderBufferConfig,
    pub debris: DebrisConfig,
    pub eol: EolConfig,
    pub reconfig: ReconfigConfig,
    pub solar_storm: SolarStormConfig,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Sgp4Config {
    pub mu_earth: f64,
    pub re_earth: f64,
    pub j2: f64,
    pub j3: f64,
    pub j4: f64,
    pub j5: f64,
    pub j6: f64,
    pub combined_radius_km: f64,
    pub kepler_max_iterations: u32,
    pub kepler_tolerance: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NumericalPropagatorConfig {
    pub step_size_seconds: f64,
    pub include_j2: bool,
    pub include_j3: bool,
    pub include_j4: bool,
    pub include_j5_j6: bool,
    pub include_drag: bool,
    pub include_srp: bool,
    pub solar_activity_f107: f64,
    pub omega_earth: f64,
    pub srp_pressure: f64,
    pub reflectivity: f64,
    pub srp_area_mass: f64,
    pub drag_scale_height: f64,
    pub drag_rho0: f64,
    pub drag_h_ref: f64,
    pub drag_cd: f64,
    pub drag_area_mass: f64,
    pub divergence_threshold_km: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CollisionConfig {
    pub coarse_scan_steps: u32,
    pub golden_section_iterations: u32,
    pub golden_section_tolerance: f64,
    pub horizon_hours: f64,
    pub analysis_interval_seconds: u64,
    pub alert_level1_probability: f64,
    pub alert_level2_probability: f64,
    pub sigma_along_track_m: f64,
    pub sigma_cross_track_m: f64,
    pub sigma_radial_m: f64,
    pub along_track_projection_weight: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OptimizerConfig {
    pub population_size: usize,
    pub generations: usize,
    pub mutation_rate: f64,
    pub num_islands: usize,
    pub migration_interval: usize,
    pub migration_count: usize,
    pub blx_alpha: f64,
    pub tournament_k: usize,
    pub isp_seconds: f64,
    pub g0_km_s2: f64,
    pub dry_mass_kg: f64,
    pub dv_radial_range_station: [f64; 2],
    pub dv_along_range_station: [f64; 2],
    pub dv_cross_range_station: [f64; 2],
    pub dv_radial_range_avoidance: [f64; 2],
    pub dv_along_range_avoidance: [f64; 2],
    pub dv_cross_range_avoidance: [f64; 2],
}

#[derive(Debug, Clone, Deserialize)]
pub struct AtmosphereConfig {
    pub scale_height: f64,
    pub rho0: f64,
    pub h_ref: f64,
    pub cd: f64,
    pub area_mass_ratio: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GroundStationConfig {
    pub alert_url: String,
    pub maneuver_url: String,
    pub push_timeout_seconds: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NetworkConfig {
    pub telemetry_udp_port: u16,
    pub tle_udp_port: u16,
    pub http_port: u16,
    pub clickhouse_url: String,
    pub clickhouse_database: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReorderBufferConfig {
    pub max_buffer_size: usize,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DebrisConfig {
    pub udp_port: u16,
    pub max_debris_objects: usize,
    pub collision_probability_threshold: f64,
    pub auto_avoidance_enabled: bool,
    pub altitude_filter_km: f64,
    pub inclination_filter_deg: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EolConfig {
    pub propellant_threshold_pct: f64,
    pub decay_model_step_days: f64,
    pub reentry_altitude_km: f64,
    pub deorbit_target_altitude_km: f64,
    pub report_interval_hours: u64,
    pub landing_uncertainty_base_km: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReconfigConfig {
    pub coverage_grid_resolution_deg: f64,
    pub min_elevation_deg: f64,
    pub max_phase_adjustment_deg: f64,
    pub population_size: usize,
    pub generations: usize,
    pub coverage_threshold_pct: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SolarStormConfig {
    pub forecast_udp_port: u16,
    pub default_drag_multiplier: f64,
    pub default_uncertainty_scale: f64,
    pub kp_threshold_minor: f64,
    pub kp_threshold_major: f64,
    pub kp_threshold_severe: f64,
    pub attitude_safe_mode_kp: f64,
    pub check_interval_seconds: u64,
    #[serde(default = "default_pre_alert_hours")]
    pub pre_alert_hours: f64,
    #[serde(default = "default_stale_threshold_seconds")]
    pub stale_threshold_seconds: u64,
    #[serde(default = "default_conservative_uncertainty_scale")]
    pub conservative_uncertainty_scale: f64,
    #[serde(default = "default_conservative_drag_multiplier")]
    pub conservative_drag_multiplier: f64,
}

fn default_pre_alert_hours() -> f64 { 6.0 }
fn default_stale_threshold_seconds() -> u64 { 1800 }
fn default_conservative_uncertainty_scale() -> f64 { 1.5 }
fn default_conservative_drag_multiplier() -> f64 { 2.0 }

impl AppConfig {
    pub fn load_from_file(path: &str) -> anyhow::Result<Self> {
        let content = std::fs::read_to_string(path)?;
        let config: AppConfig = toml::from_str(&content)?;
        Ok(config)
    }

    pub fn load() -> anyhow::Result<Self> {
        let default_path = "config.toml";
        let env_path = std::env::var("CONFIG_PATH").unwrap_or_else(|_| default_path.to_string());
        Self::load_from_file(&env_path)
    }
}
