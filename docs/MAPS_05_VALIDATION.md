# MAPS-05 validation — 2026-12-26

## Real regional inputs
OSM: 124,321 records, 71,129 categorized address, only 392 with building numbers and 392 with postcode. Counts describe tags, not verified building coverage. Overture: 7,748 separately licensed POIs in the pilot bounds. Combined searchable records: 132,069. Preserved graph SHA fdd2356050bc3d1638edfd1d5e85f90e622c92212e13e580059ef7fb6287a8e0. Preserved gazetteer SHA e079c3a6fdd78cc3e7b0db962d8ab1a804a37e6f32d1a7d5df056c861b235f5b.

## Search regression
Source-derived (not independently verified); exact-name samples intentionally select unambiguous source names. 472 total cases, 442 positive, 25 intentionally impossible numbers and 5 synthetically formatted short codes. Seven manually authored romanization cases; this is a small exploratory set. Same original 387-query corpus compared against MAPS04; new features tested only on MAPS05. Top1/3/10 and MRR@10 measured against expected source IDs, not actual passenger intent or verified postal locations.

| Set | Positive | Top1 | Top3 | Top10 | MRR@10 | Negative empty |
|---|---:|---:|---:|---:|---:|---:|
| Before | 362 | 351 | 353 | 354 | 0.9725 | 25/25 |
| After, same cases | 362 | 356 | 359 | 361 | 0.9889 | 25/25 |
| After, full corpus | 442 | 436 | 439 | 441 | 0.9909 | 30/30 |

| Stratum | Cases | Top1 | Top3 | Top10/negative empty |
|---|---:|---:|---:|---:|
| arabic_diacritics | 45 | 44 | 45 | 45 |
| arabic_exact | 70 | 69 | 70 | 70 |
| english_exact | 70 | 70 | 70 | 70 |
| english_typo | 45 | 44 | 45 | 45 |
| mapped_building | 50 | 50 | 50 | 50 |
| overture_exact | 50 | 50 | 50 | 50 |
| prefix | 45 | 45 | 45 | 45 |
| romanization | 7 | 4 | 4 | 6 |
| short_code_unavailable | 5 | — | — | 5 |
| source_alias | 30 | 30 | 30 | 30 |
| structured_address | 30 | 30 | 30 | 30 |
| wrong_number | 25 | — | — | 25 |

Linux debug, sequential in-process calls, warm index, excludes HTTP/Cloudflare/DB/queue. Baseline p50 1.68 ms and p95 4.21 ms. Final p50 4.55 ms, p95 10.72 ms, max 71.59 ms; cold graph+gazetteer+overlay+index 100.7 s, process peak RSS 399.8 MiB (Linux child process only). Richer search increases latency; no MacBook, concurrent-load or production SLA statement. The same-prefix regression found in the intermediate version was fixed (45/45 top1 final, previously 36/45). Ambiguous results and competing sources are kept; transliteration remains limited (4/7 top1, 6/7 top10), including split/compound Arabic names and transit POIs sharing names with buildings.

## Engineering checks
- 22 targeted Rust unit/integration tests passed (2 normalize + 13 geocoding + 2 delivery unit + 5 delivery integration). Includes checksum/provenance, deterministic pack, exact structured numbers, short-code unavailable status, cross-script retrieval, radius/category, pickup invariant even when supplemental layer enabled.
- Clippy all targets on both affected crates with -D warnings passed; locked offline server type check passed. Actual overlay built from the immutable real catalog and loaded with its expected SHA. No PostgreSQL was available for complete mobile-smoke; new REST assertions are included for CI. Bash syntax and YAML/embedded Python compilation validated.
- iOS patch: translated strings regenerated from source; actual Xcode/device build not performed. No GitHub or Cloudflare deployment made.
- The Apply workflow protects .github/workflows; backend ZIP deliberately excludes all workflows. Separate YAML requires manual replacement.

## Release gate
Pilot engineering update is ready for sandbox CI/device integration, not certified production parity with Yandex. Required before sales-ready claim: independently reviewed diverse Arabic/English/transliterated and verified building addresses, field-validated entrances, official licensed address access if needed, cross-city coverage, sustained latency and memory on the target MacBook, end-to-end authenticated API/Xcode tests and real operational data. Exact licenses and provenance remain part of the private data distribution. Aggregated metrics and test logs are in maps-05-evidence; the source-derived query corpus and individual results are in the separate licensed MAPS05 data package.
