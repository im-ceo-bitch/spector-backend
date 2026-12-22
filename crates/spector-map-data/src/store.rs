//! Immutable, checksum-verified regional snapshots. Reruns and activation are atomic.
use crate::{
    import::read_input,
    model::{self, Input, Manifest, Record, Release, Stats},
};
use anyhow::{bail, ensure, Context, Result};
use redb::{Database, ReadOnlyDatabase, ReadableDatabase, ReadableTable, TableDefinition};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::{NamedTempFile, TempDir};

const TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("map_records_v1");
const MAX_BATCH_BYTES: usize = 24 * 1024 * 1024;
const MAX_BATCH_RECORDS: usize = 4096;
const DATA: &str = "records.redb";
const META: &str = "release.json";

fn sync_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
fn atomic_json(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    let parent = path.parent().context("invalid output path")?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(tmp.as_file_mut(), value)?;
    tmp.as_file_mut().write_all(b"\n")?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    sync_dir(parent)?;
    Ok(())
}
fn read_meta(path: &Path) -> Result<Release> {
    let f = File::open(path.join(META)).context("release metadata unavailable")?;
    ensure!(
        f.metadata()?.len() <= 4 * 1024 * 1024,
        "oversized release metadata"
    );
    let m: Release = serde_json::from_reader(f)?;
    m.manifest.validate()?;
    ensure!(
        m.manifest.fingerprint()? == m.manifest_sha256,
        "manifest fingerprint mismatch"
    );
    Ok(m)
}
fn validate_snapshot(path: &Path) -> Result<Release> {
    let m = read_meta(path)?;
    let db = ReadOnlyDatabase::open(path.join(DATA)).context("open immutable map database")?;
    let tx = db.begin_read()?;
    let table = tx.open_table(TABLE)?;
    use redb::ReadableTableMetadata;
    ensure!(
        table.len()? == m.stats.unique_records,
        "release record count mismatch"
    );
    Ok(m)
}

