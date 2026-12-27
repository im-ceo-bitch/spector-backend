-- Per-tenant sequence lock ensures committed cursor ordering.
CREATE TABLE spector_tenant_sequences (
    tenant_id UUID PRIMARY KEY,
    last_sequence BIGINT NOT NULL DEFAULT 0 CHECK (last_sequence >= 0)
);
CREATE TABLE spector_events (
    tenant_id UUID NOT NULL REFERENCES spector_tenant_sequences(tenant_id),
    sequence BIGINT NOT NULL CHECK (sequence > 0),
    event_id UUID NOT NULL UNIQUE,
    occurred_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    kind VARCHAR(96) NOT NULL,
    idempotency_key VARCHAR(128) NOT NULL,
    payload JSONB NOT NULL CHECK (jsonb_typeof(payload) = 'object'),
    PRIMARY KEY (tenant_id, sequence),
    UNIQUE (tenant_id, idempotency_key)
);
