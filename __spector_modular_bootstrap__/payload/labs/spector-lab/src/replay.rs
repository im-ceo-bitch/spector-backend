//! Versioned aggregate replay contract. LAB-02 accepts synthetic fixtures only.
//! Partner aggregate input is not authorized by a hash, and is deliberately
//! disabled on the local sandbox listener. No trip or person-level fields.
use crate::scenarios::{catalog, catalog_sha256};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DataMode {
    SyntheticFixture,
    PartnerAggregated,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayCell {
    pub hour: u8,
    pub from_zone: String,
    pub to_zone: String,
    pub requests: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AggregateReplay {
    pub schema_version: u32,
    pub data_mode: DataMode,
    pub region: String,
    pub catalog_sha256: String,
    /// Content digest of a separate authorization record, never a credential.
    /// Presence alone is not authorization. Actual partner access is deferred.
    #[serde(deserialize_with = "required_option")]
    pub authorization_sha256: Option<String>,
    pub total_requests: u32,
    /// Count-only suppression accounting; no identities or cell detail.
    pub suppressed_requests: u32,
    pub cells: Vec<ReplayCell>,
}

fn required_option<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    Option::<String>::deserialize(deserializer)
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Validation {
    pub schema_version: u32,
    pub data_mode: &'static str,
    pub valid: bool,
    pub cells: usize,
    pub accounted_requests: u64,
    pub suppressed_requests: u32,
    pub total_requests: u32,
    pub executable: bool,
}

pub fn validate_synthetic(replay: &AggregateReplay) -> Result<Validation, &'static str> {
    if replay.data_mode != DataMode::SyntheticFixture {
        return Err("partner data ingestion disabled in LAB-02");
    }
    if replay.schema_version != 1
        || replay.authorization_sha256.is_some()
        || replay.catalog_sha256 != catalog_sha256()
        || !(1..=1_000_000).contains(&replay.total_requests)
        || replay.cells.is_empty()
        || replay.suppressed_requests > replay.total_requests
    {
        return Err("invalid replay metadata");
    }
    let c = catalog()?;
    let region = c
        .regions
        .iter()
        .find(|r| r.id == replay.region)
        .ok_or("unknown replay region")?;
    let zones: BTreeSet<&str> = region.zones.iter().map(|z| z.id.as_str()).collect();
    if replay.cells.len() > 24 * zones.len() * zones.len() {
        return Err("too many aggregate cells");
    }
    let mut keys = BTreeSet::new();
    let mut accounted = 0u64;
    for cell in &replay.cells {
        if cell.hour >= 24
            || !zones.contains(cell.from_zone.as_str())
            || !zones.contains(cell.to_zone.as_str())
            || !(10..=1_000_000).contains(&cell.requests)
            || !keys.insert((cell.hour, cell.from_zone.as_str(), cell.to_zone.as_str()))
        {
            return Err("invalid cell, duplicate, or below minimum aggregate size 10");
        }
        accounted += u64::from(cell.requests);
    }
    if accounted + u64::from(replay.suppressed_requests) != u64::from(replay.total_requests) {
        return Err("replay accounting does not match total");
    }
    Ok(Validation {
        schema_version: 1,
        data_mode: "synthetic_fixture",
        valid: true,
        cells: replay.cells.len(),
        accounted_requests: accounted,
        suppressed_requests: replay.suppressed_requests,
        total_requests: replay.total_requests,
        // Do not silently turn aggregate counts into sampled OD flow claims.
        executable: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> AggregateReplay {
        AggregateReplay {
            schema_version: 1,
            data_mode: DataMode::SyntheticFixture,
            region: "riyadh".into(),
            catalog_sha256: catalog_sha256(),
            authorization_sha256: None,
            total_requests: 125,
            suppressed_requests: 5,
            cells: vec![ReplayCell {
                hour: 8,
                from_zone: "north".into(),
                to_zone: "center".into(),
                requests: 120,
            }],
        }
    }
    #[test]
    fn synthetic_only_and_accounting() {
        let r = sample();
        let v = validate_synthetic(&r).unwrap();
        assert_eq!(v.accounted_requests, 120);
        assert!(!v.executable);
        let mut x = r.clone();
        x.data_mode = DataMode::PartnerAggregated;
        x.authorization_sha256 = Some("a".repeat(64));
        assert!(validate_synthetic(&x).is_err());
        let mut x = r.clone();
        x.total_requests += 1;
        assert!(validate_synthetic(&x).is_err());
        let mut x = r.clone();
        x.cells[0].requests = 9;
        assert!(validate_synthetic(&x).is_err());
        let mut x = r.clone();
        x.cells.push(x.cells[0].clone());
        assert!(validate_synthetic(&x).is_err());
        let mut x = r.clone();
        x.cells[0].from_zone = "person-id".into();
        assert!(validate_synthetic(&x).is_err());
        let mut v = serde_json::to_value(&r).unwrap();
        v["cells"][0]["phone"] = serde_json::json!("not-allowed");
        assert!(serde_json::from_value::<AggregateReplay>(v).is_err());
    }
}
