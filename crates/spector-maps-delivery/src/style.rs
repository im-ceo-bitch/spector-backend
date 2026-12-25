//! Original Spector map style, using MapLibre v8 style expressions only.
use serde_json::{json, Value};

pub const FONT: &str = "Spector Sans Regular";
pub const STYLE_REVISION: &str = "spector-cartography-04-v1";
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
        let (primary, fallback) = if lang == "ar" {
            ("name_ar", "name_en")
        } else {
            ("name_en", "name_ar")
        };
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
