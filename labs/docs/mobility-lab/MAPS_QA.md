# Local map review in Mobility Lab

The Map review tab belongs to the connected sandbox workspace. The regular Lab session and polling continue normally. No Lab credentials are sent into the viewer. The file, coordinates, issue drafts and observations are held in the browser. No upload API, trip collection or changes to the experiment registry are involved.

## Check the map

1. Connect to the private Lab over HTTPS or localhost, open **Map review**, and choose the original **Spector-Maps-Lab.html**. This is a local, self-contained WebGL 2 viewer. A different or modified HTML file will be rejected. A full snapshot needs considerable memory, so start with a desktop browser.
2. Choose a pilot city or the Saudi overview. In Tashkent, try **Fidoiylar 29**, select an entrance and check the coordinates. In Riyadh, try **Amr Bin Umaia Azzamri Road 7054**. Street numbers, access and stopping permissions require separate field confirmation.
3. Select an issue type, enter an observation, and save it. Changing the selected point clears the unsaved draft. The interface language follows Lab. Labels inside the viewer have their own language control.
4. **Import JSON** accepts matching iOS observations or files exported from Lab. Import appends only after every observation passes checks. Repeated imports can duplicate records. Review the list and remove unwanted records before exporting. Imported notes do not change the map, classifier or road graph.
5. **Show on map** opens the original region and theme at the recorded coordinates. The map receives no free text from the note. Select a visible object to read current data. A selected entrance carries its own source ID and coordinates, even when the title refers to the building.
6. **Export JSON** saves exact coordinates to a local file. Use test locations and avoid identifying information. Review the file before sharing it. Closing the map keeps saved notes in this tab. Clear the list, reload or lock Lab to discard them. Clearing the tab does not remove downloads.

## Observations v1

UTF-8 JSON, up to 512 KiB per import, 1–100 observations, up to 100 retained in the tab. Additional fields or an unfamiliar schema reject the entire file. Each record identifies its declared map release by the **regional PMTiles** digest. This differs from the digest of the complete offline HTML. Matching the declared version does not authenticate the author or prove that a field visit occurred.

```json
{
  "schema": "spector.maps.observations.v1",
  "observations": [{
    "source": "ios",
    "region": "uz-tashkent",
    "map_sha256": "e4520538a3dc5a7df777d7569eec3ae62997f8f66bb5ec06bf20865673779572",
    "zoom": 17.5,
    "dark": false,
    "selection": {
      "id": "relation:13068899",
      "lon": 69.3620807,
      "lat": 41.2416695,
      "name": "Fidoiylar ko'chasi, 29"
    },
    "category": "entrance",
    "note": "Example for offline import"
  }]
}
```

- Source is ios or lab. A selection ID can be omitted or null for a free point. Otherwise the allowed pattern is `^[a-zA-Z0-9:_-]{1,140}$`.
- Region names, authorized archive identifiers and viewing bounds are in labs/spector-mobility-lab/src/maps.js. Longitude and latitude are finite WGS84 decimals. A permitted viewing coordinate does not establish service coverage.
- The category is address, geometry, entrance, label or other. The name is nonblank and up to 256 UTF-16 code units. Imported notes can be empty and are limited to 500 UTF-16 code units. The UI requires text to save a new Lab note.
- Dark is a Boolean and zoom is a finite number from 0 to 20.01. No raw traces, account data, passenger information or credentials belong in this schema.

## Update and test

The top-level Lab page permits same-origin frames only. The dedicated /maps-host.html route has an isolated script-only sandbox and denies remote network access. The host verifies SHA-256 against its pinned value before rendering the very same bytes in a second sandboxed frame. Both hops check the message channel, source window and origin. The host receives the file and map controls only. It never receives notes or API state. An embedded local package can supply its own host Blob URL on file URLs only.

On an authorized map release, update the trusted HTML digest in maps-host.html. Update the archive allowlist, bounds, iOS pins and test fixtures together when regional data changes. Never set the expected digest from a file supplied to the running Lab. Check unavailable WebGL, a corrupt file, both pilot cities, the overview, import/export, lock cleanup and RTL layout. Browser checks with a mocked API do not validate deployment or PostgreSQL.

Run these from the backend root.

```sh
cargo test --locked -p spector-lab
cargo clippy --locked -p spector-lab --all-targets -- -D warnings
(cd labs/spector-mobility-lab && npm run check)
```

## Offline edition

The optional offline review file contains the same embedded map and the review screen. It has no server connection or authentication. Save it locally, then open it as a file in a current desktop browser with WebGL 2, Web Crypto and DecompressionStream. The button below the notes saves the original map file for use with the authenticated Lab. The offline file itself is not a valid input for the connected Lab.

The packager checks the embedded viewer against the host pin. The offline edition repeats verification in the outer file document because Chromium does not provide Web Crypto in the nested opaque frame. Only that same immutable verified Blob may enter the local renderer. This guards against corrupt payloads. Distribute the complete wrapper through a trusted channel and verify its published checksum independently.

With Python 3.11+, Playwright, Chromium and a verified viewer in OUT, use new destinations for the HTML and report.

```sh
python3 labs/scripts/maps_review_offline.py "$OUT/Spector-Maps-Lab.html" "$OUT/Spector-Map-Review.html"
python3 labs/scripts/maps_review_check.py "$OUT/Spector-Map-Review.html" \
  --chromium "$CHROMIUM" --report "$OUT/map-review-check.json"
```

The optional --fixtures argument takes a directory with three small test-only JSON files named sample-uz-tashkent.json, sample-sa-riyadh-ruh.json and sample-sa-national.json, containing one exported iOS record per region. The check verifies map loading, addresses, notes, switching regions, RTL layout, no HTTP requests and the exact extracted file digest.

## Navigation review

The authenticated Lab also accepts the pinned Spector-Maps-Navigation.html using navigationPin. The first pin remains reserved for the prior map snapshot and the offline review wrapper. Update neither pin from an input file at runtime. In the navigation viewer choose a city and open the simulated journeys. The local custom route action stays disabled inside Lab. The examples carry synthetic observations only. Close playback before choosing a building or importing a note to investigate. The new desktop host and map release must be installed together before expecting this in a deployed Lab.
