# Block 16 validation

Native Linux; Rust 1.100.1, PostgreSQL 17.12, disposable databases only.
Synthetic Saudi-coordinate graph and synthetic operator policies; no actual
Saudi airport concession, fleet, passenger or airport/road data used.

| Verification | Result |
|---|---|
| Full workspace including all real PostgreSQL ignored tests | 116 passed |
| Mobility domain policy/graph/mode/time, geofence, GPS uncertainty, limits, directed corridors | 6 passed |
| Trusted route-pair road-snap guard, including unchanged ordinary ETA | passed |
| Real PostgreSQL atomic queue replay/reservation, stale GPS rejection, exclusive claim, expiry and retirement | passed |
| Eight native-server HTTP smoke scripts: core, traffic/ETA, fleet, trip, dispatch, fare, demand, mobility | passed |
| Mobility HTTP: scope/tenant isolation, immutable policy, capacity/FIFO, generic claim exclusion, infeasible route rollback, concurrent replay, retirement, directed regional ETA | passed |
| Isolated disposable production-mode HTTP: synthetic source rejected, operator-attested source accepted; switching marked DB to sandbox rejected | passed |
| External dependency name/version/source/checksum against Block 15 | 485 unchanged |
| Rust formatting, Clippy warnings denied; cargo-deny cached advisory/licence/source checks | passed |

The production-mode check uses synthetic test data exclusively on a NEW empty
disposable production-marked database, not production service or authority
approval. Reproduce with scripts/mobility-mode-smoke.sh using a new dedicated
disposable TEST_PRODUCTION_DATABASE_URL. Do not use the sandbox database or
any actual production system.

Airport admission and routing use bounded circles/selected road snaps, not
a surveyed terminal navigation system. If selected snaps fail the constraint,
the selected pair is conservatively rejected; no alternative-snap optimization
or gate/curb authorization is claimed. Tests demonstrate the engine with a
small connected map fixture; long intercity routes and real Saudi maps,
traffic, operator restrictions, airport geofences and route quality still
require operator data and benchmark validation. No live flight feed, load of
millions of simulated users, commercial gain or production deployment tested.
