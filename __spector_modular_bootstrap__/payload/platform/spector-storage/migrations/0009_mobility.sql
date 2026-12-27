-- Immutable, tenant-local operator policies with irreversible retirement.
CREATE TABLE spector_mobility_policies (
    tenant_id UUID NOT NULL,
    id UUID NOT NULL CHECK(id<>'00000000-0000-0000-0000-000000000000'),
    code TEXT NOT NULL CHECK(code ~ '^[A-Za-z0-9_.:-]{1,80}$'),
    version BIGINT NOT NULL CHECK(version>=1),
    valid_from_ms BIGINT NOT NULL CHECK(valid_from_ms>0),
    valid_until_ms BIGINT NOT NULL CHECK(valid_until_ms>valid_from_ms),
    published_at_ms BIGINT NOT NULL CHECK(published_at_ms>0),
    retired_at_ms BIGINT,
    policy JSONB NOT NULL CHECK(jsonb_typeof(policy)='object'),
    PRIMARY KEY(tenant_id,id),
    UNIQUE(tenant_id,code,version),
    CHECK(retired_at_ms IS NULL OR retired_at_ms>=published_at_ms),
    CHECK(policy->>'id' IS NOT NULL AND policy->>'id'=id::text AND policy->>'code'=code AND (policy->>'version')::bigint=version)
);
CREATE INDEX spector_mobility_policy_code ON spector_mobility_policies(tenant_id,code,valid_from_ms,valid_until_ms);
CREATE TABLE spector_airport_tickets (
    tenant_id UUID NOT NULL,
    id UUID NOT NULL CHECK(id<>'00000000-0000-0000-0000-000000000000'),
    policy_id UUID NOT NULL,
    session_id UUID NOT NULL,
    fleet_id UUID NOT NULL,
    driver_id UUID NOT NULL,
    vehicle_id UUID NOT NULL,
    admission JSONB NOT NULL CHECK(jsonb_typeof(admission)='object'),
    -- DB sequence determines order while policy row locks serialize admission.
    fifo_seq BIGINT GENERATED ALWAYS AS IDENTITY,
    joined_at_ms BIGINT NOT NULL CHECK(joined_at_ms>0),
    expires_at_ms BIGINT NOT NULL CHECK(expires_at_ms>joined_at_ms),
    updated_at_ms BIGINT NOT NULL CHECK(updated_at_ms>=joined_at_ms),
    state TEXT NOT NULL CHECK(state IN ('waiting','withdrawn','claimed','expired')),
    claimed_trip_id UUID,
    PRIMARY KEY(tenant_id,id),
    FOREIGN KEY(tenant_id,policy_id) REFERENCES spector_mobility_policies(tenant_id,id),
    FOREIGN KEY(tenant_id,session_id,fleet_id,driver_id,vehicle_id)
      REFERENCES spector_fleet_sessions(tenant_id,id,fleet_id,driver_id,vehicle_id),
    FOREIGN KEY(tenant_id,claimed_trip_id) REFERENCES spector_trips(tenant_id,id),
    CHECK((state='claimed')=(claimed_trip_id IS NOT NULL)),
    CHECK(admission->>'ticket_id' IS NOT NULL AND admission->>'ticket_id'=id::text AND admission->>'session_id'=session_id::text)
);
CREATE INDEX spector_airport_fifo ON spector_airport_tickets(tenant_id,policy_id,fifo_seq) WHERE state='waiting';
CREATE UNIQUE INDEX spector_airport_wait_session ON spector_airport_tickets(tenant_id,session_id) WHERE state='waiting';
CREATE UNIQUE INDEX spector_airport_wait_driver ON spector_airport_tickets(tenant_id,driver_id) WHERE state='waiting';
CREATE UNIQUE INDEX spector_airport_wait_vehicle ON spector_airport_tickets(tenant_id,vehicle_id) WHERE state='waiting';
CREATE TABLE spector_airport_claims (
    tenant_id UUID NOT NULL,
    policy_id UUID NOT NULL,
    claim_id UUID NOT NULL CHECK(claim_id<>'00000000-0000-0000-0000-000000000000'),
    ticket_id UUID NOT NULL,
    trip_id UUID NOT NULL,
    request JSONB NOT NULL CHECK(jsonb_typeof(request)='object'),
    decision JSONB NOT NULL CHECK(jsonb_typeof(decision)='object'),
    committed_at_ms BIGINT NOT NULL CHECK(committed_at_ms>0),
    PRIMARY KEY(tenant_id,policy_id,claim_id),
    UNIQUE(tenant_id,ticket_id),
    FOREIGN KEY(tenant_id,policy_id) REFERENCES spector_mobility_policies(tenant_id,id),
    FOREIGN KEY(tenant_id,ticket_id) REFERENCES spector_airport_tickets(tenant_id,id),
    FOREIGN KEY(tenant_id,trip_id) REFERENCES spector_trips(tenant_id,id),
    CHECK(request->>'claim_id' IS NOT NULL AND request->>'claim_id'=claim_id::text
      AND request->>'trip_id'=trip_id::text AND request->>'expected_ticket_id'=ticket_id::text)
);
