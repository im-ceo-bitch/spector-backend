-- Hybrid supply registry; a tenant owns a canonical UUID namespace.
-- Immutable identities, typed parent references and operator-enabled state.
CREATE TABLE spector_fleet_registry (
    tenant_id UUID NOT NULL,
    id UUID NOT NULL CHECK (id <> '00000000-0000-0000-0000-000000000000'),
    kind TEXT NOT NULL CHECK (kind IN ('provider','driver','vehicle')),
    fleet_id UUID NOT NULL,
    parent_kind TEXT GENERATED ALWAYS AS ('provider'::text) STORED,
    external_ref TEXT NOT NULL CHECK (external_ref ~ '^[A-Za-z0-9_.:-]{1,80}$'),
    label TEXT,
    provider_kind TEXT,
    service_class TEXT,
    passenger_seats SMALLINT,
    wheelchair_accessible BOOLEAN,
    enabled BOOLEAN NOT NULL DEFAULT false,
    revision BIGINT NOT NULL DEFAULT 1 CHECK (revision >= 1),
    created_at_ms BIGINT NOT NULL CHECK (created_at_ms > 0),
    updated_at_ms BIGINT NOT NULL CHECK (updated_at_ms >= created_at_ms),
    PRIMARY KEY (tenant_id,id),
    UNIQUE (tenant_id,id,kind),
    UNIQUE (tenant_id,id,kind,fleet_id),
    UNIQUE (tenant_id,kind,external_ref),
    FOREIGN KEY (tenant_id,fleet_id,parent_kind)
        REFERENCES spector_fleet_registry(tenant_id,id,kind),
    CHECK (
        (kind='provider' AND fleet_id=id AND label IS NOT NULL
          AND octet_length(label) BETWEEN 1 AND 240 AND provider_kind IS NOT NULL
          AND provider_kind IN ('owned','partner','independent') AND service_class IS NULL
          AND passenger_seats IS NULL AND wheelchair_accessible IS NULL)
        OR (kind='driver' AND fleet_id<>id AND label IS NULL AND provider_kind IS NULL
          AND service_class IS NULL AND passenger_seats IS NULL AND wheelchair_accessible IS NULL)
        OR (kind='vehicle' AND fleet_id<>id AND label IS NULL AND provider_kind IS NULL
          AND service_class IS NOT NULL AND service_class IN ('economy','comfort','business','xl','premium')
          AND passenger_seats IS NOT NULL AND passenger_seats BETWEEN 1 AND 15
          AND wheelchair_accessible IS NOT NULL)
    )
);
CREATE INDEX spector_fleet_registry_page_idx ON spector_fleet_registry(tenant_id,kind,id);
CREATE INDEX spector_fleet_registry_provider_page_idx ON spector_fleet_registry(tenant_id,fleet_id,kind,id);

-- One non-closed session per driver and one per vehicle. Expired open rows
-- are excluded from reads and atomically closed on competing opens.
CREATE TABLE spector_fleet_sessions (
    tenant_id UUID NOT NULL,
    id UUID NOT NULL CHECK (id <> '00000000-0000-0000-0000-000000000000'),
    fleet_id UUID NOT NULL,
    driver_id UUID NOT NULL,
    vehicle_id UUID NOT NULL,
    driver_kind TEXT GENERATED ALWAYS AS ('driver'::text) STORED,
    vehicle_kind TEXT GENERATED ALWAYS AS ('vehicle'::text) STORED,
    state TEXT NOT NULL CHECK (state IN ('available','paused','closed')),
    revision BIGINT NOT NULL CHECK (revision>=1),
    opened_at_ms BIGINT NOT NULL CHECK (opened_at_ms>0),
    updated_at_ms BIGINT NOT NULL CHECK (updated_at_ms>=opened_at_ms),
    lease_until_ms BIGINT NOT NULL CHECK (lease_until_ms>opened_at_ms),
    closed_at_ms BIGINT,
    close_reason TEXT,
    PRIMARY KEY (tenant_id,id),
    FOREIGN KEY (tenant_id,driver_id,driver_kind,fleet_id)
        REFERENCES spector_fleet_registry(tenant_id,id,kind,fleet_id),
    FOREIGN KEY (tenant_id,vehicle_id,vehicle_kind,fleet_id)
        REFERENCES spector_fleet_registry(tenant_id,id,kind,fleet_id),
    CHECK ((state='closed' AND closed_at_ms IS NOT NULL AND closed_at_ms=updated_at_ms
          AND close_reason IS NOT NULL AND close_reason IN ('operator','lease_expired','provider_disabled','driver_disabled','vehicle_disabled'))
        OR (state<>'closed' AND closed_at_ms IS NULL AND close_reason IS NULL AND lease_until_ms>updated_at_ms))
);
CREATE UNIQUE INDEX spector_fleet_open_driver_uq ON spector_fleet_sessions(tenant_id,driver_id) WHERE state<>'closed';
CREATE UNIQUE INDEX spector_fleet_open_vehicle_uq ON spector_fleet_sessions(tenant_id,vehicle_id) WHERE state<>'closed';
CREATE INDEX spector_fleet_open_provider_idx ON spector_fleet_sessions(tenant_id,fleet_id,id) WHERE state<>'closed';
CREATE INDEX spector_fleet_sessions_provider_page_idx ON spector_fleet_sessions(tenant_id,fleet_id,id);
