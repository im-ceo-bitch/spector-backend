# Spector Pricing & Fare Engine 0.14.0

Saudi domestic mobility, private operator API; exact money is integer SAR
halalas (100 halalas = 1 SAR). The Rust policy engine uses the existing pinned
Spector road/ETA, immutable trip, PostgreSQL and standard integer arithmetic.
No external payment API, pricing SaaS, tax invoice generator or new package.

## Regulatory boundary

The Saudi Official Gazette's 2025 fare-policy section describes
review/approval of taxi fares and the fare mechanism proposed by electronic
intermediation providers. The Royal Commission for Makkah City's public taxi
operator documentation also specifies regulatory fare/meter compliance.
ZATCA confirms the Saudi standard VAT rate increased to 15% on July 1, 2020.
These references are not a licence or proof of the current operator's
particular approved fare, metering rule, VAT registration or tax treatment.

Sources checked for this implementation:
- Umm Al-Qura Official Gazette, issue 5104, 2 Sep 2025, page 125:
  https://www.uqn.gov.sa/cdn/?url=wp-content%2Fuploads%2F2025%2F9%2F%D8%A7%D9%84%D8%B9%D8%AF%D8%AF+5104.pdf%D8%A7%D9%84%D8%B9%D8%AF%D8%AF+5104.pdf#page=125
- Royal Commission for Makkah City, taxi operator EOI, fare/meter requirements:
  https://www.rcmc.gov.sa/getattachment/565dbfa1-d2dc-4058-9d4c-cc34cedd6f71/RCMC_EOI-for-Makkah-Taxi_EN.pdf#page=7
- ZATCA, About VAT: https://zatca.gov.sa/en/RulesRegulations/VAT/Pages/About-VAT.aspx

All numerical fare examples here and in tests are **invented Sandbox
fixtures**, not official Saudi rates. No active tariff is seeded and the
server cannot quote without an operator-published tariff. Production
accepts only operator-attested policy records with nonempty references;
this is an internal gate, not automatic verification with the regulator.
Before real use the licensed operator must supply its actual authorization,
approved tariff formula/caps and the tax treatment, published to customers
as applicable. Standard 15% VAT supports inclusive/exclusive configurations;
not_charged is explicitly operator-attested, not assumed exempt or a legal
zero-rate determination. No actual tax invoice, fiscal signing or payment.

## Tariff and fare semantics
- Market label: Riyadh, Jeddah, Makkah, Madinah, Dammam, or SaudiNational;
  graph SHA and service class bind the policy to the appropriate verified
  graph. Region label is supplied by an operator; not a government geofence.
- Tariff code/version/id are immutable, with effective dates and a quote TTL
  of 10–900 seconds. A code's live tariff windows must not overlap and
  versions increase. Retire stops new quotes and acceptance immediately,
  without modifying historical quotes or existing agreements.
- app_upfront uses passenger pickup-to-dropoff road distance (metres,
  rounded up), expected driving time (whole seconds, rounded up), a fixed
  approved multiplier, booking fee, discount, minimum and cap.
  Driver-to-pickup distance is never part of this customer fare.
- meter_estimate uses base + route distance with zero estimated waiting
  charge. Per-minute rate describes prospective metered waiting, not inferred
  congestion waiting; it is not added from driving time. No app multiplier,
  booking, discount or commission. The estimate is **non-binding**, cannot
  be accepted/finalized through this API and does not replace a calibrated
  authorized taxi meter. Actual meter integration/reconciliation is deferred.
- Tolls: policy can request avoidance. If a permitted route uses tolls,
  evidence discloses it; no external toll database/extra charge is applied.
  Upfront agreed amount is not increased later. Airports, inter-city
  contracts, waiting or cancellation penalties, physical meter receipts,
  payments and regulatory integrations require later blocks/verified rules.
- No user-supplied distance/time, surge, commission or final amount. Demand
  Intelligence (Block 15) comes later; the configured multiplier is held
  fixed for one version rather than automatically increasing on demand.
  No personal traits or customer-specific targeting enter the calculation.

