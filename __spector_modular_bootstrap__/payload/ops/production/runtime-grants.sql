-- Execute ONLY on a dedicated, previously migrated production Spector DB as
-- its DBA. First create a fresh login role named spector_runtime through your
-- normal secret-management process. This script never creates credentials.
\set ON_ERROR_STOP on
BEGIN;
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM public.spector_runtime_identity WHERE singleton AND mode='production') THEN
        RAISE EXCEPTION 'expected production-marked Spector database';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_catalog.pg_roles r WHERE r.rolname='spector_runtime'
        AND r.rolcanlogin AND NOT (r.rolsuper OR r.rolcreatedb OR r.rolcreaterole OR r.rolreplication OR r.rolbypassrls)
        AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_roles p WHERE p.oid<>r.oid AND pg_has_role(r.oid,p.oid,'MEMBER'))) THEN
        RAISE EXCEPTION 'create independent unprivileged spector_runtime login first';
    END IF;
    IF current_user='spector_runtime' OR EXISTS (
        SELECT 1 FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
        WHERE n.nspname='public' AND c.relowner=(SELECT oid FROM pg_catalog.pg_roles WHERE rolname='spector_runtime')
    ) THEN
        RAISE EXCEPTION 'runtime login must not own application schema objects';
    END IF;
END $$;
-- This is a dedicated application database. Prevent untrusted roles from
-- creating shadow objects in the public schema.
REVOKE CREATE ON SCHEMA public FROM PUBLIC;
REVOKE CREATE ON SCHEMA public FROM spector_runtime;
GRANT USAGE ON SCHEMA public TO spector_runtime;
REVOKE ALL ON TABLE public.spector_runtime_identity, public._sqlx_migrations FROM spector_runtime;
GRANT SELECT ON TABLE public.spector_runtime_identity, public._sqlx_migrations TO spector_runtime;
GRANT SELECT, INSERT, UPDATE ON TABLE
    public.spector_tenant_sequences, public.spector_events,
    public.spector_telemetry_vehicles, public.spector_telemetry_samples,
    public.spector_traffic_snapshots, public.spector_traffic_edges,
    public.spector_fleet_registry, public.spector_fleet_sessions,
    public.spector_trips, public.spector_trip_journal, public.spector_dispatch_decisions,
    public.spector_fare_tariffs, public.spector_fare_agreements,
    public.spector_demand_coverage, public.spector_mobility_policies,
    public.spector_airport_tickets, public.spector_airport_claims,
    public.spector_enterprise_sequences, public.spector_enterprise_events,
    public.spector_enterprise_connectors, public.spector_enterprise_credentials,
    public.spector_enterprise_deliveries, public.spector_enterprise_imports,
    public.spector_fleet_channel_states, public.spector_trip_control, public.spector_dispatch_queue, public.spector_eta_observations
TO spector_runtime;
-- Journal is append-only for the serving role.
REVOKE UPDATE, DELETE, TRUNCATE ON TABLE public.spector_fleet_channel_events FROM spector_runtime;
GRANT SELECT, INSERT ON TABLE public.spector_fleet_channel_events TO spector_runtime;
REVOKE UPDATE, DELETE, TRUNCATE ON TABLE public.spector_trip_recovery_events FROM spector_runtime;
GRANT SELECT, INSERT ON TABLE public.spector_trip_recovery_events TO spector_runtime;
REVOKE UPDATE, DELETE, TRUNCATE ON TABLE public.spector_dispatch_queue_attempts FROM spector_runtime;
GRANT SELECT, INSERT ON TABLE public.spector_dispatch_queue_attempts TO spector_runtime;
REVOKE UPDATE, DELETE, TRUNCATE ON TABLE public.spector_positioning_policies, public.spector_offline_demand FROM spector_runtime;
GRANT SELECT, INSERT ON TABLE public.spector_positioning_policies, public.spector_offline_demand TO spector_runtime;
REVOKE UPDATE, DELETE, TRUNCATE ON TABLE public.spector_fare_quotes, public.spector_fare_statements, public.spector_fare_settlements FROM spector_runtime;
GRANT SELECT, INSERT ON TABLE public.spector_fare_quotes, public.spector_fare_statements, public.spector_fare_settlements TO spector_runtime;
-- No DELETE or TRUNCATE rights granted; traffic publication and retention use
-- a separately provisioned maintenance role. No access to sandbox mobile tables.
-- Ensure direct grants are the only privileges for this login (fresh role prerequisite).
DO $$
BEGIN
    EXECUTE format('ALTER ROLE spector_runtime IN DATABASE %I SET search_path TO public', current_database());
    EXECUTE format('REVOKE CREATE ON DATABASE %I FROM spector_runtime', current_database());
END $$;
COMMIT;
