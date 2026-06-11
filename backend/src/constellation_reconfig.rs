use chrono::Utc;
use std::collections::HashMap;
use uuid::Uuid;

use crate::config::{AppConfig, ReconfigConfig};
use crate::models::{TelemetryData, PhaseAdjustment, ReconfigPlan};

const RE_EARTH: f64 = 6378.137;
const MU_EARTH: f64 = 398600.4418;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RelaxationLevel {
    Strict,
    RelaxedFuel,
    RelaxedBoth,
    Emergency,
}

impl RelaxationLevel {
    fn as_str(self) -> &'static str {
        match self {
            RelaxationLevel::Strict => "strict",
            RelaxationLevel::RelaxedFuel => "relaxed_fuel",
            RelaxationLevel::RelaxedBoth => "relaxed_both",
            RelaxationLevel::Emergency => "emergency",
        }
    }

    fn severity(self) -> u8 {
        match self {
            RelaxationLevel::Strict => 0,
            RelaxationLevel::RelaxedFuel => 1,
            RelaxationLevel::RelaxedBoth => 2,
            RelaxationLevel::Emergency => 3,
        }
    }

    fn params(self, base_max_phase_deg: f64) -> (f64, f64) {
        match self {
            RelaxationLevel::Strict => (base_max_phase_deg, 0.3),
            RelaxationLevel::RelaxedFuel => (base_max_phase_deg, 0.6),
            RelaxationLevel::RelaxedBoth => (base_max_phase_deg * 1.5, 0.8),
            RelaxationLevel::Emergency => (base_max_phase_deg * 2.0, 1.0),
        }
    }
}

struct PhaseAssignment {
    satellite_id: u16,
    slot_index: usize,
    delta_phase_deg: f64,
}

struct BBNode {
    assignments: Vec<PhaseAssignment>,
    bound: f64,
    remaining_sats: Vec<usize>,
    remaining_slots: Vec<usize>,
}

pub struct ConstellationReconfigService {
    config: ReconfigConfig,
    optimizer_config: crate::config::OptimizerConfig,
}

impl ConstellationReconfigService {
    pub fn new(config: &AppConfig) -> Self {
        Self {
            config: config.reconfig.clone(),
            optimizer_config: config.optimizer.clone(),
        }
    }

    pub fn compute_reconfiguration(
        &self,
        telemetry_map: &HashMap<u16, TelemetryData>,
        failed_satellite_ids: &[u16],
    ) -> (ReconfigPlan, Vec<PhaseAdjustment>) {
        self.solve_reconfiguration(telemetry_map, failed_satellite_ids, 1.0)
    }

    pub fn compute_reconfiguration_with_storm(
        &self,
        telemetry_map: &HashMap<u16, TelemetryData>,
        failed_satellite_ids: &[u16],
        drag_multiplier: f64,
    ) -> (ReconfigPlan, Vec<PhaseAdjustment>) {
        self.solve_reconfiguration(telemetry_map, failed_satellite_ids, drag_multiplier)
    }

    fn build_cost_matrix(
        &self,
        sorted_sats: &[&TelemetryData],
        target_spacing: f64,
        drag_multiplier: f64,
        max_phase_deg: f64,
        fuel_fraction: f64,
    ) -> (Vec<Vec<f64>>, usize) {
        let n = sorted_sats.len();
        let mut cost_matrix: Vec<Vec<f64>> = vec![vec![f64::INFINITY; n]; n];

        for i in 0..n {
            let current_phase = (sorted_sats[i].true_anomaly * 180.0 / std::f64::consts::PI) % 360.0;
            for j in 0..n {
                let target_phase = j as f64 * target_spacing;

                let mut delta_phase = target_phase - current_phase;
                if delta_phase > 180.0 {
                    delta_phase -= 360.0;
                }
                if delta_phase < -180.0 {
                    delta_phase += 360.0;
                }

                if delta_phase.abs() > max_phase_deg {
                    continue;
                }

                let dv = self.phase_change_dv(sorted_sats[i].semi_major_axis, delta_phase) * drag_multiplier;
                let fuel = self.compute_fuel_cost(dv);

                if fuel > sorted_sats[i].propellant_remaining * fuel_fraction {
                    continue;
                }

                cost_matrix[i][j] = fuel;
            }
        }

        (cost_matrix, n)
    }

