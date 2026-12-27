-- Separate high-frequency telemetry from the ordered business event journal.
-- Every key is tenant-qualified. The vehicle row is also the per-vehicle write lock.
CREATE TABLE spector_telemetry_vehicles (
    tenant_id UUID NOT NULL,
    vehicle_id UUID NOT NULL,
    latest_sample_id UUID,
    latest_recorded_at_ms BIGINT,
    latest_position POINT,
    PRIMARY KEY (tenant_id, vehicle_id),
    CHECK ((latest_sample_id IS NULL AND latest_recorded_at_ms IS NULL AND latest_position IS NULL)
        OR (latest_sample_id IS NOT NULL AND latest_recorded_at_ms IS NOT NULL AND latest_position IS NOT NULL))
);
CREATE TABLE spector_telemetry_samples (
    tenant_id UUID NOT NULL,
    vehicle_id UUID NOT NULL,
    sample_id UUID NOT NULL,
    recorded_at_ms BIGINT NOT NULL CHECK (recorded_at_ms > 0),
    received_at_ms BIGINT NOT NULL CHECK (received_at_ms > 0),
    lon DOUBLE PRECISION NOT NULL CHECK (lon BETWEEN 33 AND 57),
    lat DOUBLE PRECISION NOT NULL CHECK (lat BETWEEN 15 AND 34),
    accuracy_m DOUBLE PRECISION NOT NULL CHECK (accuracy_m BETWEEN 0.01 AND 10000),
    speed_mps DOUBLE PRECISION CHECK (speed_mps BETWEEN 0 AND 100),
    heading_deg DOUBLE PRECISION CHECK (heading_deg >= 0 AND heading_deg < 360),
    disposition TEXT NOT NULL CHECK (disposition IN ('published','historical','low_accuracy','implausible_jump')),
    inferred_speed_mps DOUBLE PRECISION CHECK (inferred_speed_mps BETWEEN 0 AND 70),
    PRIMARY KEY (tenant_id, vehicle_id, sample_id),
    FOREIGN KEY (tenant_id, vehicle_id)
        REFERENCES spector_telemetry_vehicles(tenant_id, vehicle_id),
    CHECK (disposition = 'published' OR inferred_speed_mps IS NULL)
);
ALTER TABLE spector_telemetry_vehicles ADD CONSTRAINT spector_telemetry_latest_fk
    FOREIGN KEY (tenant_id, vehicle_id, latest_sample_id)
    REFERENCES spector_telemetry_samples(tenant_id, vehicle_id, sample_id);
CREATE INDEX spector_telemetry_history_idx
    ON spector_telemetry_samples (tenant_id, vehicle_id, recorded_at_ms, sample_id);
CREATE INDEX spector_telemetry_retention_idx
    ON spector_telemetry_samples (recorded_at_ms, received_at_ms);
CREATE INDEX spector_telemetry_vehicle_time_idx
    ON spector_telemetry_vehicles (tenant_id, latest_recorded_at_ms)
    WHERE latest_sample_id IS NOT NULL;
CREATE INDEX spector_telemetry_vehicle_geo_idx
    ON spector_telemetry_vehicles USING GIST (latest_position)
    WHERE latest_sample_id IS NOT NULL;
CREATE INDEX spector_telemetry_vehicle_retention_idx
    ON spector_telemetry_vehicles (latest_recorded_at_ms)
    WHERE latest_sample_id IS NOT NULL;
