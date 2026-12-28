# SPECTOR Labs · Private installation and release checks

UI-06 · 28 December 2026 · Lab schema 6

## Scope

The delivery target is a self-hosted synthetic sandbox with one trusted operator. It includes a Rust service, a serial worker, a dedicated PostgreSQL database and a browser interface embedded in the executable. Each installation has one shared Lab credential. Anyone who holds it can submit jobs, cancel work and delete finished records. Use a separate environment for each party. Keep passenger and fleet systems isolated.

The selected future hostname is `lab.iumrah.app`. This release makes no DNS, tunnel, proxy, CI or infrastructure changes. The local checks below do not contact that hostname. The only local address used by the checker is the explicit IPv4 loopback listener.

## Build a candidate

Use a reviewed backend checkout containing all Lab prerequisites through UI-05. Follow the [Modular 2.0 procedure](../../../platform/docs/MODULAR-DEVELOPMENT-STANDARD-2.0.md) for each pending update. Run preflight against the actual target. If a before-hash differs, resolve it against the current source and repeat preflight. Preserve existing files and stay within the Lab owner boundary.

After integrating the update, build from the exact clean revision with Rust 1.100.1. One build job reduces pressure on an 8 GB development machine. Record the commit, binary digest, target platform, build profile, lockfile and test results together. Keep the last accepted binary and its matching source for rollback. The build ID is set at compile time. Never assign the same ID to different candidates.

~~~sh
export SPECTOR_LAB_BUILD_ID="$(git rev-parse HEAD)-release"
cargo build --locked --release -p spector-lab -j 1
~~~

Run builds and test suites before loading service credentials. Rebuild after a web asset update. The browser needs no external CDN. Keep the source checkout available for verification. The original brand assets, typefaces, icon font, map images and license notices must accompany the intended release.

## Prepare a private installation

1. Use a dedicated non-production PostgreSQL database named `spector_lab` or prefixed with `spector_lab_`. Provision an unprivileged Lab owner with no superuser, role creation, database creation, replication or row-security bypass privileges. Restrict database access to the dedicated account and administrators. The server checks the database name, selected role flags and schema version at startup. Verify actual grants independently.
2. Configure a private administrative PostgreSQL client profile for that account. Confirm the database and user before installing anything. Do not pass passwords in command arguments, store them with source, or use the passenger database. The following SQL can be run in that private session.

~~~sql
SELECT current_database(), current_user;
SELECT rolsuper, rolcreaterole, rolcreatedb, rolreplication, rolbypassrls
FROM pg_roles WHERE rolname = current_user;
~~~

3. For a fresh empty Lab database only, initialize it as its dedicated owner. From the repository root in that same psql session, stop on the first error.

~~~sql
\set ON_ERROR_STOP on
\i labs/spector-lab/db/001-foundation.sql
\i labs/spector-lab/db/002-scenario-provenance.sql
\i labs/spector-lab/db/003-hybrid-twin.sql
\i labs/spector-lab/db/004-spatial-network.sql
\i labs/spector-lab/db/005-paired-benchmark.sql
\i labs/spector-lab/db/006-commercial.sql
SELECT version FROM spector_lab.schema_version WHERE singleton;
~~~

4. Expect one row with value 6. Existing v6 installations need no SQL for UI-06. Stop if another version is present. Rehearse its previously approved upgrade procedure on a private copy before changing retained data.
5. Supply `SPECTOR_LAB_DATABASE_URL` and `SPECTOR_LAB_TOKEN` from a private runtime secret store. Use the dedicated database and a separately generated random 32-byte value encoded as 64 hexadecimal characters. The Lab credential belongs only in the server environment, the local verification process and the access form. Keep it out of reports, tickets, URLs, logs and shell histories.
6. Leave `SPECTOR_LAB_GRAPH_FILE` unset for assumed matrices. If using licensed local routing data, install the exact pinned, validated MAPS-03 artifact documented in [LAB-04](LAB-04.md). Test that graph separately. Keep any optional process profiles in their own private directory. [UI-05](LAB-UI-05.md) covers cooperative time and memory limits and retention.

From the approved release directory, start the binary as the dedicated operating-system account. Adjust the binary path to the installation. These settings leave the listener on this machine only.