    fn solve_reconfiguration(
        &self,
        telemetry_map: &HashMap<u16, TelemetryData>,
        failed_satellite_ids: &[u16],
        drag_multiplier: f64,
    ) -> (ReconfigPlan, Vec<PhaseAdjustment>) {
        let sats_per_plane = 16u16;

        let failed_set: std::collections::HashSet<u16> =
            failed_satellite_ids.iter().copied().collect();

        let coverage_before = self.compute_coverage(telemetry_map, &std::collections::HashSet::new());
        let coverage_after_failure = self.compute_coverage(telemetry_map, &failed_set);

        let mut planes: HashMap<u16, Vec<&TelemetryData>> = HashMap::new();
        for telemetry in telemetry_map.values() {
            if failed_set.contains(&telemetry.satellite_id) {
                continue;
            }
            let plane = (telemetry.satellite_id - 1) / sats_per_plane;
            planes.entry(plane).or_default().push(telemetry);
        }

        let mut sorted_plane_ids: Vec<u16> = planes.keys().copied().collect();
        let failed_ref = &failed_set;
        sorted_plane_ids.sort_by(|&a, &b| {
            let fail_a = planes[&a].iter().filter(|s| failed_ref.contains(&s.satellite_id)).count();
            let fail_b = planes[&b].iter().filter(|s| failed_ref.contains(&s.satellite_id)).count();
            fail_b.cmp(&fail_a)
        });

        let mut adjustments = Vec::new();
        let mut overall_relaxation = RelaxationLevel::Strict;

        for plane_id in &sorted_plane_ids {
            let sats = &planes[plane_id];
            let mut sorted_sats: Vec<&TelemetryData> = sats.clone();
            sorted_sats.sort_by(|a, b| {
                let pa = (a.true_anomaly * 180.0 / std::f64::consts::PI) % 360.0;
                let pb = (b.true_anomaly * 180.0 / std::f64::consts::PI) % 360.0;
                pa.partial_cmp(&pb).unwrap()
            });

            let num_active = sorted_sats.len();
            let target_spacing = 360.0 / num_active as f64;

            let relaxation_levels = [
                RelaxationLevel::Strict,
                RelaxationLevel::RelaxedFuel,
                RelaxationLevel::RelaxedBoth,
                RelaxationLevel::Emergency,
            ];

            let mut best_assignments: Vec<PhaseAssignment> = Vec::new();
            let mut used_relaxation = RelaxationLevel::Strict;

            for &level in &relaxation_levels {
                let (max_phase_deg, fuel_fraction) = level.params(self.config.max_phase_adjustment_deg);
                let (cost_matrix, n) = self.build_cost_matrix(
                    &sorted_sats, target_spacing, drag_multiplier, max_phase_deg, fuel_fraction,
                );

                let assignments = self.branch_and_bound(&cost_matrix, n);

                if !assignments.is_empty() && assignments.len() == n {
                    best_assignments = assignments;
                    used_relaxation = level;
                    tracing::info!(
                        "Plane {}: feasible solution found at relaxation level {}",
                        plane_id,
                        level.as_str()
                    );
                    break;
                }

                tracing::warn!(
                    "Plane {}: no feasible solution at relaxation level {}, trying next",
                    plane_id,
                    level.as_str()
                );
            }

            if used_relaxation.severity() > overall_relaxation.severity() {
                overall_relaxation = used_relaxation;
            }

            for pa in best_assignments {
                let sat = sorted_sats[pa.satellite_id as usize];
                let target_phase = pa.slot_index as f64 * target_spacing;
                let current_phase = (sat.true_anomaly * 180.0 / std::f64::consts::PI) % 360.0;

                let mut delta_phase = target_phase - current_phase;
                if delta_phase > 180.0 {
                    delta_phase -= 360.0;
                }
                if delta_phase < -180.0 {
                    delta_phase += 360.0;
                }

                if delta_phase.abs() < 0.1 {
                    continue;
                }

                let dv = self.phase_change_dv(sat.semi_major_axis, delta_phase) * drag_multiplier;
                let fuel = self.compute_fuel_cost(dv);
                let execution_hours = self.phase_change_duration(sat.semi_major_axis, delta_phase);

                adjustments.push(PhaseAdjustment {
                    satellite_id: sat.satellite_id,
                    satellite_name: format!("SAT-{:03}", sat.satellite_id),
                    delta_phase_deg: delta_phase,
                    delta_v_m_s: dv,
                    fuel_cost_kg: fuel,
                    execution_time_hours: execution_hours,
                });
            }
        }

        let mut reconfigured_telemetry = telemetry_map.clone();
        for adj in &adjustments {
            if let Some(tel) = reconfigured_telemetry.get_mut(&adj.satellite_id) {
                let phase_rad = adj.delta_phase_deg * std::f64::consts::PI / 180.0;
                tel.true_anomaly = (tel.true_anomaly + phase_rad) % (2.0 * std::f64::consts::PI);
            }
        }

        let coverage_after = self.compute_coverage(&reconfigured_telemetry, &failed_set);

        let total_dv: f64 = adjustments.iter().map(|a| a.delta_v_m_s).sum();
        let total_fuel: f64 = adjustments.iter().map(|a| a.fuel_cost_kg).sum();
        let total_time: f64 = adjustments.iter().map(|a| a.execution_time_hours).fold(0.0_f64, |a, b| a.max(b));

        let failed_ids_str = failed_satellite_ids
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(",");

        let plan = ReconfigPlan {
            plan_id: Uuid::new_v4(),
            timestamp: Utc::now(),
            failed_satellite_ids: failed_ids_str,
            total_phase_adjustments: adjustments.len() as u32,
            coverage_before_pct: coverage_after_failure,
            coverage_after_pct: coverage_after,
            total_dv_m_s: total_dv,
            total_fuel_kg: total_fuel,
            execution_time_hours: total_time,
            status: "computed".to_string(),
            relaxation_level: overall_relaxation.as_str().to_string(),
        };

        (plan, adjustments)
    }

