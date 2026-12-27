-- Durable, tenant-local integration feed. All feed writes are atomic with
-- source writes; sequence allocation is serialized at commit, not by a
-- preallocated global sequence whose commits can arrive out of order.
CREATE TABLE spector_enterprise_sequences (
    tenant_id UUID PRIMARY KEY,
    last_sequence BIGINT NOT NULL CHECK(last_sequence>=0)
);
CREATE TABLE spector_enterprise_events (
    tenant_id UUID NOT NULL,
    sequence BIGINT NOT NULL CHECK(sequence>0),
    topic TEXT NOT NULL CHECK(topic IN ('trip','fleet','fare','mobility')),
    kind TEXT NOT NULL,
    entity_id UUID NOT NULL,
    occurred_at_ms BIGINT NOT NULL CHECK(occurred_at_ms>0),
    snapshot BOOLEAN NOT NULL,
    payload JSONB NOT NULL CHECK(jsonb_typeof(payload)='object' AND octet_length(payload::text)<=8192),
    PRIMARY KEY(tenant_id,sequence)
);
CREATE INDEX spector_enterprise_event_topic ON spector_enterprise_events(tenant_id,topic,sequence);
CREATE INDEX spector_enterprise_event_entity ON spector_enterprise_events(tenant_id,entity_id,sequence);

CREATE TABLE spector_enterprise_connectors (
    tenant_id UUID NOT NULL,
    id UUID NOT NULL CHECK(id<>'00000000-0000-0000-0000-000000000000'),
    config JSONB NOT NULL CHECK(jsonb_typeof(config)='object' AND config->>'id'=id::text),
    mode TEXT NOT NULL CHECK(mode IN ('sandbox','production')),
    revision BIGINT NOT NULL CHECK(revision>=1),
    created_at_ms BIGINT NOT NULL CHECK(created_at_ms>0),
    updated_at_ms BIGINT NOT NULL CHECK(updated_at_ms>=created_at_ms),
    revoked_at_ms BIGINT CHECK(revoked_at_ms>=created_at_ms),
    acknowledged_through BIGINT NOT NULL CHECK(acknowledged_through>=0),
    PRIMARY KEY(tenant_id,id)
);
-- Retain historical hashes to prohibit accidental credential reuse. Actual
-- random secrets never appear in the database or any API response.
CREATE TABLE spector_enterprise_credentials (
    digest BYTEA PRIMARY KEY CHECK(octet_length(digest)=32),
    tenant_id UUID NOT NULL,
    connector_id UUID NOT NULL,
    revision BIGINT NOT NULL CHECK(revision>=1),
    created_at_ms BIGINT NOT NULL CHECK(created_at_ms>0),
    revoked_at_ms BIGINT CHECK(revoked_at_ms>=created_at_ms),
    FOREIGN KEY(tenant_id,connector_id) REFERENCES spector_enterprise_connectors(tenant_id,id),
    UNIQUE(tenant_id,connector_id,revision)
);
CREATE UNIQUE INDEX spector_enterprise_active_credential ON spector_enterprise_credentials(tenant_id,connector_id) WHERE revoked_at_ms IS NULL;
CREATE TABLE spector_enterprise_deliveries (
    tenant_id UUID NOT NULL,
    connector_id UUID NOT NULL,
    id UUID NOT NULL,
    from_sequence BIGINT NOT NULL CHECK(from_sequence>=0),
    through_sequence BIGINT NOT NULL CHECK(through_sequence>from_sequence),
    event_count INTEGER NOT NULL CHECK(event_count BETWEEN 1 AND 100),
    issued_at_ms BIGINT NOT NULL CHECK(issued_at_ms>0),
    acknowledged_at_ms BIGINT CHECK(acknowledged_at_ms>=issued_at_ms),
    PRIMARY KEY(tenant_id,connector_id,id),
    FOREIGN KEY(tenant_id,connector_id) REFERENCES spector_enterprise_connectors(tenant_id,id)
);
CREATE UNIQUE INDEX spector_enterprise_pending_delivery ON spector_enterprise_deliveries(tenant_id,connector_id) WHERE acknowledged_at_ms IS NULL;
CREATE TABLE spector_enterprise_imports (
    tenant_id UUID NOT NULL,
    connector_id UUID NOT NULL,
    external_id TEXT NOT NULL CHECK(external_id ~ '^[A-Za-z0-9_.:-]{1,80}$'),
    trip_id UUID NOT NULL,
    created_at_ms BIGINT NOT NULL CHECK(created_at_ms>0),
    PRIMARY KEY(tenant_id,connector_id,external_id),
    UNIQUE(tenant_id,trip_id),
    FOREIGN KEY(tenant_id,connector_id) REFERENCES spector_enterprise_connectors(tenant_id,id),
    FOREIGN KEY(tenant_id,trip_id) REFERENCES spector_trips(tenant_id,id)
);

