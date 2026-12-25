# Spector Mobile Integration 2.0 — Saudi passenger sandbox
This is a real authenticated sandbox API, **not a production passenger launch**.
Use the cumulative iOS 08 update together with this backend.

## Origin split
- Native Mac Rust and local PostgreSQL continue to run the same 18 blocks.
- Operator REST: loopback 8080; private gRPC: loopback 50051. The iOS app does not use either credential or port.
- Dedicated passenger HTTPS origin: configure Cloudflare Tunnel to forward **only** to loopback 8081. This Rust listener exposes only health, scoped mobile routes and public versioned vector tiles. Do not tunnel 8080, 50051, or PostgreSQL. No new paid service is required by this code.
- A user-configured HTTPS origin is mandatory in iOS; tokens in iOS Keychain are device-only, expire, and are independent of operator auth. No redirects with credentials. No real transport or funds. Use synthetic data.

## Run
1. Apply cumulative ZIP to backend, preserve your existing unpack/deploy workflows. Back up the dedicated sandbox DB; migrations 0011–0012 apply on native startup.
2. Configure `DATABASE_URL`, `SPECTOR_API_KEYS_JSON`, a verified regional `SPECTOR_TRAFFIC_GRAPH_PATH` and native Rust build (see MACBOOK_SANDBOX.md). Start `bash scripts/run-native-sandbox.sh` without mobile sessions first.
3. In another private terminal with the same operator configuration and graph:
   ```sh
   python3 scripts/mobile-pair.py --demo --out secrets/mobile-pilot
   ```
   This publishes four clearly synthetic fixed app-upfront tariffs for the graph and creates a 24-hour pairing. If the operator already published eligible tariffs, supply one to four `--tariff UUID` arguments; optionally `--tenant UUID`. Session rotation may reuse `--session UUID`. Keep both generated files private; the server receives only the digest registry. The script does not provision a real fleet or authorize transport.
4. Stop the native server gracefully, then restart:
   ```sh
   export SPECTOR_MOBILE_SESSIONS_JSON="$(cat secrets/mobile-pilot/sessions.json)"
   export SPECTOR_MOBILE_HTTP_ADDR=127.0.0.1:8081
   export SPECTOR_MOBILE_GAZETTEER_PATH=/absolute/path/gazetteer.json
   export SPECTOR_MOBILE_MAP_ARCHIVE_PATH=/absolute/path/region.pmtiles
   export SPECTOR_MOBILE_MAP_SHA256="$(shasum -a 256 "$SPECTOR_MOBILE_MAP_ARCHIVE_PATH" | cut -d' ' -f1)"
   export SPECTOR_MOBILE_MAP_BASE_URL=https://YOUR-PASSENGER-ORIGIN
   export SPECTOR_MOBILE_SIMULATION_SCENARIO_PATH=examples/simulation/riyadh-airport.json
   bash scripts/run-native-sandbox.sh
   ```
   Keep private operator port on loopback. Configure HTTPS tunnel to **mobile port 8081 only**, check /health/ready and that /v1/trips returns 404 on HTTPS edge. No automatic Cloudflare configuration is performed by the update.
5. Upload cumulative iOS ZIP to the iOS repository, unpack, build/test in Xcode. In the app, Profile → backend diagnostics, enter HTTPS origin and pairing code from `passenger-code.txt`; tap Connect; close/reopen the app. Only the dedicated passenger code may be entered. The app explicitly identifies the server sandbox. If no code is installed, local demo remains separate.
6. Use Saudi coordinates inside your pinned graph's coverage. The tiny synthetic Riyadh fixture serves its limited test corridor only, not all Saudi Arabia. For a real regional map demo, import and verify OSM data and graph using the earlier blocks. Seed synthetic fleet/session and current fixes using the existing operator REST paths; otherwise booking remains Requested. A pairing created with --demo may explicitly simulate the next driver action on its own assigned booking; ordinary pairings cannot. Operator commands remain private.

## Passenger contract
| Method | Path | Meaning |
|---|---|---|
| GET | /v1/mobile/session | Verify sandbox, session expiry, service classes |
| POST | /v1/mobile/route | pickup/dropoff {lat,lon}; real pinned road geometry, ETA, graph SHA |
| POST | /v1/mobile/quotes | same journey; server-issued synthetic integer SAR/halala quotes |
| POST | /v1/mobile/bookings | booking_id, quote_id, expected_total_halalas |
| GET | /v1/mobile/bookings/active | active owned trip or null; recovery |
| GET | /v1/mobile/bookings/{id} | actual revision/status and fresh assigned vehicle snapshot if available |
| POST | /v1/mobile/bookings/{id}/cancel | authenticated rider cancellation before trip begins |
All protected responses no-store; 401 unknown or expired pairing, 404 unknown/cross-session ID, 409 stale quote or conflicting request, 503 limits/unavailable.
Quote preview creates no trip. Confirmation atomically records a canonical trip, fare quote, agreement, journal and ownership; a repeated booking ID cannot make a duplicate. One active ride per session; all other rides isolated, even within the same tenant. Retired/expired fares cannot be accepted. The same existing Rust graph/ETA, pricing and dispatch engines run; no duplicate algorithms.
Dispatch attempts once with stable ID after durable booking. No supply leaves Requested; an operator may retry with a new dispatch ID. A failed dispatch does not erase a successfully booked ride. Polling returns only fresh, published, accurate assigned GPS and route-derived ETA when available; stale telemetry and terminal rides do not expose a position. No private fleet/driver IDs in passenger JSON. The database mode marker rejects production.

