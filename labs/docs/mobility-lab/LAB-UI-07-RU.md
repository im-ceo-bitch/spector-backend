# LAB-UI-07 · Russian localization

## Baseline and scope

- Remote accepted main: `59eb9439d2f513517d50d55981cdffc107354d97` (after UI-01–06).
- Exact local accepted snapshot: `5597e74fb9c67cf840d62577f819f6191921b4bb`.
- All previously existing changed paths were individually confirmed against main using their Git blob SHAs.
- Owner: Labs. This is an incremental Modular 2.0 overlay, not the previous six-stage archive.
- No changes to simulation mathematics, engine contracts, database schema, Core, Maps, dependencies outside Labs, deployment, or credentials. No Integration Request required.

## Behavior

The language selector offers English, Arabic and Russian even on the locked screen. English remains the default for a new browser. The selected language is stored as a validated three-language preference in localStorage (values en, ar or ru); denied browser storage is supported with in-memory language switching. No credential, report or scenario is stored with this preference. Russian is left-to-right; Arabic remains right-to-left.

All 779 effective interface dictionary keys have a Russian entry, including result tables, metrics, warnings, synthetic-data limitations, dialogs and operator briefs. Numbers use ru-RU; dates use ru-RU while retaining the existing Asia/Riyadh time zone. Catalog regions, profile labels, known zone/period labels and documented generator assumptions are translated for display only. User-supplied run names, canonical registered scenario names, raw JSON, IDs, hashes, source identifiers, SAR and technical protocol identifiers are intentionally left unmodified. Unknown future API errors use a localized generic error rather than inventing a diagnosis. Evidence packages remain language-independent.

The two local Cyrillic-only Inter WOFF subsets (regular and bold) are derived from the locally available Inter static fonts under the existing Inter SIL OFL 1.1 license. The existing `assets/inter-LICENSE.txt` covers them; license notices are retained in the font metadata. Latin and Arabic font assets, Cupertino icons and original brand images remain unchanged. No external requests or package dependencies are added.

## Apply

Verify the current checkout using the authoritative `platform/tools/modular_update.py preflight` before applying this overlay. Apply only on the accepted UI-06 state; rebuild/restart the existing Rust Lab service so embedded static assets are refreshed. Do not configure the domain or Cloudflare in this update. No database migration is needed.

## Verification

- Rust 1.100.1: workspace formatting, locked Clippy (Lab + simulation, all targets, deny warnings), 55 default Rust tests including the marketplace ablation example passed. External graph and database feature-gated test suites were not invoked as part of the localization patch.
- Node: 96 tests passed, including effective dictionary parity, static keys, locale formatting, language persistence and denied storage; Chromium fixture regression passed. All CJS QA scripts passed syntax checks.
- Real loopback Lab with disposable PostgreSQL schema 6: all 34 static asset bytes, MIME, security headers, auth/build/config and queue limits verified; 5 previous synthetic studies replayed with matching evidence (1,703,628 logical visits). This is not a concurrency test.
- Chromium: all seven screens at 1440, 768, 390 and 320 px, Russian locale persistence, theme and original data identity checked. PDF printed as one A4 page for the selected corridor study; inspected rendered output, including original black SPECTOR wordmark and symbol. Evidence Center regression also passed in Chromium and WebKit: five replayed studies, 15 layouts (three languages × five widths), original marks, local evidence import/export, presentation, print lifecycle, lock and read-only browser traffic.
- The screenshot instrumentation in WebKit attempts to inject a style; a minimal independent CSP test reproduced the warning even with `caret:initial`. The new localization regression intentionally disables screenshot capture in WebKit rather than weakening the service's CSP. Screens were visually reviewed separately.
- Final dedicated WebKit localization regression passed all seven screens at the four target viewport widths, including Russian preference persistence, theme changes, print lifecycle and unchanged registry; no page or console errors with screenshot instrumentation disabled.