    fn branch_and_bound(&self, cost_matrix: &Vec<Vec<f64>>, n: usize) -> Vec<PhaseAssignment> {
        let initial_remaining_sats: Vec<usize> = (0..n).collect();
        let initial_remaining_slots: Vec<usize> = (0..n).collect();
        let initial_bound = self.compute_lower_bound(cost_matrix, &initial_remaining_sats, &initial_remaining_slots);

        let root = BBNode {
            assignments: Vec::new(),
            bound: initial_bound,
            remaining_sats: initial_remaining_sats,
            remaining_slots: initial_remaining_slots,
        };

        let mut best_cost = f64::INFINITY;
        let mut best_assignments: Vec<PhaseAssignment> = Vec::new();
        let mut stack: Vec<BBNode> = vec![root];

        while let Some(node) = stack.pop() {
            if node.bound >= best_cost {
                continue;
            }

            if node.remaining_sats.is_empty() {
                let total: f64 = node.assignments.iter().map(|a| {
                    cost_matrix[a.satellite_id as usize][a.slot_index]
                }).sum();
                if total < best_cost {
                    best_cost = total;
                    best_assignments = node.assignments;
                }
                continue;
            }

            let sat_idx = node.remaining_sats[0];
            let mut children: Vec<BBNode> = Vec::new();

            for &slot_idx in &node.remaining_slots {
                let cost = cost_matrix[sat_idx][slot_idx];
                if cost.is_infinite() {
                    continue;
                }

                let current_total: f64 = node.assignments.iter().map(|a| {
                    cost_matrix[a.satellite_id as usize][a.slot_index]
                }).sum::<f64>() + cost;

                if current_total >= best_cost {
                    continue;
                }

                let mut new_assignments = node.assignments.clone();
                new_assignments.push(PhaseAssignment {
                    satellite_id: sat_idx as u16,
                    slot_index: slot_idx,
                    delta_phase_deg: 0.0,
                });

                let mut new_remaining_sats = node.remaining_sats.clone();
                new_remaining_sats.remove(0);

                let mut new_remaining_slots = node.remaining_slots.clone();
                if let Some(pos) = new_remaining_slots.iter().position(|&s| s == slot_idx) {
                    new_remaining_slots.remove(pos);
                }

                let lb = self.compute_lower_bound(cost_matrix, &new_remaining_sats, &new_remaining_slots);
                let bound = current_total + lb;

                if bound >= best_cost {
                    continue;
                }

                children.push(BBNode {
                    assignments: new_assignments,
                    bound,
                    remaining_sats: new_remaining_sats,
                    remaining_slots: new_remaining_slots,
                });
            }

            children.sort_by(|a, b| a.bound.partial_cmp(&b.bound).unwrap());
            for child in children.into_iter().rev() {
                stack.push(child);
            }
        }

        best_assignments
    }

    fn compute_lower_bound(
        &self,
        cost_matrix: &Vec<Vec<f64>>,
        remaining_sats: &[usize],
        remaining_slots: &[usize],
    ) -> f64 {
        if remaining_sats.is_empty() {
            return 0.0;
        }

        let mut lb = 0.0;
        for &sat in remaining_sats {
            let min_cost = remaining_slots.iter()
                .map(|&slot| cost_matrix[sat][slot])
                .fold(f64::INFINITY, |a, b| a.min(b));
            if min_cost.is_infinite() {
                return f64::INFINITY;
            }
            lb += min_cost;
        }
        lb
    }

