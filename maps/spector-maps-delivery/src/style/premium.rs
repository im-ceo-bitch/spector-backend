//! Spector's second-generation regional style. V1 uses the original renderer.
//! Keep road passes together: order_roads groups casings and fills by actual grade.
use super::FONT;
use serde_json::{json, Value};

pub(crate) const REVISION: &str = "spector-regional-04.2";

fn widths(major: bool, casing: bool) -> Value {
    // All widths are logical pixels. Casing grows with zoom and remains visible
    // across the variable-width links of an interchange.
    let mut stops = vec![json!("interpolate"), json!(["linear"]), json!(["zoom"])];
    for (zoom, express, street, border) in [
        (8, 1.0, 0.4, 0.55),
        (11, 2.2, 1.0, 0.8),
        (13, 4.1, 2.0, 1.05),
        (15, 7.8, 4.0, 1.35),
        (17, 15.0, 9.0, 1.75),
        (19, 32.0, 23.0, 2.0),
    ] {
        let width = if major { express } else { street };
        let w = |scale: f64| width * scale + if casing { border } else { 0.0 };
        let value = if major {
            json!([
                "match",
                ["get", "class"],
                ["motorway", "trunk"],
                w(1.05),
                "primary",
                w(0.87),
                w(0.57)
            ])
        } else {
            json!([
                "match",
                ["get", "class"],
                "secondary",
                w(1.45),
                "tertiary",
                w(1.23),
                ["service", "living_street"],
                w(0.56),
                ["secondary_link", "tertiary_link"],
                w(0.77),
                w(1.0)
            ])
        };
        stops.extend([json!(zoom), value]);
    }
    Value::Array(stops)
}