pub struct Catalog {
    root: PathBuf,
}
impl Catalog {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    fn region(&self, region: &str) -> Result<PathBuf> {
        ensure!(model::safe_name(region), "invalid region");
        Ok(self.root.join(region))
    }
    fn release_path(&self, region: &str, release: &str) -> Result<PathBuf> {
        ensure!(model::safe_name(release), "invalid release");
        Ok(self.region(region)?.join("versions").join(release))
    }
    fn lock(&self, region: &str) -> Result<File> {
        let dir = self.region(region)?;
        fs::create_dir_all(dir.join("versions"))?;
        let f = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join(".writer.lock"))?;
        f.try_lock()
            .context("another map import or activation is running for this region")?;
        Ok(f) // OS releases lock on drop or process exit.
    }
    pub fn sync(&self, manifest_path: &Path, activate: bool) -> Result<Release> {
        let manifest = Manifest::load(manifest_path)?;
        let manifest_sha256 = manifest.fingerprint()?;
        let region = self.region(&manifest.region)?;
        let _lock = self.lock(&manifest.region)?;
        let dest = self.release_path(&manifest.region, &manifest.release)?;
        if dest.exists() {
            let old = validate_snapshot(&dest)?;
            ensure!(
                old.manifest_sha256 == manifest_sha256,
                "release already exists with a different manifest"
            );
            if activate {
                self.activate_locked(&old)?;
            }
            return Ok(old);
        }
        let stage = TempDir::new_in(region.join("versions"))?;
        let db = Database::create(stage.path().join(DATA))?;
        let tx = db.begin_write()?;
        {
            let _table = tx.open_table(TABLE)?;
        }
        tx.commit()?;
        let mut batch = Batch::new(&db);
        let base = manifest_path
            .canonicalize()?
            .parent()
            .context("manifest has no parent")?
            .to_path_buf();
        let input_file = stage.path().join("verified-input.bin");
        for input in &manifest.inputs {
            stage_input(input, &base, &input_file)
                .with_context(|| format!("verify input {} ({:?})", input.dataset, input.format))?;
            read_input(input, &input_file, |record| batch.push(record))
                .with_context(|| format!("import dataset {}", input.dataset))?;
            batch.flush()?;
            fs::remove_file(&input_file)?;
        }
        // Never publish an empty or incomplete release as current.
        ensure!(batch.stats.unique_records > 0, "empty release");
        for input in &manifest.inputs {
            ensure!(
                batch.stats.datasets.contains_key(&input.dataset),
                "dataset has no normalized records: {}",
                input.dataset
            );
        }
        batch.flush()?;
        let mut stats = batch.stats;
        check_references(&db, &mut stats)?;
        if manifest.strict_references {
            ensure!(
                stats.missing_way_nodes == 0
                    && stats.missing_relation_members == 0
                    && stats.missing_overture_connectors == 0,
                "strict reference validation failed: nodes={}, relations={}, connectors={}",
                stats.missing_way_nodes,
                stats.missing_relation_members,
                stats.missing_overture_connectors
            );
        }
        db.close()?;
        // All source bytes have been removed; only immutable normalized records and metadata remain.
        let release = Release {
            manifest,
            manifest_sha256,
            created_at: time::OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)?,
            stats,
        };
        atomic_json(&stage.path().join(META), &release)?;
        validate_snapshot(stage.path())?;
        sync_dir(stage.path())?;
        fs::rename(stage.path(), &dest)?;
        sync_dir(&region.join("versions"))?;
        if activate {
            self.activate_locked(&release)?;
        }
        Ok(release)
    }
    fn activate_locked(&self, release: &Release) -> Result<()> {
        atomic_json(
            &self.region(&release.manifest.region)?.join("active.json"),
            &release.manifest.release,
        )
    }
    pub fn activate(&self, region: &str, release: &str) -> Result<Release> {
        let _lock = self.lock(region)?;
        let m = validate_snapshot(&self.release_path(region, release)?)?;
        ensure!(
            m.manifest.region == region && m.manifest.release == release,
            "snapshot metadata mismatch"
        );
        self.activate_locked(&m)?;
        Ok(m)
    }
    pub fn active_release(&self, region: &str) -> Result<String> {
        let f = File::open(self.region(region)?.join("active.json"))
            .context("no active map release")?;
        ensure!(f.metadata()?.len() <= 1024, "invalid active pointer");
        let v: String = serde_json::from_reader(f)?;
        ensure!(model::safe_name(&v), "invalid active pointer");
        Ok(v)
    }
    pub fn list(&self, region: &str) -> Result<Vec<Release>> {
        let dir = self.region(region)?.join("versions");
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut result = Vec::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            // TempDir stage names begin with .tmp and are not release slugs.
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !model::safe_name(&name) {
                continue;
            }
            let m = read_meta(&entry.path())?;
            ensure!(
                m.manifest.region == region && m.manifest.release == name,
                "release metadata mismatch"
            );
            result.push(m);
        }
        result.sort_by(|a, b| a.manifest.release.cmp(&b.manifest.release));
        Ok(result)
    }
    pub fn open(&self, region: &str, release: Option<&str>) -> Result<Snapshot> {
        let version = match release {
            Some(v) => v.to_owned(),
            None => self.active_release(region)?,
        };
        let path = self.release_path(region, &version)?;
        let meta = read_meta(&path)?;
        ensure!(
            meta.manifest.region == region && meta.manifest.release == version,
            "snapshot metadata mismatch"
        );
        let db = ReadOnlyDatabase::open(path.join(DATA))?;
        Ok(Snapshot { meta, db })
    }
}