-- Explicit allowlisted projections. No coordinates, raw requests, GPS,
-- external references, names, phone numbers, documents, card data or secrets.
CREATE FUNCTION spector_enterprise_trip_payload(r spector_trips) RETURNS JSONB
LANGUAGE SQL IMMUTABLE AS $$
    SELECT jsonb_build_object('revision',(r).revision,'state',(r).state,
        'service_class',(r).request->>'service_class','fleet_id',(r).fleet_id,
        'driver_id',(r).driver_id,'vehicle_id',(r).vehicle_id,'session_id',(r).session_id,
        'terminal_reason',(r).terminal_reason,'created_at_ms',(r).created_at_ms,
        'updated_at_ms',(r).updated_at_ms)
$$;
CREATE FUNCTION spector_enterprise_registry_payload(r spector_fleet_registry) RETURNS JSONB
LANGUAGE SQL IMMUTABLE AS $$
    SELECT jsonb_build_object('revision',(r).revision,'registry_kind',(r).kind,'fleet_id',(r).fleet_id,
        'enabled',(r).enabled,'provider_kind',(r).provider_kind,'service_class',(r).service_class,
        'passenger_seats',(r).passenger_seats,'wheelchair_accessible',(r).wheelchair_accessible)
$$;
CREATE FUNCTION spector_enterprise_session_payload(r spector_fleet_sessions) RETURNS JSONB
LANGUAGE SQL IMMUTABLE AS $$
    SELECT jsonb_build_object('revision',(r).revision,'state',(r).state,'fleet_id',(r).fleet_id,
        'driver_id',(r).driver_id,'vehicle_id',(r).vehicle_id,
        'opened_at_ms',(r).opened_at_ms,'lease_until_ms',(r).lease_until_ms,'close_reason',(r).close_reason)
$$;
CREATE FUNCTION spector_enterprise_fare_payload(r spector_fare_agreements) RETURNS JSONB
LANGUAGE SQL IMMUTABLE AS $$
    SELECT jsonb_build_object('quote_id',(r).quote_id,'currency',
        COALESCE((r).finalized->>'currency',(r).acceptance->'quote'->>'currency'),
        'net_halalas',COALESCE((r).finalized->'breakdown'->'net_halalas',(r).acceptance->'quote'->'breakdown'->'net_halalas'),
        'vat_halalas',COALESCE((r).finalized->'breakdown'->'vat_halalas',(r).acceptance->'quote'->'breakdown'->'vat_halalas'),
        'total_halalas',COALESCE((r).finalized->'breakdown'->'total_halalas',(r).acceptance->'quote'->'breakdown'->'total_halalas'),
        'accepted_at_ms',(r).acceptance->'accepted_at_ms','finalized_at_ms',(r).finalized->'finalized_at_ms')
$$;
CREATE FUNCTION spector_enterprise_policy_payload(r spector_mobility_policies) RETURNS JSONB
LANGUAGE SQL IMMUTABLE AS $$
    SELECT jsonb_build_object('version',(r).version,'service_kind',(r).policy->'service'->>'kind',
        'airport_iata',(r).policy->'service'->>'airport_iata','valid_from_ms',(r).valid_from_ms,
        'valid_until_ms',(r).valid_until_ms,'retired_at_ms',(r).retired_at_ms)
