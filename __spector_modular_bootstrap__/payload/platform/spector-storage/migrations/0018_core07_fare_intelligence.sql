-- Add immutable, tenant-scoped terminal statements and external receipt records.
-- Existing tariff/quote/agreement JSON remains backward compatible. No charge API.
CREATE TABLE spector_fare_statements (
    tenant_id UUID NOT NULL,
    trip_id UUID NOT NULL,
    quote_id UUID NOT NULL,
    trip_revision BIGINT NOT NULL CHECK(trip_revision>=1),
    created_at_ms BIGINT NOT NULL CHECK(created_at_ms>0),
    statement JSONB NOT NULL CHECK(jsonb_typeof(statement)='object'),
    meter_adapter_id TEXT,
    meter_external_ref TEXT,
    PRIMARY KEY(tenant_id,trip_id),
    FOREIGN KEY(tenant_id,trip_id,quote_id) REFERENCES spector_fare_quotes(tenant_id,trip_id,quote_id),
    UNIQUE(tenant_id,meter_adapter_id,meter_external_ref),
    CHECK ((meter_adapter_id IS NULL)=(meter_external_ref IS NULL)),
    CHECK ((statement->>'trip_id')::uuid IS NOT DISTINCT FROM trip_id),
    CHECK ((statement->'request'->>'quote_id')::uuid IS NOT DISTINCT FROM quote_id),
    CHECK ((statement->'request'->>'expected_revision')::bigint IS NOT DISTINCT FROM trip_revision),
    CHECK ((statement->>'created_at_ms')::bigint IS NOT DISTINCT FROM created_at_ms),
    CHECK (statement->>'currency' IS NOT DISTINCT FROM 'SAR'),
    CHECK (statement->'request'->'meter'->>'adapter_id' IS NOT DISTINCT FROM meter_adapter_id),
    CHECK (statement->'request'->'meter'->>'external_ref' IS NOT DISTINCT FROM meter_external_ref)
);
CREATE TABLE spector_fare_settlements (
    tenant_id UUID NOT NULL,
    trip_id UUID NOT NULL,
    sequence INTEGER NOT NULL CHECK(sequence BETWEEN 1 AND 128),
    event_id UUID NOT NULL CHECK(event_id<>'00000000-0000-0000-0000-000000000000'),
    adapter_id TEXT NOT NULL CHECK(length(adapter_id) BETWEEN 1 AND 120),
    external_ref TEXT NOT NULL CHECK(length(external_ref) BETWEEN 1 AND 120),
    recorded_at_ms BIGINT NOT NULL CHECK(recorded_at_ms>0),
    event JSONB NOT NULL CHECK(jsonb_typeof(event)='object'),
    PRIMARY KEY(tenant_id,trip_id,sequence),
    UNIQUE(tenant_id,event_id),
    UNIQUE(tenant_id,adapter_id,external_ref),
    FOREIGN KEY(tenant_id,trip_id) REFERENCES spector_fare_statements(tenant_id,trip_id),
    CHECK ((event->>'trip_id')::uuid IS NOT DISTINCT FROM trip_id),
    CHECK ((event->>'sequence')::integer IS NOT DISTINCT FROM sequence),
    CHECK ((event->>'recorded_at_ms')::bigint IS NOT DISTINCT FROM recorded_at_ms),
    CHECK ((event->'request'->>'event_id')::uuid IS NOT DISTINCT FROM event_id),
    CHECK (event->'request'->>'adapter_id' IS NOT DISTINCT FROM adapter_id),
    CHECK (event->'request'->>'external_ref' IS NOT DISTINCT FROM external_ref),
    CHECK (event->'request'->>'currency' IS NOT DISTINCT FROM 'SAR'),
    CHECK ((event->'request'->>'amount_halalas')::bigint IS NOT NULL AND (event->'request'->>'amount_halalas')::bigint BETWEEN 1 AND 20000000)
);

-- Prevent accidental mutation of a published commercial promise even through
-- another runtime writer. Retirement and first finalization remain permitted.
CREATE FUNCTION spector_fare_tariff_immutable() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF (to_jsonb(NEW)-'retired_at_ms') IS DISTINCT FROM (to_jsonb(OLD)-'retired_at_ms')
        OR (OLD.retired_at_ms IS NOT NULL AND NEW.retired_at_ms IS DISTINCT FROM OLD.retired_at_ms) THEN
        RAISE EXCEPTION 'published fare tariff is immutable' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER spector_fare_tariff_immutable BEFORE UPDATE ON spector_fare_tariffs
FOR EACH ROW EXECUTE FUNCTION spector_fare_tariff_immutable();
CREATE FUNCTION spector_fare_agreement_immutable() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF (to_jsonb(NEW)-'finalized') IS DISTINCT FROM (to_jsonb(OLD)-'finalized')
        OR (OLD.finalized IS NOT NULL AND NEW.finalized IS DISTINCT FROM OLD.finalized) THEN
        RAISE EXCEPTION 'accepted fare agreement is immutable' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER spector_fare_agreement_immutable BEFORE UPDATE ON spector_fare_agreements
FOR EACH ROW EXECUTE FUNCTION spector_fare_agreement_immutable();

-- Use the existing tenant-local deferred outbox, never raw receipts, partner
-- references, meter device IDs, locations, tax documents or payment details.
CREATE FUNCTION spector_enterprise_fare_v2_capture() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF TG_TABLE_NAME='spector_fare_statements' THEN
        PERFORM spector_enterprise_emit(NEW.tenant_id,'fare','fare.statement_v2',NEW.trip_id,NEW.created_at_ms,
            jsonb_build_object('schema_version',2,'quote_id',NEW.quote_id,'trip_revision',NEW.trip_revision,
                'currency','SAR','basis',NEW.statement->>'basis','source',NEW.statement->>'source',
                'quoted_total_halalas',NEW.statement->'quoted_total_halalas',
                'expected_gross_halalas',CASE WHEN NEW.statement->>'basis'='external_meter'
                    THEN NEW.statement->'request'->'meter'->'total_halalas' ELSE NEW.statement->'charge'->'total_halalas' END,
                'review_required',NEW.statement->>'basis' IN ('aborted_review','meter_ceiling_review'),
                'fiscal_receipt_issued',false));
    ELSIF TG_TABLE_NAME='spector_fare_settlements' THEN
        PERFORM spector_enterprise_emit(NEW.tenant_id,'fare','fare.settlement_observed_v2',NEW.trip_id,NEW.recorded_at_ms,
            jsonb_build_object('schema_version',2,'event_id',NEW.event_id,'receipt_sequence',NEW.sequence,
                'currency','SAR','action',NEW.event->'request'->'action'->>'kind',
                'adapter_kind',NEW.event->'request'->>'adapter_kind','source',NEW.event->'request'->>'source',
                'amount_halalas',NEW.event->'request'->'amount_halalas','processor_verified',false));
    ELSE
        RAISE EXCEPTION 'unknown fare v2 source';
    END IF;
    RETURN NULL;
END $$;
CREATE CONSTRAINT TRIGGER spector_enterprise_fare_statement_capture AFTER INSERT ON spector_fare_statements
DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION spector_enterprise_fare_v2_capture();
CREATE CONSTRAINT TRIGGER spector_enterprise_fare_settlement_capture AFTER INSERT ON spector_fare_settlements
DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION spector_enterprise_fare_v2_capture();