pub struct Snapshot {
    pub meta: Release,
    db: ReadOnlyDatabase,
}
impl Snapshot {
    pub fn get(&self, dataset: &str, kind: &str, id: &str) -> Result<Option<Record>> {
        ensure!(
            model::safe_name(dataset)
                && model::safe_name(kind)
                && !id.is_empty()
                && id.len() <= 512,
            "invalid record key"
        );
        let key = model::key(dataset, kind, id);
        let tx = self.db.begin_read()?;
        let table = tx.open_table(TABLE)?;
        let record = table
            .get(key.as_str())?
            .map(|v| serde_json::from_slice(v.value()))
            .transpose()?;
        Ok(record)
    }
    /// Stable key-ordered pages; cursor returned by prior page, no unbounded result.
    pub fn scan(&self, after: Option<&str>, limit: usize) -> Result<Page> {
        ensure!((1..=1000).contains(&limit), "scan limit must be 1..1000");
        if let Some(k) = after {
            ensure!(k.len() <= 1024, "cursor too long");
        }
        let tx = self.db.begin_read()?;
        let table = tx.open_table(TABLE)?;
        let mut records = Vec::new();
        let mut next_after = None;
        let mut bytes = 0usize;
        let iter = match after {
            Some(k) => table.range((std::ops::Bound::Excluded(k), std::ops::Bound::Unbounded))?,
            None => table.range(..)?,
        };
        let mut has_more = false;
        for item in iter {
            let (k, v) = item?;
            if records.len() == limit
                || (!records.is_empty() && bytes + v.value().len() > MAX_BATCH_BYTES)
            {
                has_more = true;
                break;
            }
            bytes += v.value().len();
            records.push(serde_json::from_slice(v.value())?);
            next_after = Some(k.value().to_owned());
        }
        Ok(Page {
            records,
            next_after,
            has_more,
        })
    }
    /// Stream a single dataset using the key namespace, without decoding other sources.
    pub fn for_each_dataset(
        &self,
        dataset: &str,
        mut f: impl FnMut(Record) -> Result<()>,
    ) -> Result<()> {
        ensure!(model::safe_name(dataset), "invalid dataset namespace");
        let start = format!("{dataset}:");
        let end = format!("{dataset};");
        let tx = self.db.begin_read()?;
        let table = tx.open_table(TABLE)?;
        for row in table.range(start.as_str()..end.as_str())? {
            let (_, value) = row?;
            f(serde_json::from_slice(value.value())?)?;
        }
        Ok(())
    }
    /// Stream through a snapshot in bounded pages; useful for future road graph builder.
    pub fn for_each(&self, mut f: impl FnMut(Record) -> Result<()>) -> Result<()> {
        let tx = self.db.begin_read()?;
        let table = tx.open_table(TABLE)?;
        for row in table.iter()? {
            let (_, value) = row?;
            f(serde_json::from_slice(value.value())?)?;
        }
        Ok(())
    }
}
#[derive(serde::Serialize)]
pub struct Page {
    pub records: Vec<Record>,
    pub next_after: Option<String>,
    pub has_more: bool,
}

