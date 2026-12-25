//! Ready Rust search and spatial engines. Spector adds Saudi label normalization
//! and constrained ranking, not an inverted index or spatial distance solver.
use crate::{model::*, normalize::normalize, storage};
use anyhow::{ensure, Context, Result};
use rstar::{RTree, RTreeObject, AABB};
use spector_road_graph::{model::Coordinate, storage as graph_storage, RoadGraph, Snap};
use std::{collections::HashSet, sync::OnceLock};
use tantivy::{
    collector::TopDocs,
    doc,
    query::{BooleanQuery, BoostQuery, FuzzyTermQuery, Occur, Query, TermQuery, TermSetQuery},
    schema::{Field, IndexRecordOption, Schema, TantivyDocument, Value, INDEXED, STORED, TEXT},
    Index, IndexReader, Term,
};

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
    pub fn from_shared(artifact: Artifact, graph: std::sync::Arc<RoadGraph>) -> Result<Self> {
        Self::from_graph(artifact, GraphRef::Shared(graph))
    }
}
pub struct Engine<'g> {
    pub(crate) graph: GraphRef<'g>,
    pub(crate) artifact: Artifact,
    spatial: RTree<Entry>,
    reader: IndexReader,
    text: Field,
    id: Field,
    category: Field,
    pub(crate) excluded: HashSet<i64>,
    pub(crate) matrix:
        OnceLock<Result<spector_route_matrix::MatrixEngine<'g>, spector_route_matrix::MatrixError>>,
    pub(crate) gazetteer_sha256: String,
}
impl<'g> Engine<'g> {
    pub fn new(artifact: Artifact, graph: &'g RoadGraph) -> Result<Self> {
        Self::from_graph(artifact, GraphRef::Borrowed(graph))
    }
    fn from_graph(artifact: Artifact, graph: GraphRef<'g>) -> Result<Self> {
        storage::validate(&artifact)?;
        ensure!(
            artifact.source == graph.artifact().source
                && artifact.graph_sha256 == graph_storage::fingerprint(graph.artifact())?,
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
        let text = schema.add_text_field("search_text", TEXT);
        let id = schema.add_u64_field("place_id", INDEXED | STORED);
        let category = schema.add_u64_field("category", INDEXED);
        let index = Index::create_in_ram(schema.build());
        // Tantivy's built-in simple tokenizer (lowercase) indexes normalized tokens.
        let mut writer = index.writer_with_num_threads(1, 32_000_000)?;
        let mut entries = Vec::with_capacity(artifact.places.len());
        for (i, p) in artifact.places.iter().enumerate() {
            let mut fields: Vec<_> = p
                .text_fields()
                .map(normalize)
                .filter(|s| !s.is_empty())
                .collect();
            // Generic aliases only for explicitly mapped facility types.
            match p.category {
                Category::TaxiStand => {
                    fields.extend(["taxi stand".into(), "موقف سيارات اجره".into()])
                }
                Category::Entrance => fields.extend(["entrance".into(), "مدخل".into()]),
                _ => {}
            }
            fields.sort();
            fields.dedup();
            writer.add_document(
                doc!(text=>fields.join(" "),id=>i as u64,category=>p.category as u64),
            )?;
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
            graph,
            artifact,
            spatial: RTree::bulk_load(entries),
            reader,
            text,
            id,
            category,
            excluded,
            matrix: OnceLock::new(),
            gazetteer_sha256,
        })
    }
    pub fn artifact(&self) -> &Artifact {
        &self.artifact
    }
    pub(crate) fn nearby(&self, query: Coordinate, radius: f64) -> Result<Vec<(usize, f64)>> {
        check_point(query)?;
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
            .enumerate()
        {
            ensure!(
                count < MAX_SPATIAL,
                "spatial candidate budget exceeded; narrow radius"
            );
            let p = &self.artifact.places[entry.id];
            let d = query.distance_m(p.coordinate);
            if d <= radius {
                hits.push((entry.id, d));
            }
        }
        hits.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        Ok(hits)
    }
    pub fn search(&self, request: SearchRequest) -> Result<SearchResponse> {
        ensure!(
            (1..=50).contains(&request.limit),
            "search limit must be 1..50"
        );
        ensure!(
            !request.query.is_empty()
                && request.query.len() <= 256
                && !request.query.chars().any(char::is_control),
            "invalid search query"
        );
        if let Some(near) = request.near {
            check_point(near)?;
        }
        ensure!(
            request.radius_m.is_none() || request.near.is_some(),
            "radius requires near coordinate"
        );
        let normalized = normalize(&request.query);
        let words: Vec<_> = normalized.split_whitespace().collect();
        ensure!(
            !words.is_empty() && words.len() <= 8 && words.iter().all(|s| s.chars().count() <= 64),
            "query must contain 1..8 bounded tokens"
        );
        let mut clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        for (j, &word) in words.iter().enumerate() {
            let term = Term::from_field_text(self.text, word);
            let exact = TermQuery::new(term.clone(), IndexRecordOption::WithFreqsAndPositions);
            let mut variants: Vec<(Occur, Box<dyn Query>)> = vec![(
                Occur::Should,
                Box::new(BoostQuery::new(Box::new(exact), 5.)),
            )];
            let letters = word.chars().all(char::is_alphabetic);
            if j + 1 == words.len() && letters && word.chars().count() >= 2 {
                variants.push((
                    Occur::Should,
                    Box::new(BoostQuery::new(
                        Box::new(FuzzyTermQuery::new_prefix(term.clone(), 0, true)),
                        2.,
                    )),
                ));
            }
            if request.fuzzy && letters && word.chars().count() >= 4 {
                variants.push((Occur::Should, Box::new(FuzzyTermQuery::new(term, 1, true))));
            }
            clauses.push((Occur::Must, Box::new(BooleanQuery::new(variants))));
        }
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
                .nearby(near, radius)?
                .into_iter()
                .map(|(i, _)| Term::from_field_u64(self.id, i as u64));
            clauses.push((Occur::Must, Box::new(TermSetQuery::new(terms))));
        }
        let searcher = self.reader.searcher();
        let top = searcher.search(
            &BooleanQuery::new(clauses),
            &TopDocs::with_limit(SHORTLIST + 1).order_by_score(),
        )?;
        let truncated = top.len() > SHORTLIST;
        let mut hits = Vec::new();
        for (score, address) in top.into_iter().take(SHORTLIST) {
            let d: TantivyDocument = searcher.doc(address)?;
            let i = d
                .get_first(self.id)
                .and_then(|v| v.as_u64())
                .context("missing index place ID")?;
            let p = self
                .artifact
                .places
                .get(i as usize)
                .context("invalid index place ID")?;
            let distance = request.near.map(|c| c.distance_m(p.coordinate));
            hits.push(SearchHit {
                place: p.clone(),
                label: p.label(request.language),
                distance_m: distance,
                text_score: score,
            });
        }
        // Soft nearby bias within text shortlist. Hard radius was filtered before collection.
        let rank =
            |h: &SearchHit| h.text_score as f64 / (1. + h.distance_m.unwrap_or(0.) / 20_000.);
        hits.sort_by(|a, b| {
            rank(b)
                .total_cmp(&rank(a))
                .then(a.place.id.cmp(&b.place.id))
        });
        let count = hits.len();
        hits.truncate(request.limit);
        Ok(SearchResponse {
            schema_version: SCHEMA,
            source: self.artifact.source.clone(),
            graph_sha256: self.artifact.graph_sha256.clone(),
            gazetteer_sha256: self.gazetteer_sha256.clone(),
            hits,
            candidate_count: count,
            shortlist_truncated: truncated,
        })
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
    pub fn reverse(&self, request: ReverseRequest) -> Result<ReverseResponse> {
        ensure!(
            (1..=50).contains(&request.limit),
            "reverse limit must be 1..50"
        );
        ensure!(
            request.radius_m.is_finite() && request.radius_m > 0. && request.radius_m <= 5000.,
            "reverse radius must be in (0, 5000] metres"
        );
        let places = self
            .nearby(request.coordinate, request.radius_m)?
            .into_iter()
            .take(request.limit)
            .map(|(i, d)| {
                let p = &self.artifact.places[i];
                NearbyPlace {
                    place: p.clone(),
                    label: p.label(request.language),
                    distance_m: d,
                }
            })
            .collect();
        let nearby_road = self
            .graph
            .snap(request.coordinate, request.radius_m, 1)?
            .first()
            .map(|s| self.road(s))
            .transpose()?;
        Ok(ReverseResponse {
            schema_version: SCHEMA,
            source: self.artifact.source.clone(),
            graph_sha256: self.artifact.graph_sha256.clone(),
            gazetteer_sha256: self.gazetteer_sha256.clone(),
            places,
            nearby_road,
            address_verified: false,
        })
    }
}
pub(crate) fn check_point(c: Coordinate) -> Result<()> {
    c.validate()?;
    ensure!(
        c.in_saudi_envelope(),
        "point outside Saudi operational envelope"
    );
    Ok(())
}
