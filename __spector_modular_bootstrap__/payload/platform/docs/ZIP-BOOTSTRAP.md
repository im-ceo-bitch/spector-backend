# ZIP bootstrap installation (modular v1)
The one-time upgrade archive is not a regular owner update. It requires the trusted
bootstrap-enabled apply workflow and the modular deploy workflow to be committed
by the maintainer before uploading the archive. Never submit it to the old
extract-only updater. The archive holds an inert wrapper so the old extractor
cannot overwrite active source paths. If that wrapper was inadvertently committed,
stop and ask the maintainer to remove only the wrapper before retrying from main3.

The bootstrap manifest pins the exact uploaded main3 tree (373 tracked files),
except the two manually installed workflow files and the one bootstrap archive.
All migrated files are byte-verified; obsolete tracked paths alone are removed.
The applied source matches Spector Modular Baseline v1 plus this install note;
the bootstrap-capable apply workflow is an externally reviewed variant of the
regular apply workflow contained in the original full snapshot. The original
modular-migration-manifest.json remains a historical receipt for the full snapshot;
the actual bootstrap installation uses its own manifest and pinned archive SHA.
Continue normal updates only using owner-specific core/maps/labs manifests.
The bootstrap workflow refuses legacy ZIPs, a mixed batch or a different main3.
No secrets or local ignored artifacts may be replaced. Repository history stays
intact. Build, test and CI run before publication. Deploy remains sandbox-only;
use verify-only or keep SPECTOR_MAC_DEPLOY_ENABLED disabled until ready.
