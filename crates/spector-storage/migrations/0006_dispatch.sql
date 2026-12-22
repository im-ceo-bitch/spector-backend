-- An idempotent dispatch decision is recorded in the same transaction as the
-- trip transition, if any. No failed claim creates a successful attempt.
CREATE TABLE spector_dispatch_decisions (
    tenant_id UUID NOT NULL,
    trip_id UUID NOT NULL,
    dispatch_id UUID NOT NULL CHECK(dispatch_id <> '00000000-0000-0000-0000-000000000000'),
    request JSONB NOT NULL CHECK(jsonb_typeof(request)='object'),
    decision JSONB NOT NULL CHECK(jsonb_typeof(decision)='object'),
    committed_at_ms BIGINT NOT NULL CHECK(committed_at_ms>0),
    PRIMARY KEY(tenant_id,trip_id,dispatch_id),
    FOREIGN KEY(tenant_id,trip_id) REFERENCES spector_trips(tenant_id,id),
    CHECK(request->>'dispatch_id' IS NOT NULL AND request->>'dispatch_id'=dispatch_id::text),
    CHECK(decision->'plan'->>'trip_id' IS NOT NULL AND decision->'plan'->>'trip_id'=trip_id::text),
    CHECK(decision->'plan'->'request' IS NOT NULL AND decision->'plan'->'request'=request)
);
