# Cumulative overlay update strategy (13 onward)

The user has applied the earlier full 01–13 archive. From Block 14 onward
the deliverables contain only source files **added or changed relative to
the complete Block 12 snapshot**. Apply the archive over the existing
repository, rather than replacing the whole repository or deleting files
not included in the patch. This includes all necessary Block 13 changes
again plus Blocks 14–20 and both mobile integration updates. Old paths not modified are intentionally
omitted. All prior source and migrations remain present in the source tree.

The archive name matches the existing spector-backend-update-*.zip
filter and the archive contains flat repository-relative paths. Do not
upload multiple overlapping ZIP updates at the same time. Existing GitHub
Apply/Deploy workflow protected paths (including .github/workflows/ci.yml)
will not be replaced automatically; the included CI is a reference for
manual installation. Do not activate the paid Cloudflare Containers
workflow for this hybrid strategy. No GitHub or Cloudflare deployment has
been performed. Apply new migrations 0007, 0008, 0009 and 0010 via the normal native startup
using the existing dedicated Sandbox database.

Later delivery should retain this fixed Block 12 baseline and include
the cumulative delta 13–N, not repackage all older unchanged files.

Block 18 adds no database migration: virtual workload and report are isolated from the source tables. Run simulation on the native Sandbox origin only.

Mobile Integration 1.0 adds migration 0011 and cumulative passenger API on a separate loopback listener. See MOBILE_INTEGRATION.md; existing workflow protection still applies.

Block 19 adds no migration or external service. Updated CI is reference-only
if the unpack workflow protects workflow paths. Run scripts/reliability-smoke.sh
against a disposable DB or apply the CI step manually.

Block 20 is included in the final cumulative overlay. No SQL migrations added;
existing migrations are validated at startup. Production requires the new
explicit configuration and role setup (see PRODUCTION_RELEASE.md).
Existing workflow paths remain protected; make any paid deployment manual
before applying this source update. No cloud deployment or app build executed.
