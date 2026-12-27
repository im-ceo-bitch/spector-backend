-- Apply explicitly to a dedicated Lab database/schema, as its non-superuser owner.
-- Never run with passenger/production credentials. This is NOT a Core migration.
BEGIN;
CREATE SCHEMA IF NOT EXISTS spector_lab;
REVOKE ALL ON SCHEMA spector_lab FROM PUBLIC;
CREATE TABLE IF NOT EXISTS spector_lab.schema_version (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    version integer NOT NULL CHECK (version > 0)
);
INSERT INTO spector_lab.schema_version (singleton, version) VALUES (true, 1)
ON CONFLICT (singleton) DO NOTHING;
CREATE TABLE IF NOT EXISTS spector_lab.runs (
    run_id uuid PRIMARY KEY,
    scenario jsonb NOT NULL CHECK (octet_length(scenario::text) <= 262144),
    scenario_sha256 text NOT NULL CHECK (scenario_sha256 ~ '^[a-f0-9]{64}$'),
    scenario_name text NOT NULL CHECK (octet_length(scenario_name) BETWEEN 1 AND 120),
    seed bigint NOT NULL CHECK (seed BETWEEN 0 AND 9007199254740991),
    fleet_size integer NOT NULL CHECK (fleet_size BETWEEN 1 AND 100000),
    total_requests bigint NOT NULL CHECK (total_requests BETWEEN 1 AND 1000000),
    processed_requests bigint NOT NULL DEFAULT 0 CHECK (processed_requests >= 0 AND processed_requests <= total_requests),
    status text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued','running','completed','failed','cancelled')),
    cancellation_requested boolean NOT NULL DEFAULT false,
    created_at_ms bigint NOT NULL DEFAULT ((extract(epoch FROM clock_timestamp()) * 1000)::bigint),
    started_at_ms bigint,
    finished_at_ms bigint,
    attempt uuid,
    submitted_build text NOT NULL,
    execution_build text,
    report jsonb CHECK (report IS NULL OR octet_length(report::text) <= 524288),
    error_code text,
    CHECK ((status = 'completed') = (report IS NOT NULL)),
    CHECK ((status = 'failed') = (error_code IS NOT NULL)),
    CHECK ((status IN ('completed','failed','cancelled')) = (finished_at_ms IS NOT NULL)),
    CHECK (status <> 'completed' OR processed_requests = total_requests),
    CHECK (status <> 'running' OR (attempt IS NOT NULL AND started_at_ms IS NOT NULL)),
    CHECK (status <> 'queued' OR (attempt IS NULL AND started_at_ms IS NULL))
);
-- Secondary defense: even an incorrectly deployed duplicate worker cannot mark
-- two jobs running. The worker also holds a PostgreSQL advisory lock.
CREATE UNIQUE INDEX IF NOT EXISTS lab_one_running ON spector_lab.runs ((status)) WHERE status = 'running';
CREATE INDEX IF NOT EXISTS lab_queue ON spector_lab.runs (created_at_ms, run_id) WHERE status = 'queued';
REVOKE ALL ON ALL TABLES IN SCHEMA spector_lab FROM PUBLIC;
COMMIT;
