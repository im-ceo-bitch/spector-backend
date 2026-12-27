-- Apply only to dedicated Lab DB after schema v3, with service stopped.
BEGIN;
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM spector_lab.schema_version WHERE singleton AND version IN (3,4)) THEN
        RAISE EXCEPTION 'Expected Lab schema version 3 or 4';
    END IF;
END $$;
ALTER TABLE spector_lab.runs ADD COLUMN IF NOT EXISTS spatial jsonb
    CHECK (spatial IS NULL OR (jsonb_typeof(spatial)='object' AND octet_length(spatial::text)<=2048));
UPDATE spector_lab.schema_version SET version=4 WHERE singleton AND version=3;
COMMIT;
