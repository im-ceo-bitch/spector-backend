//! Original Spector map style, using MapLibre v8 style expressions only.
use serde_json::{json, Value};
pub(crate) mod premium;

pub const FONT: &str = "Spector Sans Regular";
pub const STYLE_REVISION: &str = "spector-cartography-17.1";
pub fn create(
    tilejson: &str,
    lang: &str,
    dark: bool,
    glyphs: Option<&str>,
    sprite: Option<&str>,
) -> Value {
    let (
        bg,
        buildings,
        outline,
        greens,
        residential,
        water,
        minor,
        casing,
        major,
        text,
        halo,
        rail,
        runway,
        accent,
    ) = if dark {
        (
            "#19242c", "#2b3942", "#3b4950", "#273b36", "#202e35", "#21465b", "#52616b", "#152028",
            "#cdb474", "#edf0ec", "#172127", "#8997a0", "#667681", "#76c4ab",
        )
    } else {
        (
            "#f5f2eb", "#e6e0d8", "#d6cfc3", "#dbe7d8", "#ece8df", "#add7e5", "#fffdf9", "#c6c2b9",
            "#edbb6c", "#24343b", "#f9f7f1", "#667884", "#a4adb0", "#287b65",
        )
    };
    let main = json!([
        "in",
        ["get", "class"],
        [
            "literal",
            [
                "motorway",
                "trunk",
                "motorway_link",
                "trunk_link",
                "primary",
                "primary_link"
            ]
        ]
    ]);
    let paths = json!([
        "in",
        ["get", "class"],
        [
            "literal",
            [
                "footway",
                "path",
                "steps",
                "cycleway",
                "track",
                "pedestrian"
            ]
        ]
    ]);
    let mut layers = vec![
        json!({"id":"background","type":"background","paint":{"background-color":bg}}),
        json!({"id":"landuse","type":"fill","source":"spector","source-layer":"landuse","paint":{"fill-color":["match",["get","class"],["park","garden","forest","grass","wood","grassland","recreation_ground","pitch","cemetery"],greens,residential],"fill-opacity":0.85}}),
        json!({"id":"water","type":"fill","source":"spector","source-layer":"water","paint":{"fill-color":water}}),
        json!({"id":"waterways","type":"line","source":"spector","source-layer":"waterways","paint":{"line-color":water,"line-width":1.5}}),
        json!({"id":"buildings","type":"fill","source":"spector","source-layer":"buildings","minzoom":15,"paint":{"fill-color":buildings,"fill-outline-color":outline}}),
        json!({"id":"aviation","type":"line","source":"spector","source-layer":"aviation","layout":{"line-cap":"round"},"paint":{"line-color":runway,"line-width":["interpolate",["linear"],["zoom"],10,1,15,6,18,16]}}),
        json!({"id":"railways","type":"line","source":"spector","source-layer":"railways","paint":{"line-color":rail,"line-width":1.5,"line-dasharray":[2,2]}}),
        json!({"id":"road-minor-casing","type":"line","source":"spector","source-layer":"roads","filter":["all",["!",main.clone()],["!",paths.clone()]],"layout":{"line-cap":"round","line-join":"round"},"paint":{"line-color":casing,"line-width":["interpolate",["linear"],["zoom"],12,1.8,15,5,18,13]}}),
        json!({"id":"road-minor","type":"line","source":"spector","source-layer":"roads","filter":["all",["!",main.clone()],["!",paths.clone()]],"layout":{"line-cap":"round","line-join":"round"},"paint":{"line-color":minor,"line-width":["interpolate",["linear"],["zoom"],12,1.0,15,3.5,18,11]}}),
        json!({"id":"road-major-casing","type":"line","source":"spector","source-layer":"roads","filter":main.clone(),"layout":{"line-cap":"round","line-join":"round"},"paint":{"line-color":casing,"line-width":["interpolate",["linear"],["zoom"],8,1.8,12,4,15,8,18,19]}}),
        json!({"id":"road-major","type":"line","source":"spector","source-layer":"roads","filter":main,"layout":{"line-cap":"round","line-join":"round"},"paint":{"line-color":major,"line-width":["interpolate",["linear"],["zoom"],8,1,12,2.5,15,6,18,16]}}),
        json!({"id":"footpaths","type":"line","source":"spector","source-layer":"roads","filter":paths,"paint":{"line-color":rail,"line-width":1.1,"line-dasharray":[2,2]}}),
        json!({"id":"building-measured-height","type":"fill-extrusion","source":"spector","source-layer":"buildings","minzoom":16,"filter":["has","height_m"],"paint":{"fill-extrusion-color":buildings,"fill-extrusion-height":["get","height_m"],"fill-extrusion-base":0,"fill-extrusion-opacity":0.8}}),
        json!({"id":"place-dots","type":"circle","source":"spector","source-layer":"places","filter":["!=" ,["get","class"],"settlement"],"paint":{"circle-color":accent,"circle-radius":["interpolate",["linear"],["zoom"],10,2.5,16,4],"circle-stroke-color":halo,"circle-stroke-width":1}}),
        json!({"id":"overture-dots","type":"circle","source":"spector","source-layer":"overture_places","minzoom":15,"paint":{"circle-color":rail,"circle-radius":2.5,"circle-stroke-color":halo,"circle-stroke-width":1}}),
    ];
    if glyphs.is_some() {
        let primary = format!("name_{lang}");
        let fallback = if lang == "en" { "name_ar" } else { "name_en" };
        for (id, source, min, placement, size, filter) in [
            (
                "settlement-labels",
                "places",
                8,
                "point",
                16,
                json!(["==", ["get", "class"], "settlement"]),
            ),
            (
                "road-labels",
                "roads",
                12,
                "line",
                12,
                json!(["has", "class"]),
            ),
            (
                "landmark-labels",
                "places",
                10,
                "point",
                12,
                json!(["!=", ["get", "class"], "settlement"]),
            ),
            (
                "overture-labels",
                "overture_places",
                15,
                "point",
                11,
                json!(["has", "class"]),
            ),
        ] {
            layers.push(json!({"id":id,"type":"symbol","source":"spector","source-layer":source,"minzoom":min,"filter":filter,
                "layout":{"symbol-placement":placement,"text-field":["coalesce",["get",primary],["get","name"],["get",fallback],""],"text-font":[FONT],"text-size":size,"text-max-width":10,"text-padding":3,"text-optional":true},
                "paint":{"text-color":text,"text-halo-color":halo,"text-halo-width":1.5}}));
        }
    }
    if sprite.is_some() {
        layers.push(json!({"id":"landmark-icons","type":"symbol","source":"spector","source-layer":"places","minzoom":13,
        "filter":["in",["get","class"],["literal",["airport","worship","hospital","shopping","transport","mapped_taxi_stand"]]],
        "layout":{"icon-image":["get","class"],"icon-size":0.8,"icon-padding":3,"icon-optional":true}}));
    }
    let mut result = json!({"version":8,"name":format!("Spector Maps {} {}",lang,if dark {"Night"} else {"Day"}),"metadata":{"spector:style_revision":STYLE_REVISION},"sources":{"spector":{"type":"vector","url":tilejson}},"layers":layers});
    if let Some(g) = glyphs {
        result["glyphs"] = json!(g);
    }
    if let Some(s) = sprite {
        result["sprite"] = json!(s);
    }
    result
}

