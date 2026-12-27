-- Bounded window reads include all dispositions; do not filter out rejected fixes.
CREATE INDEX spector_telemetry_traffic_window_idx
    ON spector_telemetry_samples (tenant_id, recorded_at_ms, vehicle_id, sample_id);
-- One rolling release per tenant + graph fingerprint. Replacement is atomic.
CREATE TABLE spector_traffic_snapshots (
    tenant_id UUID NOT NULL,
    graph_sha256 TEXT NOT NULL CHECK (graph_sha256 ~ '^[0-9a-f]{64}$'),
    as_of_ms BIGINT NOT NULL CHECK (as_of_ms > 300000),
    meta JSONB NOT NULL CHECK (jsonb_typeof(meta) = 'object'),
    PRIMARY KEY (tenant_id, graph_sha256)
);
CREATE TABLE spector_traffic_edges (
    tenant_id UUID NOT NULL,
    graph_sha256 TEXT NOT NULL,
    edge_id BIGINT NOT NULL CHECK (edge_id BETWEEN 0 AND 4294967295),
    speed_kmh DOUBLE PRECISION NOT NULL CHECK (speed_kmh BETWEEN 1 AND 180),
    distinct_vehicles INTEGER NOT NULL CHECK (distinct_vehicles BETWEEN 3 AND 100000),
    sample_pairs INTEGER NOT NULL CHECK (sample_pairs BETWEEN distinct_vehicles AND 100000),
    PRIMARY KEY (tenant_id, graph_sha256, edge_id),
    FOREIGN KEY (tenant_id, graph_sha256)
        REFERENCES spector_traffic_snapshots (tenant_id, graph_sha256) ON DELETE CASCADE
);
