-- Opt-in ordinary digital dispatch. Existing direct/airport APIs stay compatible.
CREATE TABLE spector_dispatch_queue (
    tenant_id UUID NOT NULL,
    trip_id UUID NOT NULL,
    queue_id UUID NOT NULL CHECK(queue_id<>'00000000-0000-0000-0000-000000000000'),
    region TEXT NOT NULL CHECK(region ~ '^[a-z0-9-]{1,48}$'),
    graph_sha256 TEXT NOT NULL CHECK(graph_sha256 ~ '^[a-f0-9]{64}$'),
    request JSONB NOT NULL CHECK(jsonb_typeof(request)='object'),
    enabled BOOLEAN NOT NULL DEFAULT true,
    pending BOOLEAN NOT NULL DEFAULT true,
    enqueued_at_ms BIGINT NOT NULL CHECK(enqueued_at_ms>0),
    next_at_ms BIGINT NOT NULL CHECK(next_at_ms>0),
    attempt_count BIGINT NOT NULL DEFAULT 0 CHECK(attempt_count>=0),
    attempt_id UUID,
    batch_id UUID,
    lease_until_ms BIGINT,
    last_result JSONB,
    PRIMARY KEY(tenant_id,trip_id),
    UNIQUE(tenant_id,queue_id),
    FOREIGN KEY(tenant_id,trip_id) REFERENCES spector_trips(tenant_id,id),
    CHECK((request->>'queue_id')::uuid IS NOT DISTINCT FROM queue_id),
    CHECK(request->>'region' IS NOT DISTINCT FROM region),
    CHECK(request->>'graph_sha256' IS NOT DISTINCT FROM graph_sha256),
    CHECK((attempt_id IS NULL)=(lease_until_ms IS NULL) AND (batch_id IS NULL)=(attempt_id IS NULL))
);
CREATE INDEX spector_dispatch_queue_due ON spector_dispatch_queue(next_at_ms,enqueued_at_ms,tenant_id,region,trip_id)
    WHERE enabled AND pending;
CREATE INDEX spector_dispatch_queue_partition ON spector_dispatch_queue(tenant_id,region,graph_sha256,enqueued_at_ms,trip_id)
    WHERE enabled AND pending;
CREATE TABLE spector_dispatch_queue_attempts (
    tenant_id UUID NOT NULL,
    trip_id UUID NOT NULL,
    attempt_id UUID NOT NULL,
    sequence BIGINT NOT NULL CHECK(sequence>0),
    result JSONB NOT NULL CHECK(jsonb_typeof(result)='object'),
    PRIMARY KEY(tenant_id,trip_id,sequence),
    UNIQUE(tenant_id,trip_id,attempt_id),
    FOREIGN KEY(tenant_id,trip_id) REFERENCES spector_dispatch_queue(tenant_id,trip_id),
    CHECK((result->>'attempt_id')::uuid IS NOT DISTINCT FROM attempt_id),
    CHECK((result->>'trip_id')::uuid IS NOT DISTINCT FROM trip_id),
    CHECK((result->>'sequence')::bigint IS NOT DISTINCT FROM sequence)
);
CREATE INDEX spector_airport_claim_trip ON spector_airport_claims(tenant_id,trip_id);

-- Keep due-index bounded to requested trips, not historical/active rides.
-- All state writers already lock the trip row. No independent trip lifecycle.
CREATE FUNCTION spector_dispatch_queue_sync() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.state IS DISTINCT FROM OLD.state THEN
        UPDATE spector_dispatch_queue SET
            pending=(NEW.state='requested'),
            enabled=CASE WHEN NEW.state IN ('completed','cancelled','aborted') THEN false ELSE enabled END,
            next_at_ms=CASE WHEN NEW.state='requested' THEN LEAST(next_at_ms,NEW.updated_at_ms) ELSE next_at_ms END,
            attempt_id=CASE WHEN NEW.state IN ('completed','cancelled','aborted') THEN NULL ELSE attempt_id END,
            batch_id=CASE WHEN NEW.state IN ('completed','cancelled','aborted') THEN NULL ELSE batch_id END,
            lease_until_ms=CASE WHEN NEW.state IN ('completed','cancelled','aborted') THEN NULL ELSE lease_until_ms END
        WHERE tenant_id=NEW.tenant_id AND trip_id=NEW.id;
    END IF;
    RETURN NULL;
END
$$;
CREATE TRIGGER spector_dispatch_queue_capture AFTER UPDATE OF state ON spector_trips
FOR EACH ROW EXECUTE FUNCTION spector_dispatch_queue_sync();