/// A warmer ground tone in the arid region keeps parks and water legible
/// without drawing invented vegetation or administrative boundaries.
pub(crate) fn apply(style: &mut Value, country: &str, dark: bool, addresses: bool) {
    let tone = |light: &'static str, night: &'static str| if dark { night } else { light };
    let arid = country == "SA";
    let land = if arid {
        tone("#f6f0e6", "#20252d")
    } else {
        tone("#f5f6f3", "#19252f")
    };
    let urban = if arid {
        tone("#ede8df", "#242d38")
    } else {
        tone("#e9edee", "#202e3b")
    };
    let park = tone("#cbe9d6", "#1d433d");
    let blue = tone("#9fd8ef", "#145168");
    let block = if arid {
        tone("#dfd8ce", "#34414e")
    } else {
        tone("#dae0e5", "#304250")
    };
    let edge = tone("#c5ced6", "#435464");
    let ink = tone("#334756", "#eff5fd");
    let halo = tone("#ffffff", "#182331");
    let accent = tone("#096e65", "#86ead4");
    let local_ink = tone("#46627b", "#c0d4e6");
    let motorway = tone("#ffca73", "#edb571");
    let arterial = tone("#ffe1a1", "#cea470");
    let street = tone("#ffffff", "#526578");
    let casing = tone("#cbd4d7", "#142331");
    style["metadata"]["spector:style_revision"] = json!(REVISION);
    style["metadata"]["spector:palette"] = json!(if arid { "desert" } else { "garden" });
    let has_font = style.get("glyphs").is_some();
    let layers = style["layers"]
        .as_array_mut()
        .expect("style contains layers");
    // The old dot passes painted every store, even when the name collided.
    // Only retain anchor marks for major public facilities at useful zooms.
    layers.retain(|l| l["id"] != "overture-dots");
    for layer in layers.iter_mut() {
        let id = layer["id"].as_str().expect("layer id").to_owned();
        match id.as_str() {
            "background" => layer["paint"]["background-color"] = json!(land),
            "landuse" => {
                layer["paint"] = json!({"fill-color":["match",["get","class"],
                ["park","garden","recreation_ground","grass","grassland","pitch"],park,
                ["wood","forest"],tone("#b3dfc4","#1b4d42"),
                ["scrub","cemetery","farmland"],tone("#dcebd5","#2c403e"),
                ["commercial","retail"],tone("#f7e9e0","#352f3a"),
                ["industrial","railway"],tone("#e8e6f0","#2b3042"),
                "sand",tone("#f1e4cb","#343137"),urban],"fill-opacity":0.93})
            }
            "water" => layer["paint"]["fill-color"] = json!(blue),
            "waterways" => {
                layer["paint"] = json!({"line-color":blue,"line-width":
                ["interpolate",["linear"],["zoom"],10,0.9,14,2.0,17,4.0,20,12.0]})
            }
            "buildings" => {
                layer["paint"] = json!({"fill-color":["match",["get","class"],
                ["hospital","school","university","public"],tone("#d2d9ed","#3e506b"),
                ["hotel","retail","commercial","mall"],tone("#ead6c9","#4e4451"),block],
                "fill-outline-color":edge,"fill-opacity":["interpolate",["linear"],["zoom"],15,0.6,16,0.97]})
            }
            "building-measured-height" => {
                layer["filter"] = json!([
                    "all",
                    ["has", "height_m"],
                    [">", ["get", "height_m"], 0],
                    ["<=", ["get", "height_m"], 1000]
                ]);
                layer["paint"]["fill-extrusion-color"] = json!(tone("#d6dfe8", "#435971"));
                layer["paint"]["fill-extrusion-opacity"] =
                    json!(["interpolate", ["linear"], ["zoom"], 16, 0, 16.8, 0.94]);
            }
            "railways" => {
                layer["paint"] = json!({"line-width":["interpolate",["linear"],["zoom"],11,0.7,16,1.5],
                "line-color":tone("#9ba4b5","#7b8a9b"),"line-dasharray":[4,1.7],"line-opacity":0.82})
            }
            "aviation" => layer["paint"]["line-color"] = json!(tone("#abb9cc", "#71849a")),
            "footpaths" => {
                layer["minzoom"] = json!(16);
                layer["paint"] = json!({"line-color":tone("#82999c","#a0b7c7"),
                    "line-width":["interpolate",["linear"],["zoom"],16,0.7,18,1.55,20,2.3],
                    "line-dasharray":[2,2.6],"line-opacity":0.48});
            }
            id if id.starts_with("road-major") || id.starts_with("road-minor") => {
                let major = id.starts_with("road-major");
                let border = id.ends_with("-casing");
                let paint = &mut layer["paint"];
                paint["line-width"] = widths(major, border);
                paint["line-color"] = if border {
                    json!([
                        "case",
                        ["==", ["get", "bridge"], true],
                        tone("#9ca9b7", "#09121d"),
                        if major {
                            tone("#e7b774", "#3a3126")
                        } else {
                            casing
                        }
                    ])
                } else if major {
                    json!([
                        "match",
                        ["get", "class"],
                        ["motorway", "trunk", "motorway_link", "trunk_link"],
                        motorway,
                        arterial
                    ])
                } else {
                    json!([
                        "match",
                        ["get", "class"],
                        ["secondary", "secondary_link"],
                        tone("#fffaf0", "#7e8990"),
                        street
                    ])
                };
            }
            "place-dots" => {
                layer["filter"] = json!([
                    "in",
                    ["get", "class"],
                    ["literal", ["airport", "hospital", "mapped_taxi_stand"]]
                ]);
                layer["minzoom"] = json!(14);
                layer["paint"]["circle-radius"] = json!(2.4);
                layer["paint"]["circle-color"] = json!(accent);
                layer["paint"]["circle-stroke-color"] = json!(halo);
            }
            "landmark-icons" => {
                layer["minzoom"] = json!(14.5);
                layer["layout"]["icon-size"] =
                    json!(["interpolate", ["linear"], ["zoom"], 14.5, 0.64, 17, 0.85]);
                layer["layout"]["icon-padding"] = json!(6);
                layer["layout"]["symbol-sort-key"] = json!([
                    "match",
                    ["get", "class"],
                    "airport",
                    0,
                    "hospital",
                    1,
                    "transport",
                    2,
                    3
                ]);
            }
            id if id.ends_with("-labels") => {
                let layout = &mut layer["layout"];
                layout["text-padding"] = json!(5);
                let color = match id {
                    "road-labels" => {
                        layout["text-size"] = json!([
                            "interpolate",
                            ["linear"],
                            ["zoom"],
                            12,
                            10.5,
                            15,
                            12.2,
                            18,
                            14.0
                        ]);
                        layout["symbol-spacing"] = json!(360);
                        layout["text-max-angle"] = json!(28);
                        layout["symbol-sort-key"] = json!([
                            "match",
                            ["get", "class"],
                            ["motorway", "trunk", "primary"],
                            0,
                            ["secondary", "tertiary"],
                            1,
                            2
                        ]);
                        layer["filter"] = json!([
                            "!",
                            [
                                "in",
                                ["get", "class"],
                                [
                                    "literal",
                                    [
                                        "footway",
                                        "steps",
                                        "path",
                                        "service",
                                        "track",
                                        "cycleway",
                                        "motorway_link",
                                        "trunk_link",
                                        "primary_link"
                                    ]
                                ]
                            ]
                        ]);
                        ink
                    }
                    "settlement-labels" => {
                        layout["text-size"] = json!([
                            "interpolate",
                            ["linear"],
                            ["zoom"],
                            8,
                            13,
                            12,
                            16,
                            14,
                            18,
                            17,
                            15
                        ]);
                        layout["text-padding"] = json!(12);
                        layer["maxzoom"] = json!(16);
                        ink
                    }
                    "landmark-labels" => {
                        layout["text-variable-anchor"] = json!(["left", "right", "top", "bottom"]);
                        layout["text-radial-offset"] = json!(1.03);
                        layout["text-size"] =
                            json!(["interpolate", ["linear"], ["zoom"], 12, 11, 15, 12, 18, 14]);
                        layout["symbol-sort-key"] = json!([
                            "match",
                            ["get", "class"],
                            "airport",
                            0,
                            "hospital",
                            1,
                            "worship",
                            2,
                            3
                        ]);
                        accent
                    }
                    _ => {
                        layer["minzoom"] = json!(15.7);
                        let layout = &mut layer["layout"];
                        layout["text-max-width"] = json!(9);
                        layout["text-padding"] = json!(9);
                        layout["text-size"] =
                            json!(["interpolate", ["linear"], ["zoom"], 15.7, 11, 18, 13]);
                        local_ink
                    }
                };
                layer["paint"] = json!({"text-color":color,"text-halo-color":halo,
                    "text-halo-width":1.35,"text-halo-blur":0.5});
            }
            _ => {}
        }
    }
    if has_font && addresses {
        layers.push(
            json!({"id":"house-numbers","type":"symbol","source":"spector",
            "source-layer":"addresses","minzoom":16.65,"filter":["has","number"],
            "layout":{"text-field":["get","number"],"text-font":[FONT],
                "text-size":["interpolate",["linear"],["zoom"],16.65,10,18,12.5,20,14],
                "text-padding":3,"text-max-width":8,"text-allow-overlap":false},
            "paint":{"text-color":local_ink,"text-halo-color":halo,"text-halo-width":1.1}}),
        );
    }
    // Collision priority is assigned from the last symbol layer backwards.
    layers.sort_by_key(|layer| match layer["id"].as_str() {
        Some("overture-labels") => 1,
        Some("house-numbers") => 2,
        Some("landmark-labels") => 3,
        Some("landmark-icons") => 4,
        Some("road-labels") => 5,
        Some("settlement-labels") => 6,
        _ => 0,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::{clean_poi_labels, create, order_roads};
    use std::collections::{BTreeMap, BTreeSet};

    #[test]
    fn bounded_collision_aware_regional_labels_and_road_grades() {
        for (region, locale) in [("UZ", "uz-Cyrl"), ("UZ", "ru"), ("SA", "ar"), ("SA", "en")] {
            for dark in [false, true] {
                let legacy = create("tiles", locale, dark, Some("glyphs"), Some("sprite"));
                let mut s = legacy.clone();
                apply(&mut s, region, dark, true);
                order_roads(&mut s, &[-2, -1, 0, 1, 2].into());
                let layers = s["layers"].as_array().unwrap();
                let at = |key: &str| layers.iter().position(|l| l["id"] == key).unwrap();
                let layer = |key: &str| &layers[at(key)];
                assert_eq!(s["metadata"]["spector:style_revision"], REVISION);
                assert_ne!(s["layers"][0], legacy["layers"][0]);
                assert_eq!(
                    layers
                        .iter()
                        .map(|l| l["id"].as_str().unwrap())
                        .collect::<BTreeSet<_>>()
                        .len(),
                    layers.len()
                );
                assert!(at("road-major-z-1") < at("road-minor-casing"));
                assert!(at("road-major") < at("road-minor-casing-z1"));
                assert_eq!(layer("footpaths")["minzoom"], 16);
                assert_eq!(layer("footpaths")["paint"]["line-opacity"][3], 0.48);
                assert!(at("overture-labels") < at("house-numbers"));
                assert!(at("house-numbers") < at("road-labels"));
                assert_eq!(
                    layer("house-numbers")["layout"]["text-field"],
                    json!(["get", "number"])
                );
                assert_eq!(
                    layer("building-measured-height")["paint"]["fill-extrusion-height"],
                    json!(["get", "height_m"])
                );
                assert_eq!(
                    layer("road-labels")["layout"]["text-field"][1][1],
                    format!("name_{locale}")
                );
            }
        }
    }

    #[test]
    fn address_layer_requires_both_glyphs_and_numbers() {
        for glyphs in [None, Some("url")] {
            for numbers in [false, true] {
                let mut v = create("tiles", "en", false, glyphs, None);
                apply(&mut v, "UZ", false, numbers);
                assert_eq!(
                    v["layers"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|l| l["id"] == "house-numbers"),
                    glyphs.is_some() && numbers
                );
            }
        }
    }

    #[test]
    fn contact_copy_is_filtered_per_language() {
        let mut names = [
            Some("Магазин +998 (90) 123-45-67".to_owned()),
            Some("اتصل بنا ٠٥٥١٢٣٤٥٦٧".to_owned()),
            Some("Terminal 2".to_owned()),
        ];
        let mut localized = BTreeMap::from([
            ("ru".into(), "Купить офисное кресло".into()),
            ("uz-Latn".into(), "7-Eleven".into()),
        ]);
        clean_poi_labels(&mut names, &mut localized);
        assert_eq!(names, [None, None, Some("Terminal 2".into())]);
        assert_eq!(localized.len(), 1);
        assert_eq!(localized["uz-Latn"], "7-Eleven");
    }
}
