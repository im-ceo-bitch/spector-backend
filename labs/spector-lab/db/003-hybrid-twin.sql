-- LAB-03: add optional detailed twin inputs, preserving all older runs.
-- Stop Lab service before migrating. Use the dedicated Lab schema only.
BEGIN;
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM spector_lab.schema_version WHERE singleton AND version IN (2,3)) THEN
        RAISE EXCEPTION 'Expected Lab schema version 2 or 3';
    END IF;
END $$;
ALTER TABLE spector_lab.runs ADD COLUMN IF NOT EXISTS twin jsonb
    CHECK (twin IS NULL OR (jsonb_typeof(twin)='object' AND octet_length(twin::text)<=2048));
UPDATE spector_lab.schema_version SET version=3 WHERE singleton AND version=2;
COMMIT;
