-- All amounts and pricing input/output snapshots use integer halalas. Tariff
-- versions and quotes are immutable; retirement stops new quote/acceptance.
CREATE TABLE spector_fare_tariffs (
    tenant_id UUID NOT NULL,
    id UUID NOT NULL CHECK(id <> '00000000-0000-0000-0000-000000000000'),
    code TEXT NOT NULL,
    version BIGINT NOT NULL CHECK(version>0),
    valid_from_ms BIGINT NOT NULL CHECK(valid_from_ms>0),
    valid_until_ms BIGINT NOT NULL CHECK(valid_until_ms>valid_from_ms),
    tariff JSONB NOT NULL CHECK(jsonb_typeof(tariff)='object'),
    retired_at_ms BIGINT CHECK(retired_at_ms>0),
    PRIMARY KEY(tenant_id,id),
    UNIQUE(tenant_id,code,version),
    CHECK(tariff->>'id' IS NOT NULL AND tariff->>'id'=id::text),
    CHECK(tariff->>'code' IS NOT NULL AND tariff->>'code'=code),
    CHECK(tariff->>'version' IS NOT NULL AND tariff->>'version'=version::text),
    CHECK(tariff->>'valid_from_ms' IS NOT NULL AND tariff->>'valid_from_ms'=valid_from_ms::text),
    CHECK(tariff->>'valid_until_ms' IS NOT NULL AND tariff->>'valid_until_ms'=valid_until_ms::text)
);
CREATE TABLE spector_fare_quotes (
    tenant_id UUID NOT NULL,
    trip_id UUID NOT NULL,
    quote_id UUID NOT NULL CHECK(quote_id <> '00000000-0000-0000-0000-000000000000'),
    tariff_id UUID NOT NULL,
    issued_at_ms BIGINT NOT NULL CHECK(issued_at_ms>0),
    expires_at_ms BIGINT NOT NULL CHECK(expires_at_ms>issued_at_ms),
    quote JSONB NOT NULL CHECK(jsonb_typeof(quote)='object'),
    PRIMARY KEY(tenant_id,trip_id,quote_id),
    FOREIGN KEY(tenant_id,trip_id) REFERENCES spector_trips(tenant_id,id),
    FOREIGN KEY(tenant_id,tariff_id) REFERENCES spector_fare_tariffs(tenant_id,id),
    CHECK(quote->>'trip_id' IS NOT NULL AND quote->>'trip_id'=trip_id::text),
    CHECK(quote->'request'->>'quote_id' IS NOT NULL AND quote->'request'->>'quote_id'=quote_id::text),
    CHECK(quote->'request'->>'tariff_id' IS NOT NULL AND quote->'request'->>'tariff_id'=tariff_id::text),
    CHECK(quote->>'issued_at_ms' IS NOT NULL AND quote->>'issued_at_ms'=issued_at_ms::text),
    CHECK(quote->>'expires_at_ms' IS NOT NULL AND quote->>'expires_at_ms'=expires_at_ms::text)
);
CREATE INDEX spector_fare_quotes_expiry_idx ON spector_fare_quotes(tenant_id,expires_at_ms);
CREATE TABLE spector_fare_agreements (
    tenant_id UUID NOT NULL,
    trip_id UUID NOT NULL,
    quote_id UUID NOT NULL,
    acceptance JSONB NOT NULL CHECK(jsonb_typeof(acceptance)='object'),
    finalized JSONB CHECK(finalized IS NULL OR jsonb_typeof(finalized)='object'),
    PRIMARY KEY(tenant_id,trip_id),
    FOREIGN KEY(tenant_id,trip_id,quote_id) REFERENCES spector_fare_quotes(tenant_id,trip_id,quote_id),
    CHECK(acceptance->'quote'->>'trip_id' IS NOT NULL AND acceptance->'quote'->>'trip_id'=trip_id::text),
    CHECK(acceptance->'request'->>'quote_id' IS NOT NULL AND acceptance->'request'->>'quote_id'=quote_id::text),
    CHECK(finalized IS NULL OR (finalized->>'trip_id' IS NOT NULL AND finalized->>'trip_id'=trip_id::text
        AND finalized->>'quote_id' IS NOT NULL AND finalized->>'quote_id'=quote_id::text))
);
