-- Immutable database environment marker. A deployment must bind this once.
CREATE TABLE spector_runtime_identity (
    singleton BOOLEAN PRIMARY KEY DEFAULT true CHECK (singleton),
    mode TEXT NOT NULL CHECK (mode IN ('sandbox','production'))
);
-- Assignment identity is immutable on a fleet session; enforce composite FK.
ALTER TABLE spector_fleet_sessions ADD CONSTRAINT spector_fleet_session_identity_uq
    UNIQUE (tenant_id,id,fleet_id,driver_id,vehicle_id);
CREATE TABLE spector_trips (
    tenant_id UUID NOT NULL,
    id UUID NOT NULL CHECK (id <> '00000000-0000-0000-0000-000000000000'),
    external_ref TEXT NOT NULL CHECK (external_ref ~ '^[A-Za-z0-9_.:-]{1,80}$'),
    request JSONB NOT NULL CHECK (jsonb_typeof(request)='object'),
    state TEXT NOT NULL CHECK (state IN ('requested','assigned','accepted','arrived','in_progress','completed','cancelled','aborted')),
    revision BIGINT NOT NULL CHECK (revision>=1),
    session_id UUID,
    session_revision BIGINT,
    fleet_id UUID,
    driver_id UUID,
    vehicle_id UUID,
    terminal_reason TEXT,
    created_at_ms BIGINT NOT NULL CHECK(created_at_ms>0),
    updated_at_ms BIGINT NOT NULL CHECK(updated_at_ms>=created_at_ms),
    PRIMARY KEY(tenant_id,id),
    UNIQUE(tenant_id,external_ref),
    FOREIGN KEY(tenant_id,session_id,fleet_id,driver_id,vehicle_id)
      REFERENCES spector_fleet_sessions(tenant_id,id,fleet_id,driver_id,vehicle_id),
    CHECK (request->>'id' IS NOT NULL AND request->>'id'=id::text
       AND request->>'external_ref' IS NOT NULL AND request->>'external_ref'=external_ref),
    CHECK (
      (session_id IS NULL AND session_revision IS NULL AND fleet_id IS NULL AND driver_id IS NULL AND vehicle_id IS NULL)
      OR (session_id IS NOT NULL AND session_revision IS NOT NULL AND session_revision>=1
          AND fleet_id IS NOT NULL AND driver_id IS NOT NULL AND vehicle_id IS NOT NULL)
    ),
    CHECK ((state='requested' AND session_id IS NULL)
      OR (state IN ('assigned','accepted','arrived','in_progress','completed','aborted') AND session_id IS NOT NULL)
      OR state='cancelled'),
    CHECK ((state IN ('cancelled','aborted') AND terminal_reason IS NOT NULL AND terminal_reason IN
       ('rider_cancelled','driver_unavailable','no_supply','operator_cancelled','safety_concern','service_interrupted'))
       OR (state NOT IN ('cancelled','aborted') AND terminal_reason IS NULL))
);
-- A new fleet session after shift closure cannot bypass an existing trip.
CREATE UNIQUE INDEX spector_trip_active_driver_uq ON spector_trips(tenant_id,driver_id)
 WHERE state IN ('assigned','accepted','arrived','in_progress');
CREATE UNIQUE INDEX spector_trip_active_vehicle_uq ON spector_trips(tenant_id,vehicle_id)
 WHERE state IN ('assigned','accepted','arrived','in_progress');
CREATE UNIQUE INDEX spector_trip_active_session_uq ON spector_trips(tenant_id,session_id)
 WHERE state IN ('assigned','accepted','arrived','in_progress');
CREATE INDEX spector_trip_state_page ON spector_trips(tenant_id,state,id);

-- Atomic ordered lifecycle journal. An identical command retry returns the
-- originally committed snapshot, even after later commands changed the trip.
CREATE TABLE spector_trip_journal (
    tenant_id UUID NOT NULL,
    trip_id UUID NOT NULL,
    revision BIGINT NOT NULL CHECK (revision>=1),
    command_id UUID,
    command JSONB,
    result JSONB NOT NULL CHECK (jsonb_typeof(result)='object'),
    occurred_at_ms BIGINT NOT NULL CHECK (occurred_at_ms>0),
    PRIMARY KEY(tenant_id,trip_id,revision),
    UNIQUE(tenant_id,trip_id,command_id),
    FOREIGN KEY(tenant_id,trip_id) REFERENCES spector_trips(tenant_id,id),
    CHECK ((revision=1 AND command_id IS NULL AND command IS NULL)
      OR (revision>1 AND command_id IS NOT NULL AND command IS NOT NULL AND jsonb_typeof(command)='object'
           AND command->>'command_id' IS NOT NULL AND command->>'command_id'=command_id::text)),
    CHECK (result->>'revision' IS NOT NULL AND result->>'revision'=revision::text)
);
