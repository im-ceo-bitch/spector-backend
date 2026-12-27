-- Apply only to the dedicated Lab schema after 001. Stop LAB-01 process first.
-- Existing runs remain readable and explicitly have no generated provenance.
BEGIN;
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM spector_lab.schema_version WHERE singleton AND version IN (1,2)) THEN
        RAISE EXCEPTION 'Expected Lab schema version 1 or 2';
    END IF;
END $$;
ALTER TABLE spector_lab.runs ADD COLUMN IF NOT EXISTS generation jsonb
    CHECK (generation IS NULL OR (
        jsonb_typeof(generation)='object'
        AND octet_length(generation::text)<=8192
        AND (generation->>'data_mode') IS NOT DISTINCT FROM 'synthetic'
        AND (generation->>'scenario_sha256') IS NOT DISTINCT FROM scenario_sha256
    ));
UPDATE spector_lab.schema_version SET version=2 WHERE singleton AND version=1;
COMMIT;