/// Keep the five existing road passes together within each elevation band.
/// A single line-sort-key within each old pass would let a ground highway
/// paint over a minor bridge in a different pass. Old packs have no bands.
pub(crate) fn order_roads(style: &mut Value, levels: &std::collections::BTreeSet<i8>) {
    if levels.is_empty() {
        return;
    }
    let layers = style["layers"].as_array_mut().expect("generated layers");
    let first = layers
        .iter()
        .position(road_line)
        .expect("generated road lines");
    let count = layers[first..].iter().take_while(|v| road_line(v)).count();
    let original: Vec<_> = layers.drain(first..first + count).collect();
    // Same precedence as RoadStructure::draw_level. An explicit zero is
    // different from an absent layer. Conflicting flags cancel out.
    let level = json!([
        "coalesce",
        ["get", "layer"],
        [
            "-",
            ["case", ["==", ["get", "bridge"], true], 1, 0],
            ["case", ["==", ["get", "tunnel"], true], 1, 0]
        ]
    ]);
    let mut stack = Vec::with_capacity(levels.len() * count);
    for z in levels {
        for line in &original {
            let mut pass = line.clone();
            if *z != 0 {
                pass["id"] = json!(format!(
                    "{}-z{z}",
                    line["id"].as_str().expect("road line id")
                ));
            }
            pass["filter"] = json!(["all", ["==", level, z], line["filter"]]);
            let alpha = pass["paint"]["line-opacity"].as_f64().unwrap_or(1.0);
            pass["paint"]["line-opacity"] =
                json!(["case", ["==", ["get", "tunnel"], true], 0.55 * alpha, alpha]);
            stack.push(pass);
        }
    }
    layers.splice(first..first, stack);
}
fn road_line(v: &Value) -> bool {
    v["type"] == "line" && v["source-layer"] == "roads"
}

