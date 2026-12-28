//! Region-bound label normalization and ranking over Tantivy and R*-tree indexes.
use crate::{
    model::*,
    normalize::{cross_script_key, normalize, phrase_key},
    overlay::VerifiedOverlay,
    storage,
};
use anyhow::{ensure, Context, Result};
use rstar::{RTree, RTreeObject, AABB};
use spector_map_data::address::AddressRules;
use spector_road_graph::{model::Coordinate, RoadGraph, Snap};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, OnceLock},
};
use tantivy::{
    collector::{FilterCollector, TopDocs},
    doc,
    query::{BooleanQuery, BoostQuery, FuzzyTermQuery, Occur, Query, TermQuery, TermSetQuery},
    schema::{
        Field, IndexRecordOption, Schema, TantivyDocument, Value, FAST, INDEXED, STORED, STRING,
        TEXT,
    },
    Index, IndexReader, Term,
};

mod uzbek;

const SHORTLIST: usize = 256;
const MAX_SPATIAL: usize = 50_000;
#[derive(Clone)]
struct Entry {
    id: usize,
    point: [f64; 2],
}
impl RTreeObject for Entry {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        AABB::from_point(self.point)
    }
}

pub(crate) enum GraphRef<'g> {
    Borrowed(&'g RoadGraph),
    Shared(std::sync::Arc<RoadGraph>),
}
impl std::ops::Deref for GraphRef<'_> {
    type Target = RoadGraph;
    fn deref(&self) -> &RoadGraph {
        match self {
            Self::Borrowed(g) => g,
            Self::Shared(g) => g,
        }
    }
}
impl Engine<'static> {
    pub fn from_shared_with_overlay(
        artifact: Artifact,
        graph: std::sync::Arc<RoadGraph>,
        overlay: VerifiedOverlay,
    ) -> Result<Self> {
        Self::from_graph(artifact, GraphRef::Shared(graph), Some(overlay))
    }
    pub fn from_shared(artifact: Artifact, graph: std::sync::Arc<RoadGraph>) -> Result<Self> {
        Self::from_graph(artifact, GraphRef::Shared(graph), None)
    }
}
struct ServiceBounds {
    bounds: [f64; 4],
    visible: Arc<[bool]>,
}
pub struct Engine<'g> {
    service: Option<ServiceBounds>,
    pub(crate) graph: GraphRef<'g>,
    pub(crate) artifact: Artifact,
    spatial: RTree<Entry>,
    reader: IndexReader,
    fields: Fields,
    overlay: Option<VerifiedOverlay>,
    pub(crate) access: Option<crate::access::AccessIndex>,
    id: Field,
    category: Field,
    categories: BTreeMap<Category, String>,
    arabic_search: bool,
    uzbek: Option<uzbek::Keys>,
    pub(crate) excluded: HashSet<i64>,
    pub(crate) matrix:
        OnceLock<Result<spector_route_matrix::MatrixEngine<'g>, spector_route_matrix::MatrixError>>,
    pub(crate) gazetteer_sha256: String,
}
impl<'g> Engine<'g> {
    pub fn new(artifact: Artifact, graph: &'g RoadGraph) -> Result<Self> {
        Self::from_graph(artifact, GraphRef::Borrowed(graph), None)
    }
    pub fn new_with_overlay(
        artifact: Artifact,
        graph: &'g RoadGraph,
        overlay: VerifiedOverlay,
    ) -> Result<Self> {
        Self::from_graph(artifact, GraphRef::Borrowed(graph), Some(overlay))
    }
    fn from_graph(
        artifact: Artifact,
        graph: GraphRef<'g>,
        overlay: Option<VerifiedOverlay>,
    ) -> Result<Self> {
        ensure!(
            graph.region().policy() == artifact.region_policy.as_ref(),
            "graph / gazetteer policy mismatch"
        );
        if let Some(o) = &overlay {
            o.data.validate(&artifact)?;
        }
        storage::validate(&artifact)?;
        ensure!(
            artifact.source == graph.artifact().source
                && artifact.graph_sha256 == graph.fingerprint(),
            "gazetteer/graph provenance mismatch"
        );
        let graph_ways: HashSet<_> = graph.artifact().edges.iter().map(|e| e.osm_way).collect();
        ensure!(
            artifact
                .excluded_pickup_ways
                .iter()
                .all(|id| graph_ways.contains(id)),
            "unknown excluded graph way"
        );
        let excluded = artifact.excluded_pickup_ways.iter().copied().collect();
        let mut schema = Schema::builder();
        let fields = Fields {
            name: schema.add_text_field("name", TEXT),
            alias: schema.add_text_field("alias", TEXT),
            address: schema.add_text_field("address", TEXT),
            category: schema.add_text_field("category_text", TEXT),
            number: schema.add_text_field("number", STRING),
            mapped_number: schema.add_text_field("mapped_number", STRING),
            name_exact: schema.add_text_field("name_exact", STRING),
            alias_exact: schema.add_text_field("alias_exact", STRING),
            ar_key: schema.add_text_field("ar_key", STRING),
            en_key: schema.add_text_field("en_key", STRING),
            ar_phrase: schema.add_text_field("ar_phrase", STRING),
            en_phrase: schema.add_text_field("en_phrase", STRING),
            structured: std::array::from_fn(|i| {
                schema.add_text_field(&format!("address_exact_{i}"), STRING)
            }),
        };
        let id = schema.add_u64_field("place_id", INDEXED | STORED | FAST);
        let category = schema.add_u64_field("category", INDEXED);
        let has_language = |lang: &str| {
            graph.region().policy().map_or_else(
                || matches!(lang, "ar" | "en"),
                |p| {
                    p.locales
                        .iter()
                        .any(|locale| locale.split('-').next() == Some(lang))
                },
            )
        };
        let arabic_search = has_language("ar");
        let uzbek = has_language("uz").then(|| uzbek::Keys::new(&mut schema));
        let index = Index::create_in_ram(schema.build());
        let mut writer = index.writer_with_num_threads(1, 32_000_000)?;
        let extra = overlay
            .as_ref()
            .into_iter()
            .flat_map(|o| o.data.entries.iter().map(|e| &e.place));
        let mut entries = Vec::with_capacity(
            artifact.places.len() + overlay.as_ref().map_or(0, |o| o.data.entries.len()),
        );
        let mut categories = BTreeMap::new();
        for (i, p) in artifact.places.iter().chain(extra).enumerate() {
            let mut d = doc!(id=>i as u64,category=>p.category as u64);
            if let Some(keys) = uzbek {
                keys.index(p, &mut d);
            }
            let names = name_values(p);
            let aliases = unique(p.aliases.iter().map(String::as_str));
            let addresses = unique(p.address.values());
            for (values, field, exact) in [
                (&names, fields.name, Some(fields.name_exact)),
                (&aliases, fields.alias, Some(fields.alias_exact)),
                (&addresses, fields.address, None),
            ] {
                for value in values {
                    d.add_text(field, value);
                    if let Some(f) = exact {
                        d.add_text(f, value);
                    }
                }
            }
            for (f, v) in fields.structured.iter().zip([
                &p.address.building_number,
                &p.address.street,
                &p.address.district,
                &p.address.city,
                &p.address.postcode,
                &p.address.unit,
            ]) {
                if let Some(value) = v {
                    let value = normalize(value);
                    if !value.is_empty() {
                        d.add_text(*f, &value);
                    }
                }
            }
            let terms = categories.entry(p.category).or_insert_with(|| {
                if graph.region().is_legacy() {
                    return category_text(p.category).to_owned();
                }
                let mut tokens: Vec<&str> = category_text(p.category)
                    .split_whitespace()
                    .filter(|s| {
                        if s.is_ascii() {
                            has_language("en")
                        } else {
                            arabic_search
                        }
                    })
                    .collect();
                for (lang, russian) in [("ru", true), ("uz", false)] {
                    if has_language(lang) {
                        tokens.extend(category_synonyms(p.category, russian).split_whitespace());
                    }
                }
                normalize(&tokens.join(" "))
            });
            d.add_text(fields.category, terms.as_str());
            let mapped = unique(
                [
                    &p.address.building_number,
                    &p.address.postcode,
                    &p.address.unit,
                ]
                .into_iter()
                .filter_map(Option::as_deref),
            );
            for n in names
                .iter()
                .chain(&aliases)
                .chain(&mapped)
                .flat_map(|s| s.split_whitespace())
                .filter(|w| w.bytes().all(|b| b.is_ascii_digit()))
                .collect::<HashSet<_>>()
            {
                d.add_text(fields.number, n);
            }
            for n in mapped
                .iter()
                .flat_map(|s| s.split_whitespace())
                .filter(|w| w.bytes().all(|b| b.is_ascii_digit()))
                .collect::<HashSet<_>>()
            {
                d.add_text(fields.mapped_number, n);
            }
            if arabic_search {
                for (ar, k) in names
                    .iter()
                    .chain(&aliases)
                    .filter_map(|s| phrase_key(s))
                    .collect::<HashSet<_>>()
                {
                    d.add_text(
                        if ar {
                            fields.ar_phrase
                        } else {
                            fields.en_phrase
                        },
                        &k,
                    );
                }
                let cross: HashSet<_> = names
                    .iter()
                    .chain(&aliases)
                    .chain(&addresses)
                    .flat_map(|v| v.split_whitespace())
                    .filter_map(cross_script_key)
                    .collect();
                for (ar, key) in cross {
                    d.add_text(if ar { fields.ar_key } else { fields.en_key }, &key);
                }
            }
            writer.add_document(d)?;
            entries.push(Entry {
                id: i,
                point: [p.coordinate.lon, p.coordinate.lat],
            });
        }
        writer.commit()?;
        writer.wait_merging_threads()?;
        let reader = index.reader()?;
        let gazetteer_sha256 = storage::fingerprint(&artifact)?;
        Ok(Self {
            service: None,
            graph,
            artifact,
            spatial: RTree::bulk_load(entries),
            reader,
            fields,
            overlay,
            access: None,
            id,
            category,
            categories,
            arabic_search,
            uzbek,
            excluded,
            matrix: OnceLock::new(),
            gazetteer_sha256,
        })
    }
    /// Limit service endpoints without rewriting the checksummed source layers.
    /// The fast-field filter runs before TopDocs so halo points cannot displace local hits.
    pub fn with_service_bounds(mut self, bounds: [f64; 4]) -> Result<Self> {
        let [w, s, e, n] = bounds;
        ensure!(
            w < e
                && s < n
                && self.graph.region().graph_contains(Coordinate::new(w, s)?)
                && self.graph.region().graph_contains(Coordinate::new(e, n)?),
            "invalid service bounds"
        );
        let visible = (0..self.spatial.size())
            .map(|i| spector_road_graph::region::in_bounds(self.place(i).coordinate, bounds))
            .collect::<Vec<_>>();
        self.service = Some(ServiceBounds {
            bounds,
            visible: visible.into(),
        });
        Ok(self)
    }
    pub(crate) fn in_service(&self, c: Coordinate) -> bool {
        self.service
            .as_ref()
            .is_none_or(|s| spector_road_graph::region::in_bounds(c, s.bounds))
    }
    // The access layer spans the full release. A visible entrance can
    // belong to a building hidden by the current service bounds.
    pub(crate) fn visible_site(&self, id: &str) -> bool {
        self.service.as_ref().is_none_or(|s| {
            self.artifact
                .places
                .binary_search_by(|p| p.id.as_str().cmp(id))
                .is_ok_and(|i| s.visible[i])
        })
    }
    pub(crate) fn check_point(&self, c: Coordinate) -> Result<()> {
        c.validate()?;
        ensure!(
            self.graph.contains(c) && self.in_service(c),
            "point outside graph service coverage"
        );
        Ok(())
    }
    /// Attach an independently verified immutable access artifact; old graph/search hashes unchanged.
    /// Share the immutable regional road metrics across route, ETA and pickup.
    pub fn with_matrix(self, matrix: spector_route_matrix::MatrixEngine<'g>) -> Result<Self> {
        ensure!(
            matrix.router().uses_graph(&self.graph),
            "different graph instance"
        );
        self.matrix
            .set(Ok(matrix))
            .map_err(|_| anyhow::anyhow!("matrix already initialized"))?;
        Ok(self)
    }
    pub fn with_access(mut self, index: crate::access::AccessIndex) -> Result<Self> {
        // AccessIndex can only be constructed by checksum-verified load.
        ensure!(
            index.data().source == self.artifact.source
                && index.data().graph_sha256 == self.artifact.graph_sha256
                && index.data().gazetteer_sha256 == self.gazetteer_sha256,
            "access layer belongs to different map release"
        );
        self.access = Some(index);
        Ok(self)
    }
    pub fn access_sha256(&self) -> Option<&str> {
        self.access.as_ref().map(|a| a.sha256())
    }
    pub fn artifact(&self) -> &Artifact {
        &self.artifact
    }
    /// Internal IDs are scoped to this verified release. A hidden halo entry
    /// must not be reachable by manually supplying its source identifier.
    pub(crate) fn index_of(&self, id: &str) -> Option<usize> {
        let base = &self.artifact.places;
        let i = base
            .binary_search_by(|p| p.id.as_str().cmp(id))
            .ok()
            .or_else(|| {
                self.overlay
                    .as_ref()?
                    .data
                    .entries
                    .binary_search_by(|e| e.place.id.as_str().cmp(id))
                    .ok()
                    .map(|offset| base.len() + offset)
            })?;
        self.service
            .as_ref()
            .is_none_or(|s| s.visible[i])
            .then_some(i)
    }
    pub(crate) fn place(&self, i: usize) -> &Place {
        if i < self.artifact.places.len() {
            &self.artifact.places[i]
        } else {
            &self.overlay.as_ref().expect("indexed overlay").data.entries
                [i - self.artifact.places.len()]
            .place
        }
    }
    pub(crate) fn source(&self, i: usize) -> PlaceSource {
        if i < self.artifact.places.len() {
            let s = &self.artifact.source;
            PlaceSource {
                dataset: s.dataset.clone(),
                license: s.license.clone(),
                attribution: s.attribution.clone(),
                provider_attribution: None,
            }
        } else {
            let o = &self.overlay.as_ref().expect("indexed overlay").data;
            PlaceSource {
                dataset: o.fusion.dataset.clone(),
                license: o.fusion.license.clone(),
                attribution: o.fusion.attribution.clone(),
                provider_attribution: Some(
                    o.entries[i - self.artifact.places.len()]
                        .provider_attribution
                        .clone(),
                ),
            }
        }
    }
    pub fn overlay_sha256(&self) -> Option<&str> {
        self.overlay.as_ref().map(|o| o.sha256())
    }
    pub(crate) fn nearby(&self, query: Coordinate, radius: f64) -> Result<Vec<(usize, f64)>> {
        self.nearby_impl(query, radius, false)
    }
    pub(crate) fn nearby_impl(
        &self,
        query: Coordinate,
        radius: f64,
        include_overlay: bool,
    ) -> Result<Vec<(usize, f64)>> {
        self.check_point(query)?;
        ensure!(
            radius.is_finite() && radius > 0. && radius <= 50_000.,
            "radius must be in (0, 50000] metres"
        );
        let lat_delta = radius / 100_000.;
        let lon_delta = lat_delta / (query.lat.abs() + lat_delta).to_radians().cos();
        let bbox = AABB::from_corners(
            [query.lon - lon_delta, query.lat - lat_delta],
            [query.lon + lon_delta, query.lat + lat_delta],
        );
        let mut hits = Vec::new();
        for (count, entry) in self
            .spatial
            .locate_in_envelope_intersecting(&bbox)
            .filter(|e| include_overlay || e.id < self.artifact.places.len())
            .filter(|e| self.service.as_ref().is_none_or(|s| s.visible[e.id]))
            .enumerate()
        {
            ensure!(
                count < MAX_SPATIAL,
                "spatial candidate budget exceeded; narrow radius"
            );
            let p = self.place(entry.id);
            let d = query.distance_m(p.coordinate);
            if d <= radius {
                hits.push((entry.id, d));
            }
        }
        hits.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        Ok(hits)
    }
    pub(crate) fn check_language(&self, language: &mut Language) -> Result<()> {
        if matches!(language, Language::Auto) {
            *language = self
                .graph
                .region()
                .policy()
                .map_or(Language::En, |p| Language::Regional(p.locales[0].clone()));
        }
        let allowed = self.graph.region().policy().map_or_else(
            || matches!(language, Language::Ar | Language::En | Language::Native),
            |p| {
                matches!(language, Language::Native)
                    || p.locales.iter().any(|l| {
                        l == language.locale()
                            || (l == "uz" && matches!(language, Language::UzLatn))
                    })
            },
        );
        ensure!(allowed, "language outside regional profile");
        Ok(())
    }
    pub fn search(&self, mut request: SearchRequest) -> Result<SearchResponse> {
        self.check_language(&mut request.language)?;
        ensure!(
            (1..=50).contains(&request.limit),
            "search limit must be 1..50"
        );
        let nearby_only = request.structured_address.is_none()
            && request.query.is_empty()
            && request.category.is_some()
            && request.near.is_some()
            && request.radius_m.is_some();
        ensure!(
            (nearby_only || request.structured_address.is_some() || !request.query.is_empty())
                && request.query.len() <= 256
                && !request.query.chars().any(char::is_control),
            "invalid search query"
        );
        if let Some(near) = request.near {
            self.check_point(near)?;
        }
        ensure!(
            request.radius_m.is_none() || request.near.is_some(),
            "radius requires near coordinate"
        );
        if let Some(radius) = request.radius_m {
            ensure!(
                radius.is_finite() && radius > 0. && radius <= 50_000.,
                "radius must be in (0, 50000] metres"
            );
        }
        let normalized = normalize(&request.query);
        let words: Vec<_> = normalized.split_whitespace().collect();
        ensure!(
            nearby_only
                || (request.structured_address.is_some() && request.query.is_empty())
                || (!words.is_empty()
                    && words.len() <= 8
                    && words.iter().all(|s| s.chars().count() <= 64)),
            "query must contain 1..8 bounded tokens"
        );
        let is_short_code = {
            let compact = normalized.replace(' ', "");
            compact.len() == 8
                && compact.as_bytes()[..4].iter().all(u8::is_ascii_lowercase)
                && compact.as_bytes()[4..].iter().all(u8::is_ascii_digit)
                && (words.len() == 1
                    || (words.len() == 2 && words[0].len() == 4 && words[1].len() == 4))
        };
        if is_short_code
            && request.structured_address.is_none()
            && self
                .graph
                .region()
                .policy()
                .is_none_or(|p| p.country_iso == "SA")
        {
            return Ok(SearchResponse {
                schema_version: self.artifact.schema_version,
                search_version: self.artifact.search_version(),
                status: SearchStatus::OfficialShortAddressUnavailable,
                source: self.artifact.source.clone(),
                graph_sha256: self.artifact.graph_sha256.clone(),
                gazetteer_sha256: self.gazetteer_sha256.clone(),
                overlay_sha256: self.overlay_sha256().map(str::to_owned),
                ambiguous: false,
                hits: vec![],
                candidate_count: 0,
                shortlist_truncated: false,
            });
        }
        let mut hits = Vec::new();
        let truncated;
        if nearby_only {
            let spatial =
                self.nearby_impl(request.near.unwrap(), request.radius_m.unwrap(), true)?;
            let matches: Vec<_> = spatial
                .into_iter()
                .filter(|(i, _)| Some(self.place(*i).category) == request.category)
                .collect();
            truncated = matches.len() > SHORTLIST;
            for (i, d) in matches.into_iter().take(SHORTLIST) {
                hits.push(self.hit(
                    i,
                    &request,
                    0.,
                    Some(d),
                    MatchKind::NearbyCategory,
                    1. / (1. + d / 1000.),
                ));
            }
        } else {
            let mut clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();
            let strict_address = request.category == Some(Category::Address)
                || words.iter().any(|w| {
                    matches!(
                        *w,
                        "street" | "شارع" | "postcode" | "building" | "مبني" | "الرمز"
                    )
                });
            let mut terms = 0;
            for (j, &word) in words.iter().enumerate() {
                // A separate Latin article is optional only for approximate cross-script retrieval.
                if self.arabic_search
                    && request.fuzzy
                    && words.len() > 1
                    && matches!(word, "al" | "el")
                {
                    continue;
                }
                terms += 1;
                let digit = word.bytes().all(|b| b.is_ascii_digit());
                if digit {
                    let field = if strict_address {
                        self.fields.mapped_number
                    } else {
                        self.fields.number
                    };
                    clauses.push((Occur::Must, exact(field, word, 1.)));
                    continue;
                }
                let letters = word.chars().all(char::is_alphabetic);
                let mut variants: Vec<(Occur, Box<dyn Query>)> = vec![];
                for (field, boost) in [
                    (self.fields.name, 6.),
                    (self.fields.alias, 5.),
                    (self.fields.address, 2.),
                    (self.fields.category, 1.),
                ] {
                    let term = Term::from_field_text(field, word);
                    variants.push((Occur::Should, exact(field, word, boost)));
                    if j + 1 == words.len() && letters && word.chars().count() >= 2 {
                        variants.push((
                            Occur::Should,
                            Box::new(BoostQuery::new(
                                Box::new(FuzzyTermQuery::new_prefix(term.clone(), 0, true)),
                                boost * 0.35,
                            )),
                        ));
                    }
                    if request.fuzzy
                        && letters
                        && word.chars().count() >= 4
                        && field != self.fields.category
                    {
                        variants.push((
                            Occur::Should,
                            Box::new(BoostQuery::new(
                                Box::new(FuzzyTermQuery::new(term, 1, true)),
                                boost * 0.2,
                            )),
                        ));
                    }
                }
                if self.arabic_search && request.fuzzy {
                    if let Some((ar, key)) = cross_script_key(word) {
                        variants.push((
                            Occur::Should,
                            exact(
                                if ar {
                                    self.fields.en_key
                                } else {
                                    self.fields.ar_key
                                },
                                &key,
                                0.65,
                            ),
                        ));
                    }
                }
                clauses.push((Occur::Must, Box::new(BooleanQuery::new(variants))));
            }
            if self.arabic_search && request.fuzzy && terms > 0 {
                if let Some((ar, key)) = phrase_key(&normalized) {
                    let term_branch = Box::new(BooleanQuery::new(std::mem::take(&mut clauses)));
                    clauses.push((
                        Occur::Must,
                        Box::new(BooleanQuery::new(vec![
                            (Occur::Should, term_branch),
                            (
                                Occur::Should,
                                exact(
                                    if ar {
                                        self.fields.en_phrase
                                    } else {
                                        self.fields.ar_phrase
                                    },
                                    &key,
                                    0.75,
                                ),
                            ),
                        ])),
                    ));
                }
            }
            let address_rules = || {
                self.graph
                    .region()
                    .policy()
                    .map_or_else(AddressRules::legacy, |p| {
                        AddressRules::for_country(&p.country_iso)
                    })
            };
            if let Some(address) = &request.structured_address {
                let mut count = 0;
                let rules = address_rules();
                for (i, (f, v)) in self
                    .fields
                    .structured
                    .iter()
                    .zip(address.fields())
                    .enumerate()
                {
                    if let Some(value) = v {
                        let n = normalize(value);
                        ensure!(
                            !value.chars().any(char::is_control)
                                && value.len() <= 256
                                && !n.is_empty(),
                            "invalid structured address"
                        );
                        if matches!(i, 0 | 4) {
                            // Never let punctuation removal silently turn a malformed
                            // address into an exact hit for a different building.
                            ensure!(
                                value.trim().chars().all(char::is_alphanumeric)
                                    && if i == 0 {
                                        rules.building(&n)
                                    } else {
                                        rules.postcode(&n)
                                    },
                                "building/postcode outside regional address profile"
                            );
                        }
                        clauses.push((Occur::Must, exact(*f, &n, 1.)));
                        count += 1;
                    }
                }
                ensure!(count > 0, "empty structured address");
            } else {
                ensure!(terms > 0, "empty effective query");
            }
            // Prefer whole observed names, not repeated address terms. This also influences shortlist selection.
            clauses.push((
                Occur::Should,
                exact(self.fields.name_exact, &normalized, 25.),
            ));
            clauses.push((
                Occur::Should,
                exact(self.fields.alias_exact, &normalized, 18.),
            ));
            if normalized.chars().count() >= 3
                && normalized.chars().last().is_some_and(char::is_alphabetic)
            {
                for (field, boost) in [
                    (self.fields.name_exact, 22.),
                    (self.fields.alias_exact, 17.),
                ] {
                    clauses.push((
                        Occur::Should,
                        Box::new(BoostQuery::new(
                            Box::new(FuzzyTermQuery::new_prefix(
                                Term::from_field_text(field, &normalized),
                                0,
                                true,
                            )),
                            boost,
                        )),
                    ));
                }
            }
            let filters_at = clauses.len();
            if let Some(category) = request.category {
                clauses.push((
                    Occur::Must,
                    Box::new(TermQuery::new(
                        Term::from_field_u64(self.category, category as u64),
                        IndexRecordOption::Basic,
                    )),
                ));
            }
            if let (Some(near), Some(radius)) = (request.near, request.radius_m) {
                let terms = self
                    .nearby_impl(near, radius, true)?
                    .into_iter()
                    .map(|(i, _)| Term::from_field_u64(self.id, i as u64));
                clauses.push((Occur::Must, Box::new(TermSetQuery::new(terms))));
            }
            let searcher = self.reader.searcher();
            let query = BooleanQuery::new(clauses);
            let retrieve = |query: &BooleanQuery| {
                let collector = TopDocs::with_limit(SHORTLIST + 1).order_by_score();
                if let Some(service) = &self.service {
                    let visible = service.visible.clone();
                    let filtered = FilterCollector::new(
                        "place_id".into(),
                        move |id: u64| visible.get(id as usize).copied().unwrap_or(false),
                        collector,
                    );
                    searcher.search(query, &filtered)
                } else {
                    searcher.search(query, &collector)
                }
            };
            let mut top = retrieve(&query)?;
            // A number in the street name (e.g. "8 March Street 12A") is
            // not another building number. Keep the ordinary numeric search
            // strict. Recover only an exact mapped street + building pair
            // and apply the same category, radius and visibility filters.
            let mut numbered_street = false;
            if top.is_empty() && request.structured_address.is_none() {
                if let Some((street, number)) =
                    numbered_street_parts(&request.query, address_rules())
                {
                    let mut clauses = vec![
                        (Occur::Must, exact(self.fields.structured[1], &street, 1.)),
                        (Occur::Must, exact(self.fields.structured[0], &number, 1.)),
                    ];
                    clauses.extend(
                        query.clauses()[filters_at..]
                            .iter()
                            .map(|(occur, q)| (*occur, q.box_clone())),
                    );
                    top = retrieve(&BooleanQuery::new(clauses))?;
                    numbered_street = !top.is_empty();
                }
            }
            let mut recovered = false;
            // Preserve the normal ranking and all service, radius and category
            // limits. Secondary keys only recover an otherwise empty shortlist.
            if top.is_empty() {
                if let Some(fallback) = self.uzbek.and_then(|keys| {
                    keys.fallback(
                        &request,
                        self.fields.structured[0],
                        &query.clauses()[filters_at..],
                    )
                }) {
                    top = retrieve(&fallback)?;
                    recovered = true;
                }
            }
            truncated = top.len() > SHORTLIST;
            for (score, address) in top.into_iter().take(SHORTLIST) {
                let d: TantivyDocument = searcher.doc(address)?;
                let i = d
                    .get_first(self.id)
                    .and_then(|v| v.as_u64())
                    .context("missing place ID")? as usize;
                let p = self.place(i);
                let kind = if recovered {
                    MatchKind::Approximate
                } else if numbered_street
                    || request
                        .structured_address
                        .as_ref()
                        .is_some_and(|a| a.building_number.is_some())
                {
                    MatchKind::MappedAddress
                } else if words.is_empty() {
                    MatchKind::ExactTokens
                } else {
                    match_kind(p, &normalized, &words, &self.categories[&p.category])
                };
                let distance = request.near.map(|c| c.distance_m(p.coordinate));
                let premium = match kind {
                    MatchKind::ExactName => 160.,
                    MatchKind::ExactAlias => 120.,
                    MatchKind::NamePrefix => 85.,
                    MatchKind::MappedAddress => 100.,
                    MatchKind::ExactTokens => 40.,
                    _ => 0.,
                };
                // Saturate BM25 contributions so common fields cannot overwhelm observed exact labels.
                let rank = (premium + 40. * (score as f64 / (score as f64 + 30.)))
                    / (1. + distance.unwrap_or(0.) / 50_000.);
                hits.push(self.hit(i, &request, score, distance, kind, rank));
            }
            hits.sort_by(|a, b| {
                b.rank_score
                    .total_cmp(&a.rank_score)
                    .then(a.place.id.cmp(&b.place.id))
            });
        }
        let ambiguous = hits.first().is_some_and(|a| {
            a.match_kind == MatchKind::Approximate
                || hits
                    .get(1)
                    .is_some_and(|b| b.rank_score >= a.rank_score * 0.9)
        });
        let count = hits.len();
        hits.truncate(request.limit);
        Ok(SearchResponse {
            schema_version: self.artifact.schema_version,
            search_version: self.artifact.search_version(),
            status: SearchStatus::Ok,
            overlay_sha256: self.overlay_sha256().map(str::to_owned),
            ambiguous,
            source: self.artifact.source.clone(),
            graph_sha256: self.artifact.graph_sha256.clone(),
            gazetteer_sha256: self.gazetteer_sha256.clone(),
            hits,
            candidate_count: count,
            shortlist_truncated: truncated,
        })
    }
    fn hit(
        &self,
        i: usize,
        r: &SearchRequest,
        text_score: f32,
        distance_m: Option<f64>,
        match_kind: MatchKind,
        rank_score: f64,
    ) -> SearchHit {
        let p = self.place(i);
        SearchHit {
            place: p.clone(),
            label: p.label_for_locale(r.language.locale()),
            distance_m,
            text_score,
            match_kind,
            rank_score,
            source: self.source(i),
            address_verified: false,
        }
    }
    pub(crate) fn road(&self, s: &Snap) -> Result<RoadMatch> {
        let edge = self.graph.edge(s.edge_id).context("unknown graph edge")?;
        Ok(RoadMatch {
            edge_id: s.edge_id,
            osm_way: edge.osm_way,
            coordinate: s.coordinate,
            distance_m: s.distance_m,
            class: edge.class,
            name: edge.name.clone(),
            name_ar: edge.name_ar.clone(),
            name_en: edge.name_en.clone(),
        })
    }
    pub fn reverse(&self, mut request: ReverseRequest) -> Result<ReverseResponse> {
        self.check_language(&mut request.language)?;
        ensure!(
            (1..=50).contains(&request.limit),
            "reverse limit must be 1..50"
        );
        ensure!(
            request.radius_m.is_finite() && request.radius_m > 0. && request.radius_m <= 5000.,
            "reverse radius must be in (0, 5000] metres"
        );
        let places = self
            .nearby_impl(request.coordinate, request.radius_m, true)?
            .into_iter()
            .take(request.limit)
            .map(|(i, d)| {
                let p = self.place(i);
                NearbyPlace {
                    source: self.source(i),
                    place: p.clone(),
                    label: p.label_for_locale(request.language.locale()),
                    distance_m: d,
                }
            })
            .collect();
        let nearby_road = self
            .graph
            .snap(
                request.coordinate,
                request.radius_m,
                if self.service.is_some() { 100 } else { 1 },
            )?
            .iter()
            .find(|s| self.in_service(s.coordinate))
            .map(|s| self.road(s))
            .transpose()?;
        let selection = self.card_selection(&request)?;
        Ok(ReverseResponse {
            selection,
            overlay_sha256: self.overlay_sha256().map(str::to_owned),
            schema_version: self.artifact.schema_version,
            source: self.artifact.source.clone(),
            graph_sha256: self.artifact.graph_sha256.clone(),
            gazetteer_sha256: self.gazetteer_sha256.clone(),
            places,
            nearby_road,
            address_verified: false,
        })
    }
}
#[derive(Clone, Copy)]
struct Fields {
    name: Field,
    alias: Field,
    address: Field,
    category: Field,
    number: Field,
    mapped_number: Field,
    name_exact: Field,
    alias_exact: Field,
    ar_key: Field,
    en_key: Field,
    ar_phrase: Field,
    en_phrase: Field,
    structured: [Field; 6],
}
fn unique<'a>(v: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut a: Vec<_> = v.map(normalize).filter(|s| !s.is_empty()).collect();
    a.sort();
    a.dedup();
    a
}
fn name_values(p: &Place) -> Vec<String> {
    unique(
        [&p.name, &p.name_ar, &p.name_en]
            .into_iter()
            .filter_map(Option::as_deref)
            .chain(p.names_by_locale.values().map(String::as_str)),
    )
}
fn exact(field: Field, word: &str, boost: f32) -> Box<dyn Query> {
    Box::new(BoostQuery::new(
        Box::new(TermQuery::new(
            Term::from_field_text(field, word),
            IndexRecordOption::Basic,
        )),
        boost,
    ))
}
fn category_synonyms(c: Category, russian: bool) -> &'static str {
    let (ru, uz) = match c {
        Category::Address => ("адрес", "manzil манзил"),
        Category::Road => ("дорога улица", "koʻcha yoʻl кўча йўл"),
        Category::Settlement => ("город район", "shahar tuman шаҳар туман"),
        Category::Hotel => ("отель гостиница", "mehmonxona меҳмонхона"),
        Category::Worship => ("мечеть", "masjid масжид"),
        Category::Shopping => ("магазин торговый центр", "doʻkon savdo дўкон савдо"),
        Category::Airport => ("аэропорт", "aeroport аэропорт"),
        Category::Transport => ("вокзал остановка", "bekat вокзал бекат"),
        Category::Hospital => ("больница клиника", "kasalxona shifoxona касалхона шифохона"),
        Category::TaxiStand => ("такси стоянка", "taksi bekati такси бекати"),
        Category::Entrance => ("вход", "kirish кириш"),
        Category::Other => ("", ""),
    };
    if russian {
        ru
    } else {
        uz
    }
}
fn numbered_street_parts(raw: &str, rules: AddressRules) -> Option<(String, String)> {
    let (street, number) = raw.trim().rsplit_once(char::is_whitespace)?;
    if !number.chars().all(char::is_alphanumeric) || street.trim_end().ends_with(['/', '-']) {
        return None;
    }
    let number = normalize(number);
    let street = normalize(street);
    (rules.building(&number)
        && street.chars().any(char::is_alphabetic)
        && street
            .split_whitespace()
            .any(|word| word.bytes().all(|c| c.is_ascii_digit())))
    .then_some((street, number))
}

