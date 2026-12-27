-- LAB-05, dedicated Lab database only. Stop service first. Existing records
-- retain their original semantics; total_requests now counts paired logical
-- request visits across all seeds and arms for benchmark jobs.
BEGIN;
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM spector_lab.schema_version WHERE singleton AND version IN (4,5)) THEN
        RAISE EXCEPTION 'Expected Lab schema version 4 or 5';
    END IF;
END $$;
ALTER TABLE spector_lab.runs ADD COLUMN IF NOT EXISTS benchmark jsonb
    CHECK (benchmark IS NULL OR (jsonb_typeof(benchmark)='object' AND octet_length(benchmark::text)<=1024 AND total_requests<=200000 AND fleet_size<=10000));
UPDATE spector_lab.schema_version SET version=5 WHERE singleton AND version=4;
COMMIT;
