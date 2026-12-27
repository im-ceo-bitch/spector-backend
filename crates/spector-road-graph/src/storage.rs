//! Checksummed, atomic, no-clobber graph artifacts for trusted local operators.
use crate::{model::Artifact, runtime::validate, RoadGraph};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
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
struct LimitedWriter<W> {
    inner: W,
    remaining: u64,
}
impl<W: Write> Write for LimitedWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.len() as u64 > self.remaining {
            return Err(std::io::Error::other(
                "uncompressed graph artifact exceeds budget",
            ));
        }
        let n = self.inner.write(buf)?;
        self.remaining -= n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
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
        let envelope = EnvelopeRef {
            sha256: &checksum,
            graph: a,
        };
        let compressed = path.extension().is_some_and(|ext| ext == "zst");
        let mut writer = BufWriter::new(file.as_file_mut());
        if compressed {
            let mut encoder = zstd::stream::write::Encoder::new(&mut writer, 3)?;
            encoder.include_checksum(true)?;
            let mut limited = LimitedWriter {
                inner: &mut encoder,
                remaining: MAX_ARTIFACT_BYTES,
            };
            serde_json::to_writer(&mut limited, &envelope)?;
            encoder.finish()?;
        } else {
            let mut limited = LimitedWriter {
                inner: &mut writer,
                remaining: MAX_ARTIFACT_BYTES,
            };
            serde_json::to_writer(&mut limited, &envelope)?;
        }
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
    let mut f = File::open(path).context("open graph artifact")?;
    ensure!(
        f.metadata()?.len() <= MAX_ARTIFACT_BYTES,
        "oversized graph artifact"
    );
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).context("read graph header")?;
    f.seek(SeekFrom::Start(0))?;
    let data: Envelope = if magic == [0x28, 0xb5, 0x2f, 0xfd] {
        let mut decoder = zstd::stream::read::Decoder::new(BufReader::new(f))?;
        decoder.window_log_max(27)?;
        let mut bounded = decoder.take(MAX_ARTIFACT_BYTES + 1);
        let data = serde_json::from_reader(&mut bounded).context("decode compressed graph")?;
        ensure!(bounded.limit() > 0, "decompressed graph exceeds budget");
        data
    } else {
        serde_json::from_reader(BufReader::new(f)).context("decode graph artifact")?
    };
    ensure!(
        fingerprint(&data.graph)? == data.sha256,
        "graph artifact checksum mismatch"
    );
    RoadGraph::from_checksummed(data.graph, data.sha256)
}