struct Batch<'a> {
    db: &'a Database,
    records: Vec<(Record, Vec<u8>)>,
    bytes: usize,
    stats: Stats,
}
impl<'a> Batch<'a> {
    fn new(db: &'a Database) -> Self {
        Self {
            db,
            records: Vec::new(),
            bytes: 0,
            stats: Stats::default(),
        }
    }
    fn push(&mut self, r: Record) -> Result<()> {
        r.validate()?;
        let bytes = serde_json::to_vec(&r)?;
        ensure!(
            bytes.len() <= model::MAX_RECORD_BYTES,
            "normalized record exceeds size limit"
        );
        if self.records.len() >= MAX_BATCH_RECORDS || self.bytes + bytes.len() > MAX_BATCH_BYTES {
            self.flush()?;
        }
        self.stats.input_records += 1;
        self.bytes += bytes.len();
        self.records.push((r, bytes));
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        if self.records.is_empty() {
            return Ok(());
        }
        let tx = self.db.begin_write()?;
        {
            let mut table = tx.open_table(TABLE)?;
            for (r, bytes) in self.records.drain(..) {
                let key = r.key();
                let identical = match table.get(key.as_str())? {
                    Some(existing) => {
                        ensure!(
                            existing.value() == bytes.as_slice(),
                            "conflicting duplicate record {}",
                            key
                        );
                        true
                    }
                    None => false,
                };
                if identical {
                    self.stats.duplicate_records += 1;
                    continue;
                }
                table.insert(key.as_str(), bytes.as_slice())?;
                self.stats.unique_records += 1;
                *self.stats.kinds.entry(r.kind).or_insert(0) += 1;
                *self.stats.datasets.entry(r.dataset).or_insert(0) += 1;
            }
        }
        tx.commit()?;
        self.bytes = 0;
        Ok(())
    }
}
fn check_references(db: &Database, stats: &mut Stats) -> Result<()> {
    let tx = db.begin_read()?;
    let t = tx.open_table(TABLE)?;
    for item in t.iter()? {
        let (_, value) = item?;
        let r: Record = serde_json::from_slice(value.value())?;
        for v in &r.references {
            let k = model::key(&r.dataset, &v.kind, &v.id);
            if t.get(k.as_str())?.is_none() {
                match r.kind.as_str() {
                    "way" => stats.missing_way_nodes += 1,
                    "relation" => stats.missing_relation_members += 1,
                    "segment" => stats.missing_overture_connectors += 1,
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

fn stage_input(input: &Input, base: &Path, dest: &Path) -> Result<()> {
    if let Some(path) = &input.file {
        let p = base
            .join(path)
            .canonicalize()
            .context("local input not found")?;
        ensure!(
            p.starts_with(base) && p.is_file(),
            "local input escapes manifest directory or is not a regular file"
        );
        return verified_copy(File::open(p)?, dest, input);
    }
    // The manifest is trusted operator input, not supplied by public API clients.
    // Use the same ring TLS provider already used by the core SQLx stack.
    // This provider does not advertise post-quantum algorithms; standard TLS verification remains enabled.
    #[allow(deprecated)]
    let crypto = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let config = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::Rustls)
                .unversioned_rustls_crypto_provider(crypto)
                .build(),
        )
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(24 * 60 * 60)))
        .timeout_connect(Some(Duration::from_secs(30)))
        .build();
    let agent: ureq::Agent = config.into();
    let response = agent
        .get(&input.source_url)
        .header("Accept-Encoding", "identity")
        .call()
        .context("HTTPS map download failed")?;
    if response.status().as_u16() != 200 {
        bail!("expected HTTP 200");
    }
    if let Some(length) = response.headers().get("content-length") {
        ensure!(
            length.to_str()?.parse::<u64>()? == input.bytes,
            "download length does not match manifest"
        );
    }
    verified_copy(response.into_body().into_reader(), dest, input)
}
fn verified_copy(mut source: impl Read, dest: &Path, input: &Input) -> Result<()> {
    let file = OpenOptions::new().write(true).create_new(true).open(dest)?;
    let mut out = BufWriter::new(file);
    let mut hash = Sha256::new();
    let mut count = 0u64;
    let mut buf = vec![0u8; 128 * 1024];
    loop {
        let n = source.read(&mut buf)?;
        if n == 0 {
            break;
        }
        count = count
            .checked_add(n as u64)
            .context("byte counter overflow")?;
        ensure!(count <= input.bytes, "input exceeds expected byte count");
        hash.update(&buf[..n]);
        out.write_all(&buf[..n])?;
    }
    ensure!(count == input.bytes, "input size mismatch");
    ensure!(
        format!("{:x}", hash.finalize()) == input.sha256,
        "input SHA-256 mismatch"
    );
    out.flush()?;
    out.get_ref().sync_all()?;
    Ok(())
}