~~~sh
export SPECTOR_LAB_MODE=sandbox
export SPECTOR_LAB_BIND=127.0.0.1:8092
"${CARGO_TARGET_DIR:-target}/release/spector-lab"
~~~

## Verify the running candidate

Use a second local shell with Node 24, the matching trusted source, the expected build ID recorded at build time, and the same token supplied privately. The checker needs no database URL. Confirm the intended process owns this listener first. Run from the matching repository root.

~~~sh
export SPECTOR_LAB_MODE=sandbox
export SPECTOR_LAB_BIND=127.0.0.1:8092
export LAB_QA_ORIGIN="http://$SPECTOR_LAB_BIND"
export LAB_RELEASE_CHECK=yes
node labs/spector-mobility-lab/tests/release-check.cjs
~~~

A nonzero exit blocks acceptance. Inspect the named step locally without copying secrets into diagnostics. The check uses bounded GET requests to the literal loopback address. It follows no redirects. It compares the gate and static bytes to local source, including JS, CSS, four SPECTOR logos and bundled notices. It checks MIME types, response policy headers, missing-credential denial for the registry and configuration, and the authenticated configuration's expected build, synthetic modes, engine capabilities and limits. It checks received bytes and headers for the supplied credential. Only the configuration request carries the token. The checker never reads private run records, enqueues work, writes files or changes service settings.

A successful configuration request exercises database connectivity. Worker execution still needs a separate disposable acceptance run. Use the live suites on a clean `spector_lab_test` per suite, with dedicated credentials. Verify repeated simulation outputs, cancellations, profile limits and evidence handling. Never set the disposable-test flag on a retained installation. Verify the light and dark branding, English and Arabic layouts, print output and offline evidence playback on target devices. Use synthetic demonstration names free of personal, contractual or confidential information. Review the raw evidence contents before sharing. A file digest confirms byte consistency only when compared against a trusted reference. It provides no proof of authorship or field performance.

## Upgrade and rollback

1. Schedule a maintenance window and stop new submissions. Close automatic series and confirm there are no queued or running jobs in the registry. Keep the prior executable, source, private configuration and verified backup of the dedicated database. Preserve profile files, run evidence and any pinned graph separately. Rehearse restoration in an isolated environment.
2. Stop the old process gracefully. A stop during execution can cancel a running job. A replacement worker can pick up retained queued jobs. Never run two candidate services on the retained installation during validation.
3. Start the new binary with the same approved sandbox settings. Repeat the local checks with the new build ID and matching source. Compare retained identifiers and selected historical reports to pre-upgrade records. Verify lock and sign-in behavior with the trusted operator.
4. If acceptance fails, keep access closed. Preserve diagnostic evidence and any records written since the upgrade. Stop the candidate, reinstate the prior approved binary and configuration, and run the checks appropriate to that version. UI-06 leaves schema 6 intact. Do not overwrite the database during a binary rollback. If data recovery is necessary, restore to a separate database and reconcile differences under owner review.
5. During normal operation monitor queue length, failed jobs, credential access, free storage and profile retention. The installation permits eight pending jobs including the running one, one running worker and 128 retained runs. Export and review evidence before any explicitly authorized cleanup. Browser lock clears session state while retained jobs and exported files persist independently.

## Separate decision before any remote access

| Review area | Evidence required before opening access |
| --- | --- |
| Owner and scope | Named deployment owner, approved environment, authorized audience and rollback owner |
| Access boundary | Identity controls covering the entire hostname, including static files and API, deny-by-default testing, and a documented credential rotation procedure |
| Transport | Approved private path to loopback, TLS verification, protected origin, no direct public listener, and no user-supplied upstream selection |
| Data | Synthetic-only demonstration set, approved export recipients, retention schedule, backup restoration drill and redacted service logs |
| Operations | Cache bypass, authenticated and unauthorized route checks, admission limits, process monitoring, target-host measurements and a tested disconnect procedure |

Keep remote access closed until this review is complete. A shared Lab token does not provide individual identities, roles, tenant isolation or an operator audit trail. Enterprise use with real dispatch data requires its own data agreement, identity model, access review, field validation and integration work. No real pricing, incentive, dispatch or passenger action is enabled by this release.