/// Keep contact information and advertising copy off the basemap. This filter
/// is scoped to display strings. Source records and search are left untouched.
pub(crate) fn clean_poi_labels(
    names: &mut [Option<String>; 3],
    locales: &mut std::collections::BTreeMap<String, String>,
) {
    fn visible(label: &str) -> bool {
        let text = label.trim().to_lowercase();
        if text.is_empty() || text.chars().count() > 58 || text.split_whitespace().count() > 8 {
            return false;
        }
        let mut digits = 0;
        for c in text.chars() {
            if c.is_numeric() {
                digits += 1;
                if digits >= 7 {
                    return false;
                }
            } else if !c.is_whitespace() && !"+./-()".contains(c) {
                digits = 0;
            }
        }
        ![
            "http://",
            "https://",
            "www.",
            "t.me/",
            "@",
            "купить ",
            "заказать ",
            "бесплатная доставка",
            "тел.",
            "тел:",
            "call now",
            "order now",
            "free delivery",
            "اتصل بنا",
            "للتواصل",
            "واتساب",
        ]
        .iter()
        .any(|term| text.contains(term))
    }
    for name in names {
        if name.as_ref().is_some_and(|s| !visible(s)) {
            *name = None;
        }
    }
    locales.retain(|_, value| visible(value));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tunnel_surface_bridge_stacks_do_not_cross_and_labels_are_unique() {
        for dark in [true, false] {
            for lang in ["ar", "en", "uz-Latn", "ru"] {
                let mut v = create("tiles", lang, dark, Some("glyphs"), Some("sprite"));
                let old = v.clone();
                order_roads(&mut v, &Default::default());
                assert_eq!(v, old);
                order_roads(&mut v, &[-1, 0, 1, 2].into());
                let layers = v["layers"].as_array().unwrap();
                let ids: Vec<_> = layers.iter().map(|l| l["id"].as_str().unwrap()).collect();
                let at = |id| ids.iter().position(|v| *v == id).unwrap();
                assert!(at("road-major-z-1") < at("road-minor-casing"));
                assert!(at("road-major") < at("road-minor-casing-z1"));
                assert!(at("road-major-z1") < at("road-minor-casing-z2"));
                assert!(at("road-major-z2") < at("road-labels"));
                assert_eq!(
                    ids.iter().collect::<std::collections::BTreeSet<_>>().len(),
                    ids.len()
                );
                for l in layers.iter().filter(|v| road_line(v)) {
                    assert_eq!(l["filter"][1][1][1], json!(["get", "layer"]));
                    assert_eq!(l["paint"]["line-opacity"][1][1], json!(["get", "tunnel"]));
                }
            }
        }
    }
}
