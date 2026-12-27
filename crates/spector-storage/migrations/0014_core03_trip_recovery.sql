-- Versioned durable recovery metadata alongside the unchanged v1 trip DTO.
-- All trip writers (operator, dispatch, airport, mobile, enterprise) use the
-- same lifecycle table; this trigger covers them without a second trip engine.
CREATE TABLE spector_trip_control (
    tenant_id UUID NOT NULL,
    trip_id UUID NOT NULL,
    trip_revision BIGINT NOT NULL CHECK(trip_revision >= 1),
    policy_version INTEGER NOT NULL CHECK(policy_version=1),
    assignment_attempts BIGINT NOT NULL CHECK(assignment_attempts>=0),
    request_deadline_ms BIGINT NOT NULL CHECK(request_deadline_ms>0),
    due_at_ms BIGINT CHECK(due_at_ms>0),
    review_reason TEXT CHECK(review_reason IN ('legacy_active_review','pickup_delay','no_show_review','long_ride_review')),
    review_since_ms BIGINT CHECK(review_since_ms>0),
    PRIMARY KEY(tenant_id,trip_id),
    FOREIGN KEY(tenant_id,trip_id) REFERENCES spector_trips(tenant_id,id),
    CHECK ((review_reason IS NULL)=(review_since_ms IS NULL)),
    CHECK (review_reason IS NULL OR due_at_ms IS NULL)
);
CREATE INDEX spector_trip_control_due ON spector_trip_control(due_at_ms,tenant_id,trip_id) WHERE due_at_ms IS NOT NULL;
CREATE TABLE spector_trip_recovery_events (
    tenant_id UUID NOT NULL,
    trip_id UUID NOT NULL,
    sequence BIGINT NOT NULL CHECK(sequence>=1),
    event_id UUID NOT NULL CHECK(event_id<>'00000000-0000-0000-0000-000000000000'),
    occurred_at_ms BIGINT NOT NULL CHECK(occurred_at_ms>0),
    result JSONB NOT NULL CHECK(jsonb_typeof(result)='object'),
    PRIMARY KEY(tenant_id,trip_id,sequence),
    UNIQUE(tenant_id,trip_id,event_id),
    FOREIGN KEY(tenant_id,trip_id) REFERENCES spector_trips(tenant_id,id),
    CHECK ((result->>'sequence')::bigint IS NOT DISTINCT FROM sequence),
    CHECK ((result->>'event_id')::uuid IS NOT DISTINCT FROM event_id),
    CHECK ((result->>'occurred_at_ms')::bigint IS NOT DISTINCT FROM occurred_at_ms),
    CHECK ((result->'trip'->'request'->>'id')::uuid IS NOT DISTINCT FROM trip_id)
);
-- Upgrade: do NOT auto-release an existing assignment with unknown external
-- acknowledgement. Legacy active rides enter explicit review; pending rides
-- get a fresh grace interval. Retain existing journal, state and fare records.
LOCK TABLE spector_trips IN SHARE ROW EXCLUSIVE MODE;
WITH stamp AS (SELECT floor(extract(epoch FROM clock_timestamp())*1000)::bigint AS now_ms),
attempts AS (
    SELECT tenant_id,trip_id,count(*) AS n FROM spector_trip_journal
    WHERE command->'transition'->>'action'='assign' GROUP BY tenant_id,trip_id
)
INSERT INTO spector_trip_control
(tenant_id,trip_id,trip_revision,policy_version,assignment_attempts,request_deadline_ms,due_at_ms,review_reason,review_since_ms)
SELECT t.tenant_id,t.id,t.revision,1,coalesce(a.n,0),s.now_ms+900000,
    CASE WHEN t.state='requested' THEN s.now_ms+900000 END,
    CASE WHEN t.state IN ('assigned','accepted','arrived','in_progress') THEN 'legacy_active_review' END,
    CASE WHEN t.state IN ('assigned','accepted','arrived','in_progress') THEN s.now_ms END
FROM spector_trips t CROSS JOIN stamp s LEFT JOIN attempts a ON a.tenant_id=t.tenant_id AND a.trip_id=t.id;

CREATE FUNCTION spector_trip_control_sync() RETURNS TRIGGER LANGUAGE plpgsql AS $$
DECLARE horizon BIGINT;
DECLARE attempts BIGINT;
DECLARE due BIGINT;
BEGIN
    IF TG_OP='INSERT' THEN
        horizon := NEW.created_at_ms+900000;
        attempts := 0;
    ELSE
        IF NEW.revision=OLD.revision THEN RETURN NULL; END IF;
        SELECT request_deadline_ms,assignment_attempts INTO STRICT horizon,attempts
        FROM spector_trip_control WHERE tenant_id=NEW.tenant_id AND trip_id=NEW.id;
        IF NEW.state='assigned' AND OLD.state='requested' THEN attempts := attempts+1; END IF;
    END IF;
    due := CASE NEW.state
        WHEN 'requested' THEN CASE WHEN attempts>=3 THEN NEW.updated_at_ms ELSE horizon END
        WHEN 'assigned' THEN LEAST(horizon,NEW.updated_at_ms+45000)
        WHEN 'accepted' THEN NEW.updated_at_ms+1200000
        WHEN 'arrived' THEN NEW.updated_at_ms+300000
        WHEN 'in_progress' THEN NEW.updated_at_ms+7200000
        ELSE NULL END;
    INSERT INTO spector_trip_control(tenant_id,trip_id,trip_revision,policy_version,assignment_attempts,request_deadline_ms,due_at_ms)
    VALUES(NEW.tenant_id,NEW.id,NEW.revision,1,attempts,horizon,due)
    ON CONFLICT(tenant_id,trip_id) DO UPDATE SET trip_revision=excluded.trip_revision,
        assignment_attempts=excluded.assignment_attempts,due_at_ms=excluded.due_at_ms,review_reason=NULL,review_since_ms=NULL;
    RETURN NULL;
END
$$;
CREATE TRIGGER spector_trip_control_capture AFTER INSERT OR UPDATE ON spector_trips
FOR EACH ROW EXECUTE FUNCTION spector_trip_control_sync();