    pub(crate) fn phase_change_dv(&self, sma: f64, delta_phase_deg: f64) -> f64 {
        let v_circ = (MU_EARTH / sma).sqrt() * 1000.0;
        let period_s = 2.0 * std::f64::consts::PI * (sma.powi(3) / MU_EARTH).sqrt();
        let phase_time_s = (delta_phase_deg.abs() / 360.0) * period_s;

        let drift_alt = if delta_phase_deg > 0.0 { 5.0 } else { -5.0 };
        let drift_sma = sma + drift_alt;
        let drift_period = 2.0 * std::f64::consts::PI * (drift_sma.powi(3) / MU_EARTH).sqrt();
        let phase_rate = 360.0 * (1.0 / drift_period - 1.0 / period_s);

        if phase_rate.abs() < 1e-10 {
            return 0.0;
        }

        let time_to_drift = (delta_phase_deg.abs() / phase_rate.abs()).abs();

        let dv_hohmann = v_circ * (1.0 - (2.0 * sma / (sma + drift_sma)).sqrt()).abs();
        let total_dv = 2.0 * dv_hohmann;

        total_dv.min(50.0)
    }

    pub(crate) fn phase_change_duration(&self, sma: f64, delta_phase_deg: f64) -> f64 {
        let drift_alt = 5.0;
        let drift_sma = sma + drift_alt;
        let period_s = 2.0 * std::f64::consts::PI * (sma.powi(3) / MU_EARTH).sqrt();
        let drift_period = 2.0 * std::f64::consts::PI * (drift_sma.powi(3) / MU_EARTH).sqrt();
        let phase_rate = 360.0 * (1.0 / drift_period - 1.0 / period_s);

        if phase_rate.abs() < 1e-10 {
            return 24.0;
        }

        (delta_phase_deg.abs() / phase_rate.abs()) / 3600.0
    }

    pub(crate) fn compute_fuel_cost(&self, dv_m_s: f64) -> f64 {
        if dv_m_s <= 0.0 {
            return 0.0;
        }
        let dv_km_s = dv_m_s / 1000.0;
        self.optimizer_config.dry_mass_kg
            * (1.0 - (1.0 - dv_km_s / (self.optimizer_config.isp_seconds * self.optimizer_config.g0_km_s2)).exp())
    }

    pub(crate) fn compute_coverage(
        &self,
        telemetry_map: &HashMap<u16, TelemetryData>,
        failed_set: &std::collections::HashSet<u16>,
    ) -> f64 {
        let resolution = self.config.coverage_grid_resolution_deg;
        let min_elev_rad = self.config.min_elevation_deg * std::f64::consts::PI / 180.0;

        let mut grid_points = 0u32;
        let mut covered_points = 0u32;

        for lat_deg in (-80i32..=80).step_by(resolution as usize) {
            let lat = lat_deg as f64;
            let lat_rad = lat * std::f64::consts::PI / 180.0;
            let cos_lat = lat_rad.cos();
            if cos_lat < 0.01 {
                continue;
            }

            let lon_step = (resolution / cos_lat).max(resolution) as i32;
            for lon_deg in (-180..180).step_by(lon_step as usize) {
                grid_points += 1;

                let lon = lon_deg as f64 * std::f64::consts::PI / 180.0;
                let lat_r = lat_rad;

                let gx = RE_EARTH * cos_lat * lon.cos();
                let gy = RE_EARTH * cos_lat * lon.sin();
                let gz = RE_EARTH * lat_r.sin();

                for telemetry in telemetry_map.values() {
                    if failed_set.contains(&telemetry.satellite_id) {
                        continue;
                    }

                    let dx = telemetry.position_x - gx;
                    let dy = telemetry.position_y - gy;
                    let dz = telemetry.position_z - gz;
                    let dist = (dx * dx + dy * dy + dz * dz).sqrt();

                    let sat_alt = telemetry.semi_major_axis - RE_EARTH;
                    let earth_center_dist = (gx * gx + gy * gy + gz * gz).sqrt();
                    let nadir_angle = ((earth_center_dist / dist).min(1.0)).acos();

                    if nadir_angle < std::f64::consts::PI / 2.0 - min_elev_rad {
                        covered_points += 1;
                        break;
                    }
                }
            }
        }

        if grid_points == 0 {
            return 0.0;
        }

        (covered_points as f64 / grid_points as f64) * 100.0
    }
}
