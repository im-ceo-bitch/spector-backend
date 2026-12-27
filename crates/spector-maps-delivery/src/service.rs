//! Read-only map CDN origin. No ride/driver/location endpoints or upstream requests.
use crate::pack::Pack;
use anyhow::{ensure, Result};
use axum::{
    body::Body,
    extract::{Path, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use pmtiles::TileCoord;
use serde_json::json;
use std::sync::Arc;
use tokio::sync::Semaphore;
use tower_http::cors::{Any, CorsLayer};
use url::{Host, Url};

const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const SHORT: &str = "public, max-age=300";
#[derive(Clone)]
struct App {
    pack: Arc<Pack>,
    base: String,
    glyphs: Option<String>,
    assets: Option<crate::assets::Assets>,
    permits: Arc<Semaphore>,
}
fn validate_url(raw: &str) -> Result<Url> {
    let u = Url::parse(raw)?;
    let loopback = match u.host() {
        Some(Host::Ipv4(v)) => v.is_loopback(),
        Some(Host::Ipv6(v)) => v.is_loopback(),
        Some(Host::Domain(v)) => v == "localhost",
        None => false,
    };
    ensure!(
        u.scheme() == "https" || (u.scheme() == "http" && loopback),
        "HTTPS required except loopback HTTP"
    );
    ensure!(
        u.host().is_some()
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none(),
        "invalid public origin URL"
    );
    Ok(u)
}
pub fn router(
    pack: Pack,
    base: &str,
    glyphs: Option<String>,
    concurrency: usize,
) -> Result<Router> {
    Ok(content_router(pack, base, glyphs, concurrency)?
        .route("/health/live", get(|| async { StatusCode::NO_CONTENT }))
        .fallback(|| async { error(StatusCode::NOT_FOUND, "not_found") }))
}
pub fn content_router(
    pack: Pack,
    base: &str,
    glyphs: Option<String>,
    concurrency: usize,
) -> Result<Router> {
    content_router_with_assets(pack, base, glyphs, concurrency, None)
}
pub fn content_router_with_assets(
    pack: Pack,
    base: &str,
    glyphs: Option<String>,
    concurrency: usize,
    assets: Option<crate::assets::Assets>,
) -> Result<Router> {
    ensure!(
        !(glyphs.is_some() && assets.is_some()),
        "choose local or external glyphs, not both"
    );
    if let Some(a) = assets.as_ref() {
        a.validate_locales(
            pack.manifest
                .region_policy
                .as_ref()
                .map(|p| p.locales.as_slice()),
        )?;
    }
    let url = validate_url(base)?;
    ensure!(url.path() == "/", "base URL must be an origin, not a path");
    if let Some(t) = &glyphs {
        ensure!(
            t.matches("{fontstack}").count() == 1 && t.matches("{range}").count() == 1,
            "glyph URL needs fontstack/range placeholders"
        );
        validate_url(
            &t.replace("{fontstack}", "fonts")
                .replace("{range}", "0-255"),
        )?;
    }
    ensure!(
        (1..=128).contains(&concurrency),
        "invalid concurrent tile read limit"
    );
    let state = App {
        pack: Arc::new(pack),
        base: url.as_str().trim_end_matches('/').into(),
        glyphs,
        assets,
        permits: Arc::new(Semaphore::new(concurrency)),
    };
    Ok(Router::new()
        .route("/maps/current.json", get(current))
        .route("/maps/assets/{hash}/{font}/{file}", get(glyph))
        .route("/maps/assets/{hash}/{file}", get(sprite))
        .route("/maps/{version}/tilejson.json", get(tilejson))
        .route("/maps/{version}/{style}", get(style))
        .route("/maps/{version}/tiles/{z}/{x}/{file}", get(tile))
        .layer(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods([Method::GET, Method::HEAD])
                .allow_headers([header::IF_NONE_MATCH])
                .expose_headers([header::ETAG, header::RETRY_AFTER]),
        )
        .with_state(state))
}
fn cached(mut r: Response, cache: &'static str) -> Response {
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    r
}
fn error(code: StatusCode, message: &'static str) -> Response {
    cached(
        (code, Json(json!({"error":message}))).into_response(),
        "no-store",
    )
}
fn prefix(s: &App) -> String {
    format!("{}/maps/{}", s.base, s.pack.sha256)
}
async fn current(State(s): State<App>) -> Response {
    if let Some(policy) = &s.pack.manifest.region_policy {
        let base = prefix(&s);
        let mut styles = json!({});
        for lang in &policy.locales {
            styles[lang] = json!({
                "day": format!("{base}/style-{lang}.json"),
                "night": format!("{base}/style-{lang}-dark.json")
            });
        }
        return cached(
            Json(json!({
                "version": s.pack.sha256,
                "manifest": s.pack.manifest,
                "tilejson": format!("{base}/tilejson.json"),
                "styles": styles,
                "style_revision": crate::style::STYLE_REVISION,
                "assets_sha256": s.assets.as_ref().map(|a| &a.sha256),
                "labels_available": s.glyphs.is_some() || s.assets.is_some()
            }))
            .into_response(),
            "no-cache",
        );
    }
    cached(Json(json!({"version":s.pack.sha256,"manifest":s.pack.manifest,"tilejson":format!("{}/tilejson.json",prefix(&s)),"style_ar":format!("{}/style-ar.json",prefix(&s)),"style_en":format!("{}/style-en.json",prefix(&s)),"style_ar_dark":format!("{}/style-ar-dark.json",prefix(&s)),"style_en_dark":format!("{}/style-en-dark.json",prefix(&s)),"style_revision":crate::style::STYLE_REVISION,"assets_sha256":s.assets.as_ref().map(|a| &a.sha256),"labels_available":s.glyphs.is_some() || s.assets.is_some()})).into_response(),"no-cache")
}
async fn tilejson(State(s): State<App>, Path(version): Path<String>) -> Response {
    if version != s.pack.sha256 {
        return error(StatusCode::NOT_FOUND, "unknown_map_version");
    }
    let m = &s.pack.manifest;
    cached(Json(json!({"tilejson":"3.0.0","name":format!("Spector Maps — {}",m.source.region),"scheme":"xyz","tiles":[format!("{}/tiles/{{z}}/{{x}}/{{y}}.pbf",prefix(&s))],"bounds":m.bounds,"minzoom":m.min_zoom,"maxzoom":m.max_zoom,"attribution":m.attribution(),"vector_layers":m.vector_layers()})).into_response(),SHORT)
}
async fn style(State(s): State<App>, Path((version, style)): Path<(String, String)>) -> Response {
    if version != s.pack.sha256 {
        return error(StatusCode::NOT_FOUND, "unknown_map_version");
    }
    let Some(selector) = style
        .strip_prefix("style-")
        .and_then(|s| s.strip_suffix(".json"))
    else {
        return error(StatusCode::NOT_FOUND, "unknown_style");
    };
    let (lang, dark) = selector
        .strip_suffix("-dark")
        .map_or((selector, false), |tag| (tag, true));
    let allowed = s.pack.manifest.region_policy.as_ref().map_or_else(
        || matches!(lang, "ar" | "en"),
        |p| p.locales.iter().any(|l| l == lang),
    );
    if !allowed {
        return error(StatusCode::NOT_FOUND, "unknown_style");
    }
    let assets = s
        .assets
        .as_ref()
        .map(|a| format!("{}/maps/assets/{}", s.base, a.sha256));
    let glyphs = assets
        .as_ref()
        .map(|a| format!("{a}/{{fontstack}}/{{range}}.pbf"))
        .or(s.glyphs.clone());
    let sprite = assets.as_ref().map(|a| format!("{a}/sprite"));
    let mut result = crate::style::create(
        &format!("{}/tilejson.json", prefix(&s)),
        lang,
        dark,
        glyphs.as_deref(),
        sprite.as_deref(),
    );
    // Preserve the pre-MAPS04 external glyph stack contract.
    if s.assets.is_none() && s.glyphs.is_some() {
        if let Some(layers) = result["layers"].as_array_mut() {
            for layer in layers {
                if layer["layout"]["text-font"].is_array() {
                    layer["layout"]["text-font"] = json!(["Noto Sans Regular"]);
                }
            }
        }
    }
    cached(Json(result).into_response(), SHORT)
}
fn asset(s: &App, hash: &str, name: &str, kind: &'static str, headers: &HeaderMap) -> Response {
    let Some(a) = s.assets.as_ref().filter(|a| a.sha256 == hash) else {
        return error(StatusCode::NOT_FOUND, "unknown_assets");
    };
    let Some(data) = a.get(name) else {
        return error(StatusCode::NOT_FOUND, "unknown_asset");
    };
    let etag = format!("\"{hash}-{name}\"");
    let mut r = if matches_etag(headers, &etag) {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        let mut r = Response::new(Body::from(data.to_vec()));
        r.headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
        r
    };
    r.headers_mut().insert(
        header::ETAG,
        HeaderValue::from_str(&etag).expect("validated asset name"),
    );
    cached(r, IMMUTABLE)
}
async fn glyph(
    State(s): State<App>,
    Path((hash, font, file)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Response {
    if font != crate::style::FONT {
        return error(StatusCode::NOT_FOUND, "unknown_font");
    }
    asset(
        &s,
        &hash,
        &format!("glyphs/{file}"),
        "application/x-protobuf",
        &headers,
    )
}
async fn sprite(
    State(s): State<App>,
    Path((hash, file)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if !matches!(
        file.as_str(),
        "sprite.json" | "sprite.png" | "sprite@2x.json" | "sprite@2x.png"
    ) {
        return error(StatusCode::NOT_FOUND, "unknown_asset");
    }
    let kind = if file.ends_with(".png") {
        "image/png"
    } else {
        "application/json"
    };
    asset(&s, &hash, &file, kind, &headers)
}
// Parse HTTP weights. Explicit encoding takes precedence over wildcard.
// Absent header means identity; malformed weights are treated as unacceptable.
fn coding(headers: &HeaderMap) -> Option<bool> {
    let mut gzip = None;
    let mut identity = None;
    let mut wildcard = None;
    for value in headers.get_all(header::ACCEPT_ENCODING) {
        let Ok(value) = value.to_str() else {
            return None;
        };
        for item in value.split(',') {
            let mut parts = item.trim().split(';');
            let name = parts.next()?.trim();
            let mut q = 1.;
            for p in parts {
                let Some((k, v)) = p.trim().split_once('=') else {
                    q = 0.;
                    break;
                };
                if k.trim().eq_ignore_ascii_case("q") {
                    q = v
                        .trim()
                        .parse::<f32>()
                        .ok()
                        .filter(|q| (0. ..=1.).contains(q))
                        .unwrap_or(0.);
                } else {
                    q = 0.;
                }
            }
            if name.eq_ignore_ascii_case("gzip") {
                gzip = Some(q);
            }
            if name.eq_ignore_ascii_case("identity") {
                identity = Some(q);
            }
            if name == "*" {
                wildcard = Some(q);
            }
        }
    }
    let gz = gzip.or(wildcard).unwrap_or(0.);
    let id = identity.unwrap_or_else(|| if wildcard == Some(0.) { 0. } else { 1. });
    if gz > 0. && gz >= id {
        Some(true)
    } else if id > 0. {
        Some(false)
    } else if gz > 0. {
        Some(true)
    } else {
        None
    }
}
fn matches_etag(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .any(|v| v == "*" || v.strip_prefix("W/").unwrap_or(v) == etag)
}
async fn tile(
    State(s): State<App>,
    Path((version, z, x, file)): Path<(String, String, String, String)>,
    headers: HeaderMap,
) -> Response {
    if version != s.pack.sha256 {
        return error(StatusCode::NOT_FOUND, "unknown_map_version");
    }
    let Some(y) = file.strip_suffix(".pbf") else {
        return error(StatusCode::BAD_REQUEST, "invalid_tile_coordinate");
    };
    fn number<T: std::str::FromStr>(s: &str) -> Option<T> {
        (!s.is_empty() && s.len() <= 10 && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    }
    let Some(coord) = number::<u8>(&z)
        .zip(number::<u32>(&x))
        .zip(number::<u32>(y))
        .and_then(|((z, x), y)| (z <= 18).then(|| TileCoord::new(z, x, y).ok()).flatten())
    else {
        return error(StatusCode::BAD_REQUEST, "invalid_tile_coordinate");
    };
    if coord.z() < s.pack.manifest.min_zoom || coord.z() > s.pack.manifest.max_zoom {
        return error(StatusCode::NOT_FOUND, "zoom_not_published");
    }
    let Some(gzip) = coding(&headers) else {
        return error(StatusCode::NOT_ACCEPTABLE, "encoding_not_acceptable");
    };
    let Ok(permit) = s.permits.clone().try_acquire_owned() else {
        let mut r = error(StatusCode::SERVICE_UNAVAILABLE, "tile_origin_busy");
        r.headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
        return r;
    };
    let pack = s.pack.clone();
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        pack.tile(coord, gzip)
    })
    .await;
    let data = match result {
        Ok(Ok(data)) => data,
        _ => {
            tracing::error!("tile read failed");
            return error(StatusCode::INTERNAL_SERVER_ERROR, "tile_read_failed");
        }
    };
    let Some(data) = data else {
        return cached(StatusCode::NO_CONTENT.into_response(), IMMUTABLE);
    };
    let etag = format!(
        "\"{}-{}-{}-{}-{}\"",
        s.pack.sha256,
        coord.z(),
        coord.x(),
        coord.y(),
        if gzip { "gzip" } else { "identity" }
    );
    let mut r = if matches_etag(&headers, &etag) {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        let mut r = Response::new(Body::from(data));
        r.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/vnd.mapbox-vector-tile"),
        );
        if gzip {
            r.headers_mut()
                .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        }
        r
    };
    r.headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    r.headers_mut().insert(
        header::ETAG,
        HeaderValue::from_str(&etag).expect("ASCII ETag"),
    );
    cached(r, IMMUTABLE)
}