fn category_text(c: Category) -> &'static str {
    match c {
        Category::Address => "address عنوان",
        Category::Road => "road street شارع طريق",
        Category::Settlement => "city district حي مدينه",
        Category::Hotel => "hotel فنادق فندق",
        Category::Worship => "mosque مسجد worship",
        Category::Shopping => "mall shopping سوق مول",
        Category::Airport => "airport مطار",
        Category::Transport => "transport station محطه",
        Category::Hospital => "hospital clinic مستشفي عياده",
        Category::TaxiStand => "taxi stand موقف سيارات اجره",
        Category::Entrance => "entrance مدخل",
        Category::Other => "",
    }
}
fn match_kind(p: &Place, normalized: &str, words: &[&str], category_terms: &str) -> MatchKind {
    let names = name_values(p);
    if names.iter().any(|s| s == normalized) {
        return MatchKind::ExactName;
    }
    let aliases = unique(p.aliases.iter().map(String::as_str));
    if aliases.iter().any(|s| s == normalized) {
        return MatchKind::ExactAlias;
    }
    if normalized.chars().count() >= 3
        && normalized.chars().last().is_some_and(char::is_alphabetic)
        && names
            .iter()
            .chain(&aliases)
            .any(|n| n.starts_with(normalized))
    {
        return MatchKind::NamePrefix;
    }
    let addresses = unique(p.address.values());
    let address_tokens: HashSet<_> = addresses
        .iter()
        .flat_map(|v| v.split_whitespace())
        .collect();
    let numeric = words.iter().any(|w| w.bytes().all(|b| b.is_ascii_digit()));
    if numeric
        && p.address
            .building_number
            .as_ref()
            .is_some_and(|n| words.contains(&normalize(n).as_str()))
        && words.iter().all(|w| address_tokens.contains(w))
    {
        return MatchKind::MappedAddress;
    }
    let tokens: HashSet<_> = names
        .iter()
        .chain(&aliases)
        .flat_map(|v| v.split_whitespace())
        .chain(address_tokens.iter().copied())
        .chain(category_terms.split_whitespace())
        .collect();
    if words.iter().all(|w| tokens.contains(w)) {
        MatchKind::ExactTokens
    } else {
        MatchKind::Approximate
    }
}