$$;
CREATE FUNCTION spector_enterprise_ticket_payload(r spector_airport_tickets) RETURNS JSONB
LANGUAGE SQL IMMUTABLE AS $$
    SELECT jsonb_build_object('policy_id',(r).policy_id,'session_id',(r).session_id,'fleet_id',(r).fleet_id,
        'state',(r).state,'claimed_trip_id',(r).claimed_trip_id,
        'joined_at_ms',(r).joined_at_ms,'expires_at_ms',(r).expires_at_ms)
$$;
CREATE FUNCTION spector_enterprise_emit(t UUID, tp TEXT, k TEXT, entity UUID, occurred BIGINT, data JSONB)
RETURNS VOID LANGUAGE plpgsql AS $$
DECLARE seq BIGINT;
BEGIN
    INSERT INTO spector_enterprise_sequences(tenant_id,last_sequence) VALUES(t,1)
    ON CONFLICT(tenant_id) DO UPDATE SET last_sequence=spector_enterprise_sequences.last_sequence+1
    RETURNING last_sequence INTO seq;
    INSERT INTO spector_enterprise_events(tenant_id,sequence,topic,kind,entity_id,occurred_at_ms,snapshot,payload)
    VALUES(t,seq,tp,k,entity,occurred,false,data);
END
$$;

-- One-time consistent current-state snapshot on upgrade. Lock source writes
-- while snapshot and triggers are installed. Schedule/benchmark large
-- production migrations; this is not a historical event reconstruction.
LOCK TABLE spector_trips,spector_fleet_registry,spector_fleet_sessions,
    spector_fare_agreements,spector_mobility_policies,spector_airport_tickets
    IN SHARE ROW EXCLUSIVE MODE;
WITH initial AS (
    SELECT r.tenant_id,'trip'::text AS topic,'trip.state'::text AS kind,r.id AS entity_id,r.updated_at_ms AS occurred_at_ms,spector_enterprise_trip_payload(r) AS payload FROM spector_trips r
    UNION ALL SELECT r.tenant_id,'fleet','fleet.registry',r.id,r.updated_at_ms,spector_enterprise_registry_payload(r) FROM spector_fleet_registry r
    UNION ALL SELECT r.tenant_id,'fleet','fleet.session_state',r.id,r.updated_at_ms,spector_enterprise_session_payload(r) FROM spector_fleet_sessions r
    UNION ALL SELECT r.tenant_id,'fare',CASE WHEN r.finalized IS NULL THEN 'fare.accepted' ELSE 'fare.finalized' END,r.trip_id,
        COALESCE((r.finalized->>'finalized_at_ms')::bigint,(r.acceptance->>'accepted_at_ms')::bigint),spector_enterprise_fare_payload(r) FROM spector_fare_agreements r
    UNION ALL SELECT r.tenant_id,'mobility','mobility.policy',r.id,COALESCE(r.retired_at_ms,r.published_at_ms),spector_enterprise_policy_payload(r) FROM spector_mobility_policies r
    UNION ALL SELECT r.tenant_id,'mobility','airport.ticket_state',r.id,r.updated_at_ms,spector_enterprise_ticket_payload(r) FROM spector_airport_tickets r
), numbered AS (
    SELECT *,row_number() OVER(PARTITION BY tenant_id ORDER BY topic,kind,entity_id) AS sequence FROM initial
)
INSERT INTO spector_enterprise_events(tenant_id,sequence,topic,kind,entity_id,occurred_at_ms,snapshot,payload)
SELECT tenant_id,sequence,topic,kind,entity_id,occurred_at_ms,true,payload FROM numbered;
INSERT INTO spector_enterprise_sequences(tenant_id,last_sequence)
SELECT tenant_id,max(sequence) FROM spector_enterprise_events GROUP BY tenant_id;

