use anyhow::Result;
use clickhouse::Client;

use crate::models::{CollisionAlert, DebrisData, EolReport, OrbitManeuver, PropellantHistory, ReconfigPlan, SolarStormEvent, TelemetryData, TleData};

#[derive(Clone)]
pub struct ClickHouseClient {
    client: Client,
}

impl ClickHouseClient {
    pub fn new(url: &str, database: &str) -> Self {
        let client = Client::default()
            .with_url(url)
            .with_database(database);
        Self { client }
    }

    pub async fn insert_telemetry(&self, data: &TelemetryData) -> Result<()> {
        let mut insert = self.client.insert::<TelemetryData>("telemetry")?;
        insert.write(data).await?;
        insert.end().await?;
        Ok(())
    }

    pub async fn insert_telemetry_batch(&self, data: &[TelemetryData]) -> Result<()> {
        let mut insert = self.client.insert::<TelemetryData>("telemetry")?;
        for item in data {
            insert.write(item).await?;
        }
        insert.end().await?;
        Ok(())
    }

    pub async fn insert_tle(&self, data: &TleData) -> Result<()> {
        let mut insert = self.client.insert::<TleData>("tle_data")?;
        insert.write(data).await?;
        insert.end().await?;
        Ok(())
    }

    pub async fn insert_collision_alert(&self, alert: &CollisionAlert) -> Result<()> {
        let mut insert = self.client.insert::<CollisionAlert>("collision_alerts")?;
        insert.write(alert).await?;
        insert.end().await?;
        Ok(())
    }

    pub async fn insert_orbit_maneuver(&self, maneuver: &OrbitManeuver) -> Result<()> {
        let mut insert = self.client.insert::<OrbitManeuver>("orbit_maneuvers")?;
        insert.write(maneuver).await?;
        insert.end().await?;
        Ok(())
    }

    pub async fn insert_propellant_history(&self, data: &PropellantHistory) -> Result<()> {
        let mut insert = self.client.insert::<PropellantHistory>("propellant_history")?;
        insert.write(data).await?;
        insert.end().await?;
        Ok(())
    }

