-- Versioned, tenant-bound positioning policy and privacy-reduced offline demand.
-- Neither table contains raw passenger or vehicle traces.
CREATE TABLE spector_positioning_policies(
    tenant_id UUID NOT NULL,
    policy_id TEXT NOT NULL CHECK(policy_id ~ '^[A-Za-z0-9_.:-]{1,80}$'),
    version BIGINT NOT NULL CHECK(version BETWEEN 1 AND 4294967295),
    mode TEXT NOT NULL CHECK(mode IN ('sandbox','production')),
    policy JSONB NOT NULL CHECK(jsonb_typeof(policy)='object'),
    published_at_ms BIGINT NOT NULL CHECK(published_at_ms>0),
    PRIMARY KEY(tenant_id,policy_id,version),
    CHECK(policy->'reference'->>'policy_id' IS NOT DISTINCT FROM policy_id),
    CHECK((policy->'reference'->>'version')::bigint IS NOT DISTINCT FROM version)
);
CREATE TABLE spector_offline_demand(
    tenant_id UUID NOT NULL,
    market TEXT NOT NULL CHECK(market ~ '^[A-Za-z0-9_.:-]{1,80}$'),
    service_class TEXT NOT NULL,
    zone_id TEXT NOT NULL CHECK(zone_id ~ '^[A-Za-z0-9_.:-]{1,80}$'),
    slot_start_ms BIGINT NOT NULL CHECK(slot_start_ms>0 AND slot_start_ms%1800000=0),
    mode TEXT NOT NULL CHECK(mode IN ('sandbox','production')),
    zone JSONB NOT NULL CHECK(jsonb_typeof(zone)='object'),
    coverage TEXT NOT NULL CHECK(coverage IN ('complete_requests','served_only')),
    observed_count INTEGER NOT NULL CHECK(observed_count BETWEEN 0 AND 20000),
    evidence_ref TEXT NOT NULL CHECK(evidence_ref ~ '^[A-Za-z0-9_.:-]{1,80}$'),
    policy_id TEXT NOT NULL,
    version BIGINT NOT NULL,
    recorded_at_ms BIGINT NOT NULL CHECK(recorded_at_ms>=slot_start_ms AND recorded_at_ms-slot_start_ms>=1800000),
    PRIMARY KEY(tenant_id,market,service_class,zone_id,slot_start_ms),
    FOREIGN KEY(tenant_id,policy_id,version) REFERENCES spector_positioning_policies(tenant_id,policy_id,version),
    CHECK(zone->>'id' IS NOT DISTINCT FROM zone_id)
);
CREATE INDEX spector_offline_slot ON spector_offline_demand(tenant_id,market,service_class,slot_start_ms);

-- Bounded current requested-demand census; historical trip intake index is unchanged.
CREATE INDEX spector_positioning_pending ON spector_trips(tenant_id,(request->>'service_class'),id) WHERE state='requested';
