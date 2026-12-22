//! Checksummed, atomic, no-clobber graph artifacts for trusted local operators.
use crate::{model::Artifact, runtime::validate, RoadGraph};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufReader, BufWriter, Write},
    path::Path,
};
use tempfile::NamedTempFile;

const MAX_ARTIFACT_BYTES: u64 = 2 * 1024 * 1024 * 1024;
#[derive(Serialize)]
struct EnvelopeRef<'a> {
    sha256: &'a str,
    graph: &'a Artifact,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    sha256: String,
    graph: Artifact,
}
struct HashWriter(Sha256);
impl Write for HashWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0.update(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
/// Canonical checksum used by the immutable graph envelope and downstream route IDs.
pub fn fingerprint(a: &Artifact) -> Result<String> {
    let mut writer = HashWriter(Sha256::new());
    serde_json::to_writer(&mut writer, a)?;
    Ok(format!("{:x}", writer.0.finalize()))
}
pub fn save(a: &Artifact, path: &Path) -> Result<String> {
    validate(a)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let checksum = fingerprint(a)?;
    let mut file = NamedTempFile::new_in(parent)?;
    {
        let mut writer = BufWriter::new(file.as_file_mut());
        serde_json::to_writer(
            &mut writer,
            &EnvelopeRef {
                sha256: &checksum,
                graph: a,
            },
        )?;
        writer.flush()?;
    }
    ensure!(
        file.as_file().metadata()?.len() <= MAX_ARTIFACT_BYTES,
        "graph artifact size budget exceeded"
    );
    file.as_file().sync_all()?;
    file.persist_noclobber(path)
        .map_err(|e| e.error)
        .context("graph publication failed; use a new immutable filename")?;
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(checksum)
}
pub fn load(path: &Path) -> Result<RoadGraph> {
    let f = File::open(path).context("open graph artifact")?;
    ensure!(
        f.metadata()?.len() <= MAX_ARTIFACT_BYTES,
        "oversized graph artifact"
    );
    let data: Envelope =
        serde_json::from_reader(BufReader::new(f)).context("decode graph artifact")?;
    ensure!(
        fingerprint(&data.graph)? == data.sha256,
        "graph artifact checksum mismatch"
    );
    RoadGraph::new(data.graph)
}
