//! Validate locally acquired immutable regional OSM extracts; never fetch map data.
use anyhow::{ensure, Context, Result};
use spector_geocoding::{build, model::*, Engine};
use spector_map_data::Catalog;
use spector_road_graph::storage;
use std::path::PathBuf;

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    ensure!(
        args.len() == 2,
        "usage: verify_regions CATALOG_ROOT GRAPH_DIRECTORY"
    );
    let catalog = Catalog::new(&args[0]);
    let cases = [
        (
            "riyadh",
            vec![
                ("Al Thager Park", "way:53193797", Language::En),
                ("مسجد إبراهيم الزيد", "way:1300474444", Language::Ar),
            ],
        ),
        (
            "makkah",
            vec![
                (
                    "Hotel Pullmann ZamZam Makkah",
                    "node:5077417300",
                    Language::En,
                ),
                ("فندق إيلاف كندة", "node:5434306441", Language::Ar),
            ],
        ),
        (
            "madinah",
            vec![
                ("Huda Taiba Hotel", "node:3808068056", Language::En),
                ("فندق نسك المدينة", "node:3808072459", Language::Ar),
            ],
        ),
        (
            "jeddah",
            vec![
                ("Terminal 1", "relation:20056128", Language::En),
                ("صالة ١", "relation:20056128", Language::Ar),
            ],
        ),
    ];
    for (city, queries) in cases {
        let region = format!("{city}-sample");
        let g = storage::load(&args[1].join(format!("{city}.json")))?;
        let snapshot = catalog.open(&region, Some(&g.artifact().source.map_release))?;
        let artifact = build(&snapshot, "osm", &g)?;
        let engine = Engine::new(artifact, &g)?;
        let a = engine.artifact();
        println!("{city}: {} places, {} mapped pickup evidence, {} excluded ways, {} missing/invalid geometries",
            a.stats.indexed_places,a.stats.mapped_pickup_evidence,a.stats.pickup_excluded_ways,a.stats.missing_or_invalid_geometry);
        for (query, id, language) in queries {
            let response = engine.search(SearchRequest {
                query: query.into(),
                structured_address: None,
                language: language.clone(),
                near: None,
                radius_m: None,
                category: None,
                limit: 20,
                fuzzy: true,
            })?;
            let hit = response
                .hits
                .iter()
                .find(|h| {
                    if id.is_empty() {
                        h.place.category == Category::Airport
                            && h.place.name_en.as_deref() == Some("Terminal 1")
                    } else {
                        h.place.id == id
                    }
                })
                .with_context(|| format!("{city}: expected source object for {query}"))?;
            let p = hit.place.coordinate;
            let reverse = engine.reverse(ReverseRequest {
                selected_place_id: None,
                coordinate: p,
                radius_m: 200.,
                limit: 20,
                language,
            })?;
            ensure!(
                reverse
                    .places
                    .iter()
                    .any(|near| near.place.id == hit.place.id && near.distance_m < 1e-6),
                "reverse missed exact mapped point"
            );
            let pickup = engine.pickup(PickupRequest {
                coordinate: p,
                radius_m: 200.,
                limit: 5,
                driver_origin: None,
                site_id: None,
            })?;
            ensure!(
                !pickup.stopping_permission_verified
                    && !pickup.pedestrian_access_verified
                    && !pickup.curb_side_verified,
                "unverified claim"
            );
            ensure!(
                pickup
                    .candidates
                    .iter()
                    .all(|c| c.passenger_offset_m <= 200. && c.requires_local_confirmation),
                "invalid pickup candidate"
            );
            println!(
                "  {query:?}: {} {:?}, {} nearby results, {} pickup suggestions",
                hit.place.id,
                hit.place.geometry_kind,
                reverse.places.len(),
                pickup.candidates.len()
            );
        }
    }
    Ok(())
}
