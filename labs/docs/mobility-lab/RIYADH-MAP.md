# Riyadh context map

Map data © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright),
available under the [Open Database License 1.0](https://opendatacommons.org/licenses/odbl/1-0/).
The two lossless WebP images are static cartographic renderings for a scenario
overview. They contain no vehicle positions, measured traffic, or route predictions.
Keep visible source credit with the map, including in screenshots and exports.

- Source [OSM France, Saudi Arabia](https://download.openstreetmap.fr/extracts/asia/saudi_arabia.osm.pbf), replication 7432463, 2026-12-27 00:34:50 UTC.
- The downloaded PBF matched OSM France's published MD5 2c94de4fc320fd74aea24cf9499a87ca.
- Pinned source SHA-256 3231e2157765a9eccea2218ef9c846a9f1c33c69e62a93eaf2e1d8f77e5ea120. The upstream URL rolls forward. Use the retained same-hash source for reproduction or review a new snapshot before refreshing both themes.
- WGS84 bounds west 46.26°, south 24.52°, east 47.14°, north 25.05°. Project the west/east boundaries linearly in longitude, and north/south boundaries with Web Mercator y. Dimensions 1800 × 1194 pixels.
- Provides a selection of major and local roads, links, airport runways, and park/green-space outlines from closed ways. Relation-only park geometry and roads outside the selected classes may be absent. For visual context only. No network tiles, routing graph or road accessibility restrictions are included.

Rebuild offline with Python 3.12, osmium 4.4.0 and Pillow 13.0.0 with WebP support.

```sh
python render_riyadh.py /path/to/saudi_arabia.osm.pbf /path/to/output
```
