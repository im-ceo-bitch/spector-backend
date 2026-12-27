-- LAB-06, dedicated sandbox database. Existing rows remain valid and
-- retain their original reports. Apply with the Lab service stopped.
BEGIN;
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM spector_lab.schema_version WHERE singleton AND version IN (5,6)) THEN
        RAISE EXCEPTION 'Expected Lab schema version 5 or 6';
    END IF;
END $$;
ALTER TABLE spector_lab.runs ADD COLUMN IF NOT EXISTS commercial jsonb
    CHECK (commercial IS NULL OR (jsonb_typeof(commercial)='object' AND octet_length(commercial::text)<=1024));
UPDATE spector_lab.schema_version SET version=6 WHERE singleton AND version=5;
COMMIT;