## Deliberate pilot limits
- One passenger, two endpoints, cash-selection test marker, configured economy/comfort/business/XL only. No electric mapping (backend Premium is not electric), no real payments, preferences, passenger ratings, receipts, account login, or driver contact.
- In the paired mode MapLibre renders Spector vector tiles and search/reverse/pickup come from Spector geocoding. Apple MapKit map/search remain only in the separate local demo. Native client re-pairing is required if an old connection has no map manifest. Map pack, gazetteer and traffic graph must share fingerprints. No national real data pack is shipped. Optional licensed glyph endpoint for Noto Sans labels: set SPECTOR_MOBILE_MAP_GLYPHS_URL with {fontstack}/{range} placeholders. Verify Arabic shaping and glyph rights before a Saudi presentation.
- Foreground polling, not APNs/live off-app events. Live Activity marks both sandbox modes as demo, remote freshness is limited. Driver names, plates and contact not fabricated.
- 128 configured sessions max, pairing expires within seven days, bounded per-session outstanding offers (40), global/CPU permits. Expired unbooked offers pruned when issuing new ones for that session; booked test records retained for recovery/audit. For external pilots add a planned retention job, abuse controls, rate limits and load validation; not production security certification.
- Only sandbox DB and synthetic tariffs allowed. Production requires separate onboarding/auth, regulatory review and contracts, real graph/traffic verification, data retention, security and operational hardening. The public listener exposes only an operator-enabled, session-isolated sandbox experiment preset; it never exposes arbitrary operator scenarios or credentials. Production simulation remains disabled.

### Fixture coordinates used in the automated smoke
The synthetic road fixture smoke uses pickup latitude 24.7, longitude 46.6705 and destination latitude 24.7, longitude 46.6718. Its synthetic vehicle fix is latitude 24.7, longitude 46.6702. These are limited test coordinates; do not describe the fixture as national coverage.


## Complete map and demonstration setup
Build the verified gazetteer and map archive from the exact same snapshot and graph (see blocks 02, 03, 06, 07):
```sh
spector-geocoding build --map-root "$MAP_ROOT" --region "$REGION" --release "$RELEASE" --dataset osm --graph "$SPECTOR_TRAFFIC_GRAPH_PATH" --output gazetteer.json
spector-maps-delivery build --map-root "$MAP_ROOT" --region "$REGION" --release "$RELEASE" --graph "$SPECTOR_TRAFFIC_GRAPH_PATH" --gazetteer gazetteer.json --output region.pmtiles
```
The server rejects mismatched graph and gazetteer. Configure the public map origin to match the passenger tunnel's HTTPS hostname. Maps are public license-attributed data, never ride records. Test both map styles, tiles and /v1/mobile/session. Provide sufficient licensed font glyphs for labels; without them the UI says labels are unavailable. A region such as Riyadh is the first practical target on an 8 GB Mac; do not assume national graph/index/tiles fit in memory.
 
Operator may publish synthetic airport FIFO or directed regional corridor policies through the existing /v1/mobility endpoints. Allow-list their UUIDs with repeated `--mobility-policy UUID` when issuing a pairing. The quote stores the applicable policy identity in migration 0012; airport booking claims the head of the queue using the real mobility planner, never falls back to generic dispatch for a bound queue. Conflicting overlapping policies fail closed. Regional policy is checked against actual snapped endpoints, duration and distance before quoting. A retired bound policy cannot dispatch. A successful booking may remain requested when no eligible supply exists; operator intervention is then required. Pairing can be rotated using the same session ID.
 
## Added API
| Method | Path | Meaning |
|---|---|---|
| GET | /maps/current.json | Public immutable map release metadata |
| GET | /maps/{sha}/style-en.json or style-ar.json | Public native renderer style |
| GET | /maps/{sha}/tilejson.json and /tiles/{z}/{x}/{y}.pbf | Public attributed vector data |
| POST | /v1/mobile/search | Text, Arabic/English, near bias, category |
| POST | /v1/mobile/reverse | Nearby mapped labels, never verified postal address |
| POST | /v1/mobile/pickup | Evidence-ranked candidate road coordinates, local confirmation required |
| POST | /v1/mobile/context | Scoped availability count, demand with missing forecasts, allowed airport/corridor summaries |
| POST | /v1/mobile/bookings/{id}/advance | Demo-enabled own trip only; revision check, actual next transition |
| GET/POST | /v1/mobile/sandbox/runs | Scoped list/submit; 1k, 10k, 100k or 1m synthetic requests |
| GET | /v1/mobile/sandbox/runs/{id} | Scoped progress and actual comparison metrics |
| POST | /v1/mobile/sandbox/runs/{id}/cancel | Scoped cancel |
The operator controls scenario geometry, fleet, tariff and horizon in one validated JSON preset. Passenger input is only request count and run UUID; no arbitrary files, configuration or pricing. The simulation uses existing engine and compares its reference baseline to Spector; it is not an Uber measurement, concurrency load test or financial forecast. One CPU job globally, retained 16 process-local jobs, no database mutation. Report duration is virtual scenario time. A million simulated requests is an available requested workload, not a verified MacBook runtime/throughput claim. Simulation records disappear on server restart.

## Release gates before iOS testing
Set up the actual geographic release, server database and synthetic fleet with fresh telemetry, configured mobility policies, a private demo pairing, and Cloudflare HTTPS origin. Test on the target MacBook, including memory limits and map labels. Then build/test iOS on macOS (MapLibre package fixed at 6.31.0). Core Foundation and Rust tests do not replace this build or UI/device tests. No real payments, public production login, external operator console, driver application, APNs infrastructure, or Saudi government integration is asserted. Do not expose these sandbox credentials on real fleets.
