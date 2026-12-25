# Spector hybrid infrastructure — approved Block 13 strategy
Updated 2026-12-22. Goal: zero additional hosting spend for development and
synthetic demonstrations, within the account's remaining free allowances.
No paid service activation, billing change, or cloud resource provisioning
was performed in this source release.

| Cloudflare free capability | Intended role |
| --- | --- |
| Workers + Static Assets | Public static presentation; lightweight authenticated API gateway, not solver |
| DNS, TLS, CDN, Tunnel | Ingress; outbound-only connection to private Mac service |
| Access | Restricted evaluation dashboard and machine-to-machine policy |
| D1 | Optional small metadata/read-model of exported synthetic runs; never main trip or fleet state |
| R2 Standard | Versioned compact public-safe map tiles and synthetic reports within remaining allowance |
| KV | Infrequently changing configuration/manifest cache; not authoritative locks |
| Queues | Optional coarse simulation-job messages; not per GPS sample or trip event |

Prefer using the existing Cloudflare account and resources after inventory.
The dashboard and gateway belong in the separate interface/deployment work.
Workers Free limits include 100k script requests/day, 10ms CPU/request;
static assets are free/unlimited within platform constraints. D1 has 5GB total,
5m rows read/day and 100k rows written/day. KV includes 1GB and 1k writes/day.
Queues include 10k operations/day (write/read/delete each count, not message
count), 24h maximum retention. R2 Standard includes 10GB-month plus 1m
Class A and 10m Class B operations/month; requires a subscription and can
bill excess usage. Account-wide existing projects consume the same quotas;
do not automatically create billable resources or upgrade plans.
Reference: https://developers.cloudflare.com/workers/platform/limits/
https://developers.cloudflare.com/workers/static-assets/billing-and-limitations/
https://developers.cloudflare.com/d1/platform/pricing/
https://developers.cloudflare.com/r2/pricing/
https://developers.cloudflare.com/kv/platform/limits/
https://developers.cloudflare.com/queues/platform/pricing/
https://developers.cloudflare.com/containers/platform/pricing/

## MacBook native services
Intel MacBook Pro 2018, 8GB RAM, approximately 512GB SSD:
native Rust server, PostgreSQL 17, local graph/catalog compilation, routing,
ETA, dispatch and later simulation. Start with one verified city graph and
one or two heavy jobs, reserve memory for macOS and PostgreSQL, benchmark
actual available disk and RAM. Prefer native tools over Docker Desktop
virtualization. Container deployment is not required. Do not run a live
million-user test on the laptop. Keep raw per-event synthetic totals local;
export summarized reports rather than saturating cloud write/request quotas.

Do not put real passenger/driver PII or production GPS in the presentation
storage. Use distinct credentials, synthetic-only datasets, authenticated
gateway and request quotas. Never expose PostgreSQL to the Internet. The
dashboard can display last exported aggregates while the Mac is asleep or
offline; live computation cannot. Rate-limited asynchronous jobs and a
bounded local resource scheduler are future integration/Sandbox work.

Existing GitHub Actions that automatically trigger paid Containers deployment
must be disabled or made manual for the hybrid path **before** applying
archives. The update extractor protects workflow paths; this ZIP cannot
silently change remote workflows or provision a tunnel. No cloud deployment
or native installation on the user's Mac has been executed. Separate
Infrastructure/Enterprise Integration work must inventory the account,
install and test the gateway, configure secrets, and verify billing.

## Simulation & Sandbox (18)

Block 18 simulation CPU and memory run locally on the native Mac/Linux process, with existing free ingress for private polling if configured. No added Cloudflare service or persistent simulator database. Export a completed report before process restart.
