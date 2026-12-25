-- Passenger offers do not enter the dispatch queue until accepted atomically.
CREATE TABLE spector_mobile_offers (
    tenant_id UUID NOT NULL,
    session_id UUID NOT NULL,
    quote_id UUID NOT NULL,
    expires_at_ms BIGINT NOT NULL,
    request JSONB NOT NULL,
    quote JSONB NOT NULL,
    PRIMARY KEY(tenant_id,session_id,quote_id)
);
CREATE TABLE spector_mobile_bookings (
    tenant_id UUID NOT NULL,
    session_id UUID NOT NULL,
    booking_id UUID NOT NULL,
    trip_id UUID NOT NULL,
    quote_id UUID NOT NULL,
    PRIMARY KEY(tenant_id,session_id,booking_id),
    UNIQUE(tenant_id,session_id,quote_id),
    UNIQUE(tenant_id,trip_id),
    FOREIGN KEY(tenant_id,session_id,quote_id) REFERENCES spector_mobile_offers(tenant_id,session_id,quote_id),
    FOREIGN KEY(tenant_id,trip_id,quote_id) REFERENCES spector_fare_quotes(tenant_id,trip_id,quote_id)
);