## Integer formula and rounding
For app pricing:
1. Distance = round_half_up(per_km_halalas * distance_m / 1000).
2. Time = round_half_up(per_minute_halalas * driving_seconds / 60).
3. Transport = base + distance + time. Multiply by configured basis points
   (10,000 = 1x); round half up to a halala.
4. Add booking, subtract fixed discount up to the adjusted amount, then clamp
   to nominal min/max. Report top-up and reduction separately.
5. Inclusive standard VAT: net = round_half_up(nominal * 10000/11500);
   VAT = nominal - net, gross = nominal. Exclusive: VAT = round_half_up(
   nominal * 1500/10000), gross = nominal + VAT. Not charged: net = nominal.
6. Indicative platform share = round_half_up(net * platform_share_bps/10000).
   Supplier share = net - platform share. These are **modeled economic
   allocation**, not payment balances, tax on commission, or accounting.

Min/max use the nominal tax convention, so an exclusive maximum excludes
VAT. Inclusive is recommended when setting a customer-facing gross cap.
Every component reconciles exactly; no floating-point monetary calculation.
Bounds: 2,000 km, 48 hours, 10m halalas per rate/nominal cap, max multiplier
2x. These are safety bounds, not proposed tariffs. For example a synthetic
30.20 SAR VAT-inclusive fare at 15% has net SAR 26.26 and VAT SAR 3.94.

## Private REST v1

| Verb | Path | Description |
|---|---|---|
| POST | /v1/fare/tariffs | publish immutable tariff (201 or 200 replay) |
| GET | /v1/fare/tariffs?after_id=&limit= | bounded tenant tariff listing |
| GET | /v1/fare/tariffs/{id} | tariff record/retirement |
| POST | /v1/fare/tariffs/{id}/retire | retire idempotently |
| POST | /v1/trips/{id}/fare/quotes | calculate trusted graph passenger route and persist quote |
| GET | /v1/trips/{id}/fare/quotes/{quote_id} | original quote |
| POST | /v1/trips/{id}/fare/accept | commit eligible unexpired upfront quote |
| POST | /v1/trips/{id}/fare/finalize | record agreed fare on completed trip |
| GET | /v1/trips/{id}/fare | accepted terms and optional final fare |

All operations private/no-store and tenant-bound; mutations require
read_write operator token, read-only can query. No public passenger payment
endpoint. Configure a verified active graph first. Capability
pricing_fare_rest_v1 advertised only with pricing storage, trip and ETA.
Quote request contains {quote_id,tariff_id,expected_revision}, server derives
graph, policy, route and all amounts. Issue uses a fresh route snapshot
within 10s and quote TTL no later than tariff expiry. Same quote ID/request
returns the recorded response even after expiry or state change; changed
request with same ID conflicts. One agreed quote per trip; accept request
{quote_id,expected_revision} before InProgress, and quote can survive
assignment revision if the unchanged trip is still pre-pickup and the accept
uses current expected revision. Same acceptance request replays even after
trip progress/retirement; another quote conflicts. Finalize request
{expected_revision} only after Completed. Never reprice the accepted amount;
returns immutable agreed breakdown. Cancelled/aborted trips do not finalize
a completed-ride fare. Trip state transitions remain backward-compatible and
pricing is opt-in; no ability to claim payment or enforce collection.

Quote, acceptance, and finalization use the trip row lock, tenant-qualified
FKs, and a single transaction. Tariff row share/update locking serializes
retirement with issuance/acceptance. No new quote once acceptance exists.
Unaccepted expired/retired quotes cannot be accepted. Accepted terms may
finalize after expiry/retirement. Policy versions are serialized on publish.
No recurring automatic charge or background task created.

## Infrastructure
Native Rust on Intel MacBook, local PostgreSQL. Cloudflare free gateway,
static assets or selected synthetic summaries may be used later; no paid
compute, no cloud database, token, Google Maps or payment dependency.
Neither production rollout nor real-world tax/fare compliance certification
is performed by this source archive.
