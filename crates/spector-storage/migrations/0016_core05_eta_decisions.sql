-- A separate observation for every accepted assignment revision, never
-- retroactively synthesise predictions for trips that predate this migration.
CREATE TABLE spector_eta_observations (
    tenant_id UUID NOT NULL,
    trip_id UUID NOT NULL,
    assignment_revision BIGINT NOT NULL CHECK(assignment_revision>1),
    source TEXT NOT NULL CHECK(source IN ('manual','direct','queue','airport')),
    lat_cell INTEGER NOT NULL CHECK(lat_cell BETWEEN -1800 AND 1800),
    lon_cell INTEGER NOT NULL CHECK(lon_cell BETWEEN -3600 AND 3600),
    saudi_slot SMALLINT NOT NULL CHECK(saudi_slot BETWEEN 0 AND 5),
    weekend BOOLEAN NOT NULL,
    requested_at_ms BIGINT NOT NULL CHECK(requested_at_ms>0),
    assigned_at_ms BIGINT NOT NULL CHECK(assigned_at_ms>=requested_at_ms),
    accepted_at_ms BIGINT CHECK(accepted_at_ms>=assigned_at_ms),
    arrived_at_ms BIGINT CHECK(arrived_at_ms>=COALESCE(accepted_at_ms,assigned_at_ms)),
    started_at_ms BIGINT CHECK(started_at_ms IS NULL OR (arrived_at_ms IS NOT NULL AND started_at_ms>=arrived_at_ms)),
    completed_at_ms BIGINT CHECK(completed_at_ms IS NULL OR (started_at_ms IS NOT NULL AND completed_at_ms>=started_at_ms)),
    closed_at_ms BIGINT CHECK(closed_at_ms>=COALESCE(completed_at_ms,started_at_ms,arrived_at_ms,accepted_at_ms,assigned_at_ms)),
    close_state TEXT CHECK(close_state IN ('requested','completed','cancelled','aborted')),
    airport_driver_queue_ms BIGINT CHECK(airport_driver_queue_ms>=0),
    graph_sha256 TEXT CHECK(graph_sha256 ~ '^[a-f0-9]{64}$'),
    eta_policy TEXT,
    eta_schema INTEGER,
    road_pickup_ms BIGINT CHECK(road_pickup_ms BETWEEN 0 AND 86400000),
    promise JSONB CHECK(jsonb_typeof(promise)='object'),
    PRIMARY KEY(tenant_id,trip_id,assignment_revision),
    FOREIGN KEY(tenant_id,trip_id,assignment_revision) REFERENCES spector_trip_journal(tenant_id,trip_id,revision),
    CHECK((closed_at_ms IS NULL)=(close_state IS NULL)),
    CHECK((source='airport')=(airport_driver_queue_ms IS NOT NULL)),
    CHECK((promise IS NULL)=(source='manual')),
    CHECK((promise IS NULL)=(graph_sha256 IS NULL) AND (promise IS NULL)=(eta_policy IS NULL)
          AND (promise IS NULL)=(eta_schema IS NULL) AND (promise IS NULL)=(road_pickup_ms IS NULL))
);
CREATE UNIQUE INDEX spector_eta_one_open ON spector_eta_observations(tenant_id,trip_id) WHERE closed_at_ms IS NULL;
CREATE INDEX spector_eta_report ON spector_eta_observations(tenant_id,assigned_at_ms,trip_id,assignment_revision);
CREATE INDEX spector_eta_history ON spector_eta_observations
    (tenant_id,source,lat_cell,lon_cell,saudi_slot,weekend,graph_sha256,eta_policy,eta_schema,arrived_at_ms DESC)
    WHERE promise IS NOT NULL AND arrived_at_ms IS NOT NULL;
-- Predictions and completed milestones are append-once. The initial manual
-- record may receive its trusted route evidence in the same transaction.
CREATE FUNCTION spector_eta_observation_guard() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF (NEW.tenant_id,NEW.trip_id,NEW.assignment_revision,NEW.lat_cell,NEW.lon_cell,NEW.saudi_slot,NEW.weekend,NEW.requested_at_ms,NEW.assigned_at_ms)
        IS DISTINCT FROM (OLD.tenant_id,OLD.trip_id,OLD.assignment_revision,OLD.lat_cell,OLD.lon_cell,OLD.saudi_slot,OLD.weekend,OLD.requested_at_ms,OLD.assigned_at_ms)
        OR (OLD.promise IS NOT NULL AND (NEW.promise,NEW.source,NEW.graph_sha256,NEW.eta_policy,NEW.eta_schema,NEW.road_pickup_ms,NEW.airport_driver_queue_ms)
        IS DISTINCT FROM (OLD.promise,OLD.source,OLD.graph_sha256,OLD.eta_policy,OLD.eta_schema,OLD.road_pickup_ms,OLD.airport_driver_queue_ms))
        OR (OLD.closed_at_ms IS NOT NULL AND NEW IS DISTINCT FROM OLD)
        OR (OLD.accepted_at_ms IS NOT NULL AND NEW.accepted_at_ms IS DISTINCT FROM OLD.accepted_at_ms)
        OR (OLD.arrived_at_ms IS NOT NULL AND NEW.arrived_at_ms IS DISTINCT FROM OLD.arrived_at_ms)
        OR (OLD.started_at_ms IS NOT NULL AND NEW.started_at_ms IS DISTINCT FROM OLD.started_at_ms)
        OR (OLD.completed_at_ms IS NOT NULL AND NEW.completed_at_ms IS DISTINCT FROM OLD.completed_at_ms)
        OR (OLD.promise IS NULL AND NEW.promise IS NOT NULL AND OLD.accepted_at_ms IS NOT NULL)
    THEN RAISE EXCEPTION 'immutable ETA observation'; END IF;
    RETURN NEW;
END
$$;
CREATE TRIGGER spector_eta_guard BEFORE UPDATE ON spector_eta_observations
FOR EACH ROW EXECUTE FUNCTION spector_eta_observation_guard();
