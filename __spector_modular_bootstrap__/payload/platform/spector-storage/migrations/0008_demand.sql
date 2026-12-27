-- An attestation is immutable for a tenant/slot and bound to the deployment mode.
CREATE TABLE spector_demand_coverage (
    tenant_id UUID NOT NULL,
    slot_start_ms BIGINT NOT NULL CHECK (slot_start_ms>0 AND slot_start_ms%1800000=0),
    evidence_ref TEXT NOT NULL CHECK (evidence_ref ~ '^[A-Za-z0-9_.:-]{1,80}$'),
    mode TEXT NOT NULL CHECK (mode IN ('sandbox','production')),
    recorded_at_ms BIGINT NOT NULL CHECK (recorded_at_ms>=slot_start_ms AND recorded_at_ms-slot_start_ms>=1800000),
    PRIMARY KEY(tenant_id,slot_start_ms)
);
-- One immutable creation per trip, independent of subsequent lifecycle transitions.
CREATE INDEX spector_trip_demand_window
    ON spector_trips(tenant_id,(request->>'service_class'),created_at_ms,id);