    pub async fn get_latest_telemetry(&self, satellite_id: u16) -> Result<Option<TelemetryData>> {
        let rows = self.client
            .query("SELECT ?fields FROM telemetry WHERE satellite_id = ? ORDER BY timestamp DESC LIMIT 1")
            .bind(satellite_id)
            .fetch_all::<TelemetryData>()
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn get_telemetry_history(&self, satellite_id: u16, hours: u32) -> Result<Vec<TelemetryData>> {
        let rows = self.client
            .query("SELECT ?fields FROM telemetry WHERE satellite_id = ? AND timestamp >= now() - INTERVAL ? HOUR ORDER BY timestamp")
            .bind(satellite_id)
            .bind(hours)
            .fetch_all::<TelemetryData>()
            .await?;
        Ok(rows)
    }

    pub async fn get_propellant_history(&self, satellite_id: u16, hours: u32) -> Result<Vec<PropellantHistory>> {
        let rows = self.client
            .query("SELECT ?fields FROM propellant_history WHERE satellite_id = ? AND timestamp >= now() - INTERVAL ? HOUR ORDER BY timestamp")
            .bind(satellite_id)
            .bind(hours)
            .fetch_all::<PropellantHistory>()
            .await?;
        Ok(rows)
    }

    pub async fn get_active_alerts(&self) -> Result<Vec<CollisionAlert>> {
        let rows = self.client
            .query("SELECT ?fields FROM collision_alerts WHERE status = 'active' ORDER BY timestamp DESC")
            .fetch_all::<CollisionAlert>()
            .await?;
        Ok(rows)
    }

    pub async fn get_all_latest_telemetry(&self) -> Result<Vec<TelemetryData>> {
        let rows = self.client
            .query(
                "SELECT ?fields FROM telemetry \
                 WHERE (satellite_id, timestamp) IN (\
                   SELECT satellite_id, max(timestamp) \
                   FROM telemetry \
                   GROUP BY satellite_id\
                 ) \
                 ORDER BY satellite_id",
            )
            .fetch_all::<TelemetryData>()
            .await?;
        Ok(rows)
    }

    pub async fn get_tle_data(&self, satellite_id: u16) -> Result<Option<TleData>> {
        let rows = self.client
            .query("SELECT ?fields FROM tle_data WHERE satellite_id = ? ORDER BY timestamp DESC LIMIT 1")
            .bind(satellite_id)
            .fetch_all::<TleData>()
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn insert_debris(&self, data: &DebrisData) -> Result<()> {
        let mut insert = self.client.insert::<DebrisData>("debris_catalog")?;
        insert.write(data).await?;
        insert.end().await?;
        Ok(())
    }

    pub async fn insert_eol_report(&self, report: &EolReport) -> Result<()> {
        let mut insert = self.client.insert::<EolReport>("eol_reports")?;
        insert.write(report).await?;
        insert.end().await?;
        Ok(())
    }

    pub async fn insert_reconfig_plan(&self, plan: &ReconfigPlan) -> Result<()> {
        let mut insert = self.client.insert::<ReconfigPlan>("reconfig_plans")?;
        insert.write(plan).await?;
        insert.end().await?;
        Ok(())
    }

    pub async fn insert_solar_storm_event(&self, event: &SolarStormEvent) -> Result<()> {
        let mut insert = self.client.insert::<SolarStormEvent>("solar_storm_events")?;
        insert.write(event).await?;
        insert.end().await?;
        Ok(())
    }

    pub async fn get_debris_catalog(&self) -> Result<Vec<DebrisData>> {
        let rows = self.client
            .query("SELECT ?fields FROM debris_catalog ORDER BY timestamp DESC LIMIT 500")
            .fetch_all::<DebrisData>()
            .await?;
        Ok(rows)
    }

    pub async fn get_eol_reports(&self, satellite_id: Option<u16>) -> Result<Vec<EolReport>> {
        let rows = if let Some(id) = satellite_id {
            self.client
                .query("SELECT ?fields FROM eol_reports WHERE satellite_id = ? ORDER BY timestamp DESC LIMIT 10")
                .bind(id)
                .fetch_all::<EolReport>()
                .await?
        } else {
            self.client
                .query("SELECT ?fields FROM eol_reports ORDER BY timestamp DESC LIMIT 50")
                .fetch_all::<EolReport>()
                .await?
        };
        Ok(rows)
    }

    pub async fn get_latest_eol_report(&self, satellite_id: u16) -> Result<Option<EolReport>> {
        let rows = self.client
            .query("SELECT ?fields FROM eol_reports WHERE satellite_id = ? ORDER BY timestamp DESC LIMIT 1")
            .bind(satellite_id)
            .fetch_all::<EolReport>()
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn get_reconfig_plans(&self) -> Result<Vec<ReconfigPlan>> {
        let rows = self.client
            .query("SELECT ?fields FROM reconfig_plans ORDER BY timestamp DESC LIMIT 20")
            .fetch_all::<ReconfigPlan>()
            .await?;
        Ok(rows)
    }

    pub async fn get_solar_storm_events(&self) -> Result<Vec<SolarStormEvent>> {
        let rows = self.client
            .query("SELECT ?fields FROM solar_storm_events ORDER BY timestamp DESC LIMIT 20")
            .fetch_all::<SolarStormEvent>()
            .await?;
        Ok(rows)
    }

    pub async fn count_debris(&self) -> Result<u64> {
        let rows = self.client
            .query("SELECT count() as cnt FROM debris_catalog")
            .fetch_one::<CountResult>()
            .await?;
        Ok(rows.cnt)
    }
}

#[derive(clickhouse::Row, serde::Deserialize)]
struct CountResult {
    cnt: u64,
}
