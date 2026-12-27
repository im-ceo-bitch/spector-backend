-- Append-only CORE-02 migration. Legacy sessions remain supported; enrollment
-- is explicit. Physical claims survive shift expiry and server restart.
CREATE TABLE spector_fleet_channel_states (
    tenant_id UUID NOT NULL,
    vehicle_id UUID NOT NULL,
    driver_id UUID NOT NULL,
    session_id UUID NOT NULL,
    fleet_id UUID NOT NULL,
    revision BIGINT NOT NULL CHECK (revision >= 1),
    state TEXT NOT NULL CHECK (state IN ('available','unknown','unavailable','claimed')),
    observed_at_ms BIGINT NOT NULL CHECK (observed_at_ms > 0),
    received_at_ms BIGINT NOT NULL CHECK (received_at_ms >= observed_at_ms),
    signal_until_ms BIGINT NOT NULL CHECK (signal_until_ms = observed_at_ms + 30000),
    claim_id UUID,
    snapshot JSONB NOT NULL CHECK (jsonb_typeof(snapshot) = 'object'),
    PRIMARY KEY (tenant_id,vehicle_id),
    FOREIGN KEY (tenant_id,session_id,fleet_id,driver_id,vehicle_id)
      REFERENCES spector_fleet_sessions(tenant_id,id,fleet_id,driver_id,vehicle_id),
    CHECK (received_at_ms < signal_until_ms),
    CHECK (state <> 'claimed' OR claim_id IS NOT NULL),
    CHECK (state <> 'available' OR claim_id IS NULL),
    CHECK (claim_id IS NULL OR claim_id <> '00000000-0000-0000-0000-000000000000'),
    CHECK ((snapshot->>'revision')::bigint IS NOT DISTINCT FROM revision),
    CHECK (snapshot->>'state' IS NOT DISTINCT FROM state),
    CHECK ((snapshot->'identity'->>'vehicle_id')::uuid IS NOT DISTINCT FROM vehicle_id),
    CHECK ((snapshot->'identity'->>'driver_id')::uuid IS NOT DISTINCT FROM driver_id),
    CHECK ((snapshot->'identity'->>'id')::uuid IS NOT DISTINCT FROM session_id),
    CHECK ((snapshot->'identity'->>'fleet_id')::uuid IS NOT DISTINCT FROM fleet_id),
    CHECK ((snapshot->>'observed_at_ms')::bigint IS NOT DISTINCT FROM observed_at_ms),
    CHECK ((snapshot->>'received_at_ms')::bigint IS NOT DISTINCT FROM received_at_ms),
    CHECK ((snapshot->>'signal_until_ms')::bigint IS NOT DISTINCT FROM signal_until_ms),
    CHECK ((snapshot->'claim'->>'claim_id')::uuid IS NOT DISTINCT FROM claim_id)
);
CREATE UNIQUE INDEX spector_channel_active_driver ON spector_fleet_channel_states(tenant_id,driver_id) WHERE claim_id IS NOT NULL;
CREATE UNIQUE INDEX spector_channel_active_claim ON spector_fleet_channel_states(tenant_id,claim_id) WHERE claim_id IS NOT NULL;
CREATE INDEX spector_channel_driver ON spector_fleet_channel_states(tenant_id,driver_id);
CREATE TABLE spector_fleet_channel_events (
    tenant_id UUID NOT NULL,
    event_id UUID NOT NULL CHECK(event_id <> '00000000-0000-0000-0000-000000000000'),
    vehicle_id UUID NOT NULL,
    session_id UUID NOT NULL,
    revision BIGINT NOT NULL CHECK(revision>=1),
    request JSONB NOT NULL CHECK(jsonb_typeof(request)='object'),
    result JSONB NOT NULL CHECK(jsonb_typeof(result)='object'),
    PRIMARY KEY(tenant_id,event_id),
    UNIQUE(tenant_id,vehicle_id,revision),
    FOREIGN KEY(tenant_id,vehicle_id) REFERENCES spector_fleet_channel_states(tenant_id,vehicle_id),
    FOREIGN KEY(tenant_id,session_id) REFERENCES spector_fleet_sessions(tenant_id,id),
    CHECK ((request->>'event_id')::uuid IS NOT DISTINCT FROM event_id),
    CHECK ((result->>'revision')::bigint IS NOT DISTINCT FROM revision),
    CHECK ((result->'identity'->>'vehicle_id')::uuid IS NOT DISTINCT FROM vehicle_id),
    CHECK ((result->'identity'->>'id')::uuid IS NOT DISTINCT FROM session_id)
);
-- One externally supplied claim ID per tenant, forever; replay uses event ID.
CREATE UNIQUE INDEX spector_channel_claim_history ON spector_fleet_channel_events
(tenant_id, ((request->'action'->>'claim_id')::uuid))
WHERE request->'action'->>'kind'='claim';
-- Single predicate used by shortlist and final transactional candidate check.
-- A managed vehicle needs a fresh signal for this exact shift; a physical
-- claim or unresolved state also follows the driver across shift changes.
CREATE FUNCTION spector_fleet_channel_blocked(t UUID, d UUID, v UUID, s UUID, at_ms BIGINT)
RETURNS BOOLEAN LANGUAGE SQL STABLE SECURITY INVOKER AS $$
    SELECT EXISTS (
        SELECT 1 FROM public.spector_fleet_channel_states c
        WHERE c.tenant_id=t AND (
            (c.vehicle_id=v AND (
                c.state<>'available' OR c.claim_id IS NOT NULL OR
                c.driver_id<>d OR c.session_id<>s OR
                c.observed_at_ms>at_ms OR c.received_at_ms>at_ms OR c.signal_until_ms<=at_ms
            )) OR
            (c.driver_id=d AND (c.state<>'available' OR c.claim_id IS NOT NULL))
        )
    )
$$;
