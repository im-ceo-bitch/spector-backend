# CORE-08.1 · Ride Rescue · early pickup review

Upstream main 564b32c1d2845407cd1aa4b40b9b0696b75eba70. The packer records
the local baseline commit made from this archive. No dependencies added.
Rust entry point: spector_trip::rescue::assess. Pure advisory v1, offline only.

## Operator value and scope
A driver has accepted, the passenger is still waiting. CORE-03 can review
an accepted order after 20 minutes, while its original 15-minute assignment
budget may already be spent. Earlier human review may preserve a chance to
help. No cancellation prediction, blame, automatic reassignment, price
change or passenger-visible feature. No measured savings yet.

## Inputs and decisions
Use a trusted clock, current authenticated tenant, graph fingerprint, trip
and control from one snapshot. Match every fix to that scope, revision and
assignment. Provide up to 256 distinct, time-ordered GPS fixes from acceptance
onwards, covering at least 120 s with gaps <=30 s. Use actual observation
times, consistent road-distance-to-pickup measurements, and fresh pickup ETA
in seconds at each fix. Reset history on reroute, change of pickup or driver.
Keep one sample immediately before the window. Downsample high-frequency data
without hiding uncertainty, discontinuities or known congestion. Data older
than 15 s at the latest fix or unreliable matches require a tracking refresh.
These are pilot heuristics, not calibrated thresholds. ETA is for approach only.

Outside accepted state or during existing review, defer to lifecycle.
Within 100 m or 60 s avoid replacement prompts. A 40 m closing movement,
a distance range above 60 m or an ETA improvement of at least 60 s suppresses
replacement review. Traffic is caller-supplied. If missing, investigate traffic.
Even a clear-road stall only warrants checking with the driver. A candidate
must be independently eligible in Dispatch, fresh and distinct. A replacement
review needs 120 s estimated net advantage after 60 s handover allowance and
elapsed incumbent time, plus an available offer attempt and sufficient original
deadline. The alternative ETA is an estimate, not a guarantee or reservation.
Current logic cannot independently verify traffic, map projections, actual
availability, or intent. Moving away and unstable routes need separate analysis.

## Reproducible checks
Rust 1.100.1. cargo fmt --all --check
cargo test --locked -p spector-trip --test rescue
cargo test --locked -p spector-trip
cargo clippy --locked -p spector-trip --all-targets -- -D warnings
Synthetic fixture stalled_before_deadline: 420s current, 120s backup, 60s
handover, 240s estimated advantage. Baseline due_decision returns no action.
14 rescue tests plus 9 existing trip tests. No DB, network or fleet needed.