-- Deferred constraint triggers acquire tenant feed locks at transaction end,
-- after business row locks, avoiding feed-first lock order in normal writes.
-- Session heartbeats and raw telemetry are intentionally not replicated.
CREATE FUNCTION spector_enterprise_capture() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF TG_TABLE_NAME='spector_trips' THEN
        IF TG_OP='UPDATE' AND NEW.revision=OLD.revision THEN RETURN NULL; END IF;
        PERFORM spector_enterprise_emit(NEW.tenant_id,'trip','trip.state',NEW.id,NEW.updated_at_ms,spector_enterprise_trip_payload(NEW));
    ELSIF TG_TABLE_NAME='spector_fleet_registry' THEN
        IF TG_OP='UPDATE' AND NEW.revision=OLD.revision THEN RETURN NULL; END IF;
        PERFORM spector_enterprise_emit(NEW.tenant_id,'fleet','fleet.registry',NEW.id,NEW.updated_at_ms,spector_enterprise_registry_payload(NEW));
    ELSIF TG_TABLE_NAME='spector_fleet_sessions' THEN
        IF TG_OP='UPDATE' AND NEW.state=OLD.state THEN RETURN NULL; END IF;
        PERFORM spector_enterprise_emit(NEW.tenant_id,'fleet','fleet.session_state',NEW.id,NEW.updated_at_ms,spector_enterprise_session_payload(NEW));
    ELSIF TG_TABLE_NAME='spector_fare_agreements' THEN
        IF TG_OP='UPDATE' AND NEW.finalized IS NOT DISTINCT FROM OLD.finalized THEN RETURN NULL; END IF;
        PERFORM spector_enterprise_emit(NEW.tenant_id,'fare',
          CASE WHEN NEW.finalized IS NULL THEN 'fare.accepted' ELSE 'fare.finalized' END,NEW.trip_id,
          COALESCE((NEW.finalized->>'finalized_at_ms')::bigint,(NEW.acceptance->>'accepted_at_ms')::bigint),spector_enterprise_fare_payload(NEW));
    ELSIF TG_TABLE_NAME='spector_mobility_policies' THEN
        IF TG_OP='UPDATE' AND NEW.retired_at_ms IS NOT DISTINCT FROM OLD.retired_at_ms THEN RETURN NULL; END IF;
        PERFORM spector_enterprise_emit(NEW.tenant_id,'mobility','mobility.policy',NEW.id,COALESCE(NEW.retired_at_ms,NEW.published_at_ms),spector_enterprise_policy_payload(NEW));
    ELSIF TG_TABLE_NAME='spector_airport_tickets' THEN
        IF TG_OP='UPDATE' AND NEW.state=OLD.state THEN RETURN NULL; END IF;
        PERFORM spector_enterprise_emit(NEW.tenant_id,'mobility','airport.ticket_state',NEW.id,NEW.updated_at_ms,spector_enterprise_ticket_payload(NEW));
    ELSE
        RAISE EXCEPTION 'unknown enterprise source';
    END IF;
    RETURN NULL;
END
$$;
CREATE CONSTRAINT TRIGGER spector_enterprise_trip_capture AFTER INSERT OR UPDATE ON spector_trips DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION spector_enterprise_capture();
CREATE CONSTRAINT TRIGGER spector_enterprise_registry_capture AFTER INSERT OR UPDATE ON spector_fleet_registry DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION spector_enterprise_capture();
CREATE CONSTRAINT TRIGGER spector_enterprise_session_capture AFTER INSERT OR UPDATE ON spector_fleet_sessions DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION spector_enterprise_capture();
CREATE CONSTRAINT TRIGGER spector_enterprise_fare_capture AFTER INSERT OR UPDATE ON spector_fare_agreements DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION spector_enterprise_capture();
CREATE CONSTRAINT TRIGGER spector_enterprise_policy_capture AFTER INSERT OR UPDATE ON spector_mobility_policies DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION spector_enterprise_capture();
CREATE CONSTRAINT TRIGGER spector_enterprise_ticket_capture AFTER INSERT OR UPDATE ON spector_airport_tickets DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION spector_enterprise_capture();
